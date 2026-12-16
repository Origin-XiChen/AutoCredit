//! MiniMax Code 每日签到适配器。
//!
//! 优先使用 AutoCredit 自己的独立授权（`minimax_auth`），续期由本程序完成；
//! 没有独立授权时回退到 MiniMax Code 客户端写入的
//! `%USERPROFILE%\.minimax\auth\prod\<region>\mcode-public\auth.json`。
//! 签到接口与客户端 `/checkin` 使用同一套 OAuth 令牌和时区参数。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use reqwest::Method;
use serde_json::Value;

use super::minimax_auth::{self, AuthRegion};
use super::paths::{expand_user_path, home_dir};
use super::{
    is_inactive_message, pick_number, pick_string, request, Adapter, AdapterContext, Outcome,
    ProbeResult, Readiness,
};
use crate::models::{DetectResult, LocateResult, RunStatus};

const STATUS_PATH: &str = "/minimax-cloud/api/v1/signin/status";
const CLAIM_PATH: &str = "/minimax-cloud/api/v1/signin/claim";
const DAY_UPCOMING: i64 = 1;
const DAY_CLAIMABLE: i64 = 2;
const DAY_CLAIMED: i64 = 3;
const CLAIM_CREDITED: i64 = 1;
const CLAIM_ALREADY: i64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CredentialSource {
    /// AutoCredit 独立授权，可自动续期。
    Independent,
    /// 客户端 auth.json 中的登录态。
    App,
}

#[derive(Clone, Debug)]
struct Credential {
    token: String,
    expires_at_ms: Option<i64>,
    region: AuthRegion,
    source: CredentialSource,
}

#[derive(Clone, Copy, Debug)]
struct StatusInfo {
    day_no: i64,
    status: i64,
    points: i64,
    bonus: i64,
}

impl StatusInfo {
    fn claimed(self) -> bool {
        self.status == DAY_CLAIMED
    }

    fn reward(self) -> i64 {
        self.points + self.bonus
    }
}

#[derive(Clone, Copy, Debug)]
struct ClaimInfo {
    result: i64,
    day_no: i64,
    points: i64,
    bonus: i64,
}

enum ApiFailure {
    Auth,
    Message(String),
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

/// 服务端要求 IANA 时区名，用系统时区；读取失败时按中国时区处理。
fn timezone_id() -> String {
    iana_time_zone::get_timezone().unwrap_or_else(|_| "Asia/Shanghai".to_string())
}

fn data_dir() -> PathBuf {
    for key in ["MINIMAX_DATA_DIR", "MAVIS_DATA_DIR"] {
        if let Some(value) = std::env::var_os(key).filter(|value| !value.is_empty()) {
            return PathBuf::from(value);
        }
    }
    home_dir().join(".minimax")
}

fn auth_candidates() -> Vec<(PathBuf, AuthRegion)> {
    let prod = data_dir().join("auth").join("prod");
    vec![
        (
            prod.join("cn").join("mcode-public").join("auth.json"),
            AuthRegion::Cn,
        ),
        (
            prod.join("io").join("mcode-public").join("auth.json"),
            AuthRegion::Global,
        ),
    ]
}

fn region_from_path(path: &Path) -> AuthRegion {
    let lower = path.to_string_lossy().to_lowercase();
    if lower
        .split(|ch| ch == '\\' || ch == '/')
        .any(|part| part == "io")
    {
        AuthRegion::Global
    } else {
        AuthRegion::Cn
    }
}

fn custom_candidates(custom_path: &str) -> Vec<(PathBuf, AuthRegion)> {
    let value = expand_user_path(custom_path);
    if value.is_empty() {
        return Vec::new();
    }
    let path = PathBuf::from(value);
    let region = region_from_path(&path);
    if !path.is_dir() {
        return vec![(path, region)];
    }
    let mut candidates = Vec::new();
    for (name, region) in [("cn", AuthRegion::Cn), ("io", AuthRegion::Global)] {
        candidates.push((
            path.join(name).join("mcode-public").join("auth.json"),
            region,
        ));
    }
    candidates.push((path.join("mcode-public").join("auth.json"), region));
    candidates.push((path.join("auth.json"), region));
    candidates
}

fn read_credential_at(path: &Path, region: AuthRegion) -> Option<Credential> {
    let text = fs::read_to_string(path).ok()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    let records = document.get("records")?.as_object()?;
    let mut best: Option<(i64, &Value)> = None;
    for (key, record) in records {
        if !key.starts_with("com.minimax.mcode.oauth.") {
            continue;
        }
        let expires = pick_number(record, &["expiresAtMs"]).unwrap_or(0);
        if best
            .as_ref()
            .map(|(current, _)| expires > *current)
            .unwrap_or(true)
        {
            best = Some((expires, record));
        }
    }
    let record = best?.1;
    let token = record.get("accessToken")?.as_str()?.trim().to_string();
    if token.is_empty() {
        return None;
    }
    let expires_at_ms = pick_number(record, &["expiresAtMs"]).filter(|value| *value > 0);
    Some(Credential {
        token,
        expires_at_ms,
        region,
        source: CredentialSource::App,
    })
}

fn load_credential(custom_path: Option<&str>) -> Result<Credential, String> {
    let mut candidates = Vec::new();
    if let Some(custom) = custom_path {
        candidates.extend(custom_candidates(custom));
    }
    candidates.extend(auth_candidates());
    for (path, region) in candidates {
        if !path.exists() {
            continue;
        }
        if let Some(credential) = read_credential_at(&path, region) {
            return Ok(credential);
        }
    }
    Err("未找到 MiniMax Code 登录态，请先打开并登录 MiniMax Code 客户端".into())
}

/// 优先使用独立授权（临近过期时自动续期），没有独立授权时回退客户端登录态。
async fn resolve_credential(custom_path: Option<&str>) -> Result<Credential, (RunStatus, String)> {
    match minimax_auth::ensure_access_token().await {
        Ok(Some(token)) => Ok(Credential {
            token: token.access_token,
            expires_at_ms: Some(token.expires_at_ms),
            region: token.region,
            source: CredentialSource::Independent,
        }),
        Ok(None) => load_credential(custom_path)
            .map_err(|message| (RunStatus::NeedsSetup, message)),
        Err(minimax_auth::EnsureError::Reauth(message)) => {
            Err((RunStatus::NeedsAuth, message))
        }
        Err(minimax_auth::EnsureError::Failed(message)) => Err((
            if is_inactive_message(&message) {
                RunStatus::Inactive
            } else {
                RunStatus::Failed
            },
            message,
        )),
    }
}

fn is_expired(credential: &Credential) -> bool {
    credential
        .expires_at_ms
        .map(|value| value <= now_ms())
        .unwrap_or(false)
}

fn expired_message(source: CredentialSource) -> String {
    match source {
        CredentialSource::Independent => {
            "MiniMax Code 独立授权续期失败，请在设置中重新授权".into()
        }
        CredentialSource::App => {
            "MiniMax Code 登录态已过期，请打开客户端刷新登录状态".into()
        }
    }
}

fn auth_message(source: CredentialSource) -> String {
    match source {
        CredentialSource::Independent => {
            "MiniMax Code 独立授权已失效，请在设置中重新授权".into()
        }
        CredentialSource::App => {
            "MiniMax Code 登录态已失效，请打开客户端重新登录".into()
        }
    }
}

fn base_ok(json: &Value) -> Result<(), String> {
    let Some(base) = json.get("base_resp") else {
        return Ok(());
    };
    let code = pick_number(base, &["status_code"]).unwrap_or(0);
    if code == 0 {
        return Ok(());
    }
    Err(pick_string(base, &["status_msg"])
        .unwrap_or_else(|| format!("MiniMax 返回状态码 {code}")))
}

fn parse_status(json: &Value) -> Result<StatusInfo, String> {
    base_ok(json)?;
    let days = json
        .get("data")
        .and_then(|data| data.get("days"))
        .and_then(Value::as_array)
        .ok_or_else(|| "签到状态缺少 days 字段".to_string())?;
    let today = days
        .iter()
        .find(|day| day.get("is_today").and_then(Value::as_bool) == Some(true))
        .ok_or_else(|| "签到状态缺少今日信息".to_string())?;
    Ok(StatusInfo {
        day_no: pick_number(today, &["day_no"]).unwrap_or(0),
        status: pick_number(today, &["status"]).unwrap_or(0),
        points: pick_number(today, &["points"]).unwrap_or(0),
        bonus: pick_number(today, &["bonus_points"]).unwrap_or(0),
    })
}

fn parse_claim(json: &Value) -> Result<ClaimInfo, String> {
    base_ok(json)?;
    let data = json
        .get("data")
        .ok_or_else(|| "签到结果缺少 data 字段".to_string())?;
    Ok(ClaimInfo {
        result: pick_number(data, &["claim_result"]).unwrap_or(0),
        day_no: pick_number(data, &["day_no"]).unwrap_or(0),
        points: pick_number(data, &["points"]).unwrap_or(0),
        bonus: pick_number(data, &["bonus_points"]).unwrap_or(0),
    })
}

async fn api_request(
    credential: &Credential,
    path: &str,
    method: Method,
    body: Option<Value>,
) -> Result<Value, ApiFailure> {
    let headers = [
        (
            "Authorization",
            format!("Bearer {}", credential.token),
        ),
        ("Accept", "application/json".to_string()),
        ("Content-Type", "application/json".to_string()),
    ];
    let timezone = timezone_id().replace('/', "%2F");
    let mut last_error = String::new();
    for host in credential.region.hosts() {
        let url = format!("{host}{path}?timezone_id={timezone}");
        match request(method.clone(), &url, &headers, body.clone(), 15_000).await {
            Ok(response) => {
                if response.status == 401 || response.status == 403 {
                    return Err(ApiFailure::Auth);
                }
                if !response.ok {
                    last_error = format!("HTTP {}", response.status);
                    continue;
                }
                return response
                    .json
                    .ok_or_else(|| ApiFailure::Message("MiniMax 接口返回无法解析".into()));
            }
            Err(error) => last_error = error,
        }
    }
    Err(ApiFailure::Message(format!("网络请求失败：{last_error}")))
}

async fn fetch_status(credential: &Credential) -> Result<StatusInfo, ApiFailure> {
    let json = api_request(credential, STATUS_PATH, Method::GET, None).await?;
    parse_status(&json).map_err(ApiFailure::Message)
}

async fn claim(credential: &Credential) -> Result<ClaimInfo, ApiFailure> {
    let json = api_request(
        credential,
        CLAIM_PATH,
        Method::POST,
        Some(serde_json::json!({})),
    )
    .await?;
    parse_claim(&json).map_err(ApiFailure::Message)
}

fn failure_outcome(failure: ApiFailure, source: CredentialSource) -> Outcome {
    match failure {
        ApiFailure::Auth => Outcome {
            status: RunStatus::NeedsAuth,
            message: auth_message(source),
            credits: None,
        },
        ApiFailure::Message(message) => Outcome {
            status: if is_inactive_message(&message) {
                RunStatus::Inactive
            } else {
                RunStatus::Failed
            },
            message,
            credits: None,
        },
    }
}

fn failure_probe(failure: ApiFailure, source: CredentialSource) -> ProbeResult {
    match failure {
        ApiFailure::Auth => ProbeResult {
            checked_in: false,
            status: RunStatus::NeedsAuth,
            message: auth_message(source),
            credits: None,
        },
        ApiFailure::Message(message) => ProbeResult {
            checked_in: false,
            status: if is_inactive_message(&message) {
                RunStatus::Inactive
            } else {
                RunStatus::Failed
            },
            message,
            credits: None,
        },
    }
}

fn resolve_probe_failure(status: RunStatus, message: String) -> ProbeResult {
    ProbeResult {
        checked_in: false,
        status,
        message,
        credits: None,
    }
}

fn resolve_outcome_failure(status: RunStatus, message: String) -> Outcome {
    Outcome {
        status,
        message,
        credits: None,
    }
}

pub struct MinimaxAdapter;

#[async_trait]
impl Adapter for MinimaxAdapter {
    fn readiness(&self, ctx: &AdapterContext) -> Readiness {
        if minimax_auth::load_token().is_some() {
            return Readiness {
                ready: true,
                message: "已使用独立授权，签到前自动续期".into(),
                status: None,
            };
        }
        match load_credential(ctx.custom_path.as_deref()) {
            Ok(credential) if is_expired(&credential) => Readiness {
                ready: false,
                message: expired_message(credential.source),
                status: Some(RunStatus::NeedsAuth),
            },
            Ok(_) => Readiness {
                ready: true,
                message: "已连接本机 MiniMax Code 登录态".into(),
                status: None,
            },
            Err(message) => Readiness {
                ready: false,
                message,
                status: Some(RunStatus::NeedsSetup),
            },
        }
    }

    async fn detect(&self, ctx: AdapterContext) -> DetectResult {
        let probe = self.probe(ctx).await;
        DetectResult {
            ok: !matches!(probe.status, RunStatus::NeedsAuth | RunStatus::NeedsSetup),
            message: probe.message,
            user_label: None,
        }
    }

    async fn probe(&self, ctx: AdapterContext) -> ProbeResult {
        let credential = match resolve_credential(ctx.custom_path.as_deref()).await {
            Ok(credential) => credential,
            Err((status, message)) => return resolve_probe_failure(status, message),
        };
        if is_expired(&credential) {
            return ProbeResult {
                checked_in: false,
                status: RunStatus::NeedsAuth,
                message: expired_message(credential.source),
                credits: None,
            };
        }
        match fetch_status(&credential).await {
            Ok(status) => {
                let checked_in = status.claimed();
                ProbeResult {
                    checked_in,
                    status: if checked_in {
                        RunStatus::Already
                    } else {
                        RunStatus::Idle
                    },
                    message: if checked_in {
                        format!("今日已签到（第 {} 天）", status.day_no)
                    } else {
                        "今日待签到".into()
                    },
                    credits: if checked_in {
                        Some(status.reward())
                    } else {
                        None
                    },
                }
            }
            Err(failure) => failure_probe(failure, credential.source),
        }
    }

    async fn check_in(&self, ctx: AdapterContext) -> Outcome {
        let credential = match resolve_credential(ctx.custom_path.as_deref()).await {
            Ok(credential) => credential,
            Err((status, message)) => return resolve_outcome_failure(status, message),
        };
        if is_expired(&credential) {
            return Outcome {
                status: RunStatus::NeedsAuth,
                message: expired_message(credential.source),
                credits: None,
            };
        }

        let status = match fetch_status(&credential).await {
            Ok(status) => status,
            Err(failure) => return failure_outcome(failure, credential.source),
        };
        if status.claimed() {
            return Outcome {
                status: RunStatus::Already,
                message: format!("今日已签到（第 {} 天）", status.day_no),
                credits: Some(status.reward()),
            };
        }
        if status.status == DAY_UPCOMING {
            return Outcome {
                status: RunStatus::Inactive,
                message: "今日签到尚未开放".into(),
                credits: None,
            };
        }
        if status.status != DAY_CLAIMABLE {
            return Outcome {
                status: RunStatus::Unavailable,
                message: "今日暂无可用签到奖励".into(),
                credits: None,
            };
        }

        match claim(&credential).await {
            Ok(result) => {
                let reward = result.points + result.bonus;
                if result.result == CLAIM_CREDITED {
                    Outcome {
                        status: RunStatus::Success,
                        message: format!("签到成功，+{reward} 积分（第 {} 天）", result.day_no),
                        credits: Some(reward),
                    }
                } else if result.result == CLAIM_ALREADY {
                    Outcome {
                        status: RunStatus::Already,
                        message: format!("今日已签到（第 {} 天）", result.day_no),
                        credits: Some(reward),
                    }
                } else {
                    Outcome {
                        status: RunStatus::Failed,
                        message: format!("签到返回未知结果 {}", result.result),
                        credits: None,
                    }
                }
            }
            Err(failure) => failure_outcome(failure, credential.source),
        }
    }

    fn locate(&self, ctx: &AdapterContext) -> Option<LocateResult> {
        let mut candidates = Vec::new();
        if let Some(custom) = ctx.custom_path.as_deref() {
            candidates.extend(custom_candidates(custom));
        }
        candidates.extend(auth_candidates());
        for (path, _) in candidates {
            if path.exists() {
                let display = path.to_string_lossy().to_string();
                return Some(LocateResult {
                    ok: true,
                    message: format!("已找到 MiniMax Code 登录态：{display}"),
                    data_path: Some(display),
                    exe_path: None,
                });
            }
        }
        Some(LocateResult {
            ok: false,
            message: "未找到 MiniMax Code 登录态，请先打开并登录客户端".into(),
            data_path: None,
            exe_path: None,
        })
    }
}

