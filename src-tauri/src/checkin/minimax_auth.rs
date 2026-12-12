//! MiniMax Code 独立 OAuth 设备码授权。
//!
//! 与客户端 `auth.json` 完全隔离：AutoCredit 持有自己的 access / refresh token，
//! 保存前用 DPAPI 加密，签到前自动续期，因此不需要每天打开 MiniMax Code 客户端。

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{pick_number, pick_string};

const CLIENT_ID: &str = "mcode-public";
const SCOPE: &str = "agent.default";
const AUDIENCE: &str = "agent-backend";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// 距离过期不足 5 分钟时提前续期。
const REFRESH_WINDOW_MS: i64 = 5 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthRegion {
    Cn,
    Global,
}

impl AuthRegion {
    pub fn account_origin(self) -> &'static str {
        match self {
            AuthRegion::Cn => "https://account.minimax.cn",
            AuthRegion::Global => "https://account.minimax.io",
        }
    }

    pub fn hosts(self) -> &'static [&'static str] {
        match self {
            AuthRegion::Cn => &["https://agent.minimaxi.com", "https://agent.minimax.cn"],
            AuthRegion::Global => &["https://agent.minimax.io"],
        }
    }

    fn other(self) -> Self {
        match self {
            AuthRegion::Cn => AuthRegion::Global,
            AuthRegion::Global => AuthRegion::Cn,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredToken {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_ms: i64,
    pub region: AuthRegion,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub authorized: bool,
    pub region: Option<AuthRegion>,
    pub expires_at_ms: Option<i64>,
    pub can_refresh: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStart {
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: i64,
    pub interval: i64,
    pub region: AuthRegion,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PollState {
    Pending,
    Authorized,
    Denied,
    Expired,
    Error,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthPoll {
    pub state: PollState,
    pub message: Option<String>,
}

pub enum EnsureError {
    /// 授权已失效，需要重新授权。
    Reauth(String),
    /// 网络或服务异常，可稍后重试。
    Failed(String),
}

#[derive(Clone)]
struct Pending {
    device_code: String,
    code_verifier: String,
    region: AuthRegion,
    expires_at_ms: i64,
    interval_ms: i64,
    next_poll_ms: i64,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

fn token_path() -> PathBuf {
    crate::store::data_dir().join("minimax-auth.bin")
}

fn pending_slot() -> &'static Mutex<Option<Pending>> {
    static SLOT: OnceLock<Mutex<Option<Pending>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn refresh_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

pub fn load_token() -> Option<StoredToken> {
    let encrypted = fs::read(token_path()).ok()?;
    let plain = crate::store::dpapi::unprotect(&encrypted)?;
    let token: StoredToken = serde_json::from_slice(&plain).ok()?;
    if token.access_token.trim().is_empty() {
        return None;
    }
    Some(token)
}

pub fn save_token(token: &StoredToken) -> Result<(), String> {
    let dir = crate::store::data_dir();
    fs::create_dir_all(&dir).map_err(|error| format!("无法创建数据目录：{error}"))?;
    let plain = serde_json::to_vec(token).map_err(|error| format!("无法序列化授权：{error}"))?;
    let encrypted = crate::store::dpapi::protect(&plain)?;
    fs::write(token_path(), encrypted).map_err(|error| format!("无法保存授权：{error}"))
}

pub fn clear_token() {
    let path = token_path();
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

pub fn auth_status() -> AuthStatus {
    match load_token() {
        Some(token) => AuthStatus {
            authorized: true,
            region: Some(token.region),
            expires_at_ms: Some(token.expires_at_ms),
            can_refresh: !token.refresh_token.trim().is_empty(),
        },
        None => AuthStatus {
            authorized: false,
            region: None,
            expires_at_ms: None,
            can_refresh: false,
        },
    }
}

fn needs_refresh(token: &StoredToken) -> bool {
    token.expires_at_ms - now_ms() <= REFRESH_WINDOW_MS
}

/// 返回可用的独立授权令牌；未授权时返回 `Ok(None)`，由调用方回退客户端登录态。
pub async fn ensure_access_token() -> Result<Option<StoredToken>, EnsureError> {
    let Some(token) = load_token() else {
        return Ok(None);
    };
    if !needs_refresh(&token) {
        return Ok(Some(token));
    }

    let _guard = refresh_lock().lock().await;
    // 其他调用可能已完成续期，重新读取后再判断。
    let Some(token) = load_token() else {
        return Ok(None);
    };
    if !needs_refresh(&token) {
        return Ok(Some(token));
    }
    match refresh(&token).await {
        Ok(next) => {
            save_token(&next).map_err(EnsureError::Failed)?;
            Ok(Some(next))
        }
        Err(RefreshError::Reauth(message)) => {
            // 保留本地令牌，让界面持续提示重新授权；用户可手动撤销。
            Err(EnsureError::Reauth(message))
        }
        Err(RefreshError::Failed(message)) => Err(EnsureError::Failed(message)),
    }
}

enum RefreshError {
    Reauth(String),
    Failed(String),
}

async fn refresh(token: &StoredToken) -> Result<StoredToken, RefreshError> {
    let url = format!("{}/oauth2/token", token.region.account_origin());
    let (status, json) = post_form(
        &url,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", token.refresh_token.trim()),
            ("client_id", CLIENT_ID),
            ("scope", SCOPE),
            ("audience", AUDIENCE),
        ],
    )
    .await
    .map_err(RefreshError::Failed)?;
    let Some(json) = json else {
        return Err(RefreshError::Failed(format!(
            "授权服务返回无法解析（HTTP {status}）"
        )));
    };
    let data = json.get("data").unwrap_or(&json);
    if let Some(access) = pick_string(data, &["access_token", "accessToken"])
        .filter(|value| !value.is_empty())
    {
        let refresh_token = pick_string(data, &["refresh_token", "refreshToken"])
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| token.refresh_token.clone());
        let expires_in = pick_number(data, &["expires_in", "expiresIn"])
            .unwrap_or(3600)
            .max(60);
        return Ok(StoredToken {
            access_token: access,
            refresh_token,
            expires_at_ms: now_ms() + expires_in * 1000,
            region: token.region,
        });
    }

    let code = pick_string(data, &["error", "status", "error_code"])
        .unwrap_or_default()
        .to_lowercase();
    let description = pick_string(
        data,
        &["error_description", "message", "status_msg", "error_msg"],
    )
    .unwrap_or_else(|| format!("授权续期失败（HTTP {status}）"));
    if matches!(
        code.as_str(),
        "invalid_grant"
            | "invalid_request"
            | "invalid_client"
            | "unauthorized"
            | "access_denied"
            | "expired"
            | "expired_token"
    ) || matches!(status, 400 | 401 | 403)
    {
        Err(RefreshError::Reauth(format!(
            "MiniMax Code 独立授权已失效，请在设置中重新授权：{description}"
        )))
    } else {
        Err(RefreshError::Failed(description))
    }
}

fn preferred_region() -> AuthRegion {
    let prod = super::paths::home_dir()
        .join(".minimax")
        .join("auth")
        .join("prod");
    let cn = prod.join("cn").join("mcode-public").join("auth.json").exists();
    let io = prod.join("io").join("mcode-public").join("auth.json").exists();
    if !cn && io {
        AuthRegion::Global
    } else {
        AuthRegion::Cn
    }
}

pub async fn start_device_auth() -> Result<AuthStart, String> {
    let verifier = random_verifier();
    let challenge = pkce_challenge(&verifier);
    let region = preferred_region();
    let (region, json) = match request_device_code(region, &challenge).await {
        Ok(json) => (region, json),
        Err(error) => match request_device_code(region.other(), &challenge).await {
            Ok(json) => (region.other(), json),
            Err(_) => return Err(error),
        },
    };
    let data = json.get("data").unwrap_or(&json);
    let user_code = pick_string(data, &["user_code", "userCode"])
        .ok_or_else(|| "授权服务未返回设备码".to_string())?;
    let device_code = pick_string(data, &["device_code", "deviceCode"])
        .ok_or_else(|| "授权服务未返回设备标识".to_string())?;
    let verification_uri = pick_string(data, &["verification_uri", "verification_url"])
        .ok_or_else(|| "授权服务未返回授权地址".to_string())?;
    let verification_uri_complete =
        pick_string(data, &["verification_uri_complete", "verificationUriComplete"])
            .unwrap_or_else(|| verification_uri.clone());
    let expires_in = pick_number(data, &["expires_in", "expiresIn"])
        .unwrap_or(600)
        .clamp(60, 1800);
    let interval = pick_number(data, &["interval", "poll_interval"])
        .unwrap_or(5)
        .clamp(2, 30);

    if let Ok(mut guard) = pending_slot().lock() {
        *guard = Some(Pending {
            device_code,
            code_verifier: verifier,
            region,
            expires_at_ms: now_ms() + expires_in * 1000,
            interval_ms: interval * 1000,
            next_poll_ms: now_ms() + interval * 1000,
        });
    }

    Ok(AuthStart {
        user_code,
        verification_uri,
        verification_uri_complete,
        expires_in,
        interval,
        region,
    })
}

pub fn cancel_device_auth() {
    if let Ok(mut guard) = pending_slot().lock() {
        *guard = None;
    }
}

pub async fn poll_device_auth() -> Result<AuthPoll, String> {
    let pending = {
        let mut guard = pending_slot()
            .lock()
            .map_err(|_| "授权状态不可用".to_string())?;
        let Some(current) = guard.clone() else {
            return Ok(AuthPoll {
                state: PollState::Error,
                message: Some("授权会话已结束，请重新发起授权".into()),
            });
        };
        if now_ms() >= current.expires_at_ms {
            *guard = None;
            return Ok(AuthPoll {
                state: PollState::Expired,
                message: Some("授权码已过期，请重新发起授权".into()),
            });
        }
        if now_ms() < current.next_poll_ms {
            return Ok(AuthPoll {
                state: PollState::Pending,
                message: None,
            });
        }
        current
    };

    let url = format!("{}/oauth2/token", pending.region.account_origin());
    let response = post_form(
        &url,
        &[
            ("grant_type", DEVICE_GRANT),
            ("device_code", pending.device_code.as_str()),
            ("client_id", CLIENT_ID),
            ("code_verifier", pending.code_verifier.as_str()),
        ],
    )
    .await;

    let (status, json) = match response {
        Ok(value) => value,
        Err(error) => {
            // 网络异常不结束授权会话，下一次轮询继续尝试。
            if let Ok(mut guard) = pending_slot().lock() {
                if let Some(current) = guard.as_mut() {
                    current.next_poll_ms = now_ms() + current.interval_ms;
                }
            }
            return Ok(AuthPoll {
                state: PollState::Pending,
                message: Some(error),
            });
        }
    };

    let Some(json) = json else {
        finish_pending();
        return Ok(AuthPoll {
            state: PollState::Error,
            message: Some(format!("授权服务返回无法解析（HTTP {status}）")),
        });
    };
    let data = json.get("data").unwrap_or(&json);

    if let Some(access) = pick_string(data, &["access_token", "accessToken"])
        .filter(|value| !value.is_empty())
    {
        let Some(refresh_token) = pick_string(data, &["refresh_token", "refreshToken"])
            .filter(|value| !value.is_empty())
        else {
            finish_pending();
            return Ok(AuthPoll {
                state: PollState::Error,
                message: Some("授权响应缺少刷新令牌，请重新授权".into()),
            });
        };
        let expires_in = pick_number(data, &["expires_in", "expiresIn"])
            .unwrap_or(3600)
            .max(60);
        let token = StoredToken {
            access_token: access,
            refresh_token,
            expires_at_ms: now_ms() + expires_in * 1000,
            region: pending.region,
        };
        finish_pending();
        save_token(&token)?;
        return Ok(AuthPoll {
            state: PollState::Authorized,
            message: None,
        });
    }

    let state = pick_string(data, &["status", "error", "error_code"])
        .unwrap_or_default()
        .to_lowercase();
    match state.as_str() {
        "pending" | "authorization_pending" | "" => {
            advance_pending(pending.interval_ms);
            Ok(AuthPoll {
                state: PollState::Pending,
                message: None,
            })
        }
        "slow_down" | "slowdown" => {
            let interval = pending.interval_ms + 5000;
            if let Ok(mut guard) = pending_slot().lock() {
                if let Some(current) = guard.as_mut() {
                    current.interval_ms = interval;
                }
            }
            advance_pending(interval);
            Ok(AuthPoll {
                state: PollState::Pending,
                message: None,
            })
        }
        "denied" | "access_denied" | "authorization_denied" => {
            finish_pending();
            Ok(AuthPoll {
                state: PollState::Denied,
                message: Some("授权已被拒绝，请重新发起授权".into()),
            })
        }
        "expired" | "expired_token" | "code_expired" => {
            finish_pending();
            Ok(AuthPoll {
                state: PollState::Expired,
                message: Some("授权码已过期，请重新发起授权".into()),
            })
        }
        _ => {
            finish_pending();
            let description = pick_string(
                data,
                &["error_description", "message", "status_msg", "error_msg"],
            )
            .unwrap_or_else(|| format!("授权失败（HTTP {status}）"));
            Ok(AuthPoll {
                state: PollState::Error,
                message: Some(description),
            })
        }
    }
}

fn advance_pending(delay_ms: i64) {
    if let Ok(mut guard) = pending_slot().lock() {
        if let Some(current) = guard.as_mut() {
            current.next_poll_ms = now_ms() + delay_ms;
        }
    }
}

fn finish_pending() {
    if let Ok(mut guard) = pending_slot().lock() {
        *guard = None;
    }
}

async fn request_device_code(
    region: AuthRegion,
    challenge: &str,
) -> Result<Value, String> {
    let url = format!("{}/oauth2/device/code", region.account_origin());
    let (status, json) = post_form(
        &url,
        &[
            ("client_id", CLIENT_ID),
            ("scope", SCOPE),
            ("audience", AUDIENCE),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
        ],
    )
    .await?;
    let Some(json) = json else {
        return Err(format!("授权服务返回无法解析（HTTP {status}）"));
    };
    if !(200..300).contains(&status) {
        let error = pick_string(
            json.get("data").unwrap_or(&json),
            &["error_description", "message", "error", "status_msg"],
        )
        .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(format!("无法获取授权码：{error}"));
    }
    Ok(json)
}

async fn post_form(url: &str, params: &[(&str, &str)]) -> Result<(u16, Option<Value>), String> {
    let response = super::client()
        .post(url)
        .timeout(std::time::Duration::from_secs(15))
        .header(reqwest::header::ACCEPT, "application/json")
        .form(&params)
        .send()
        .await
        .map_err(|error| format!("网络请求失败：{error}"))?;
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    Ok((status, serde_json::from_str::<Value>(&text).ok()))
}

fn random_verifier() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}
