//! 豆包静默签到：读取本机豆包客户端的登录 Cookie，直接调用非公开接口。
//!
//! 该模式为实验功能，默认关闭；Cookie 只在本机内存中解密使用，不落盘、不上传、不写日志。

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use percent_encoding::percent_decode_str;
use rusqlite::{Connection, DatabaseName};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{AdapterContext, Outcome, ProbeResult};
use crate::models::{DetectResult, RunStatus};

const DETAIL_URL: &str = "https://www.doubao.com/alice/ug/campaign/v3/detail/";
const CHECKIN_URL: &str = "https://www.doubao.com/alice/ug/campaign/landing/checkin";
const CAMPAIGN_GROUP: &str = "pc_incentive_task_mvp_v3";
const LOGIN_INVALID: i64 = 710012001;
const RISK_BLOCKED: i64 = 710010702;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

struct CookieJar {
    cookies: HashMap<String, String>,
    uid: String,
    device_id: String,
    install_id: String,
    pc_version: String,
}

struct SilentStatus {
    checked_in: bool,
    credits: Option<i64>,
    continuous_days: i64,
}

enum Claim {
    Signed { credits: Option<i64>, days: i64 },
    Already,
}

#[derive(Debug)]
enum SilentError {
    MissingCookie,
    CookieUnreadable(String),
    Auth,
    NoTask,
    Risk,
    Http(String),
    Other(String),
}

impl SilentError {
    fn describe(&self) -> String {
        match self {
            Self::MissingCookie => "未找到豆包登录态，请先打开并登录豆包客户端".into(),
            Self::CookieUnreadable(detail) => format!("无法读取豆包登录 Cookie：{detail}"),
            Self::Auth => "豆包登录已过期，请重新打开豆包客户端".into(),
            Self::NoTask => {
                "当前豆包账号没有每日签到任务（仅个人账号支持，企业/飞书工作账号不支持）".into()
            }
            Self::Risk => {
                "豆包官方风控中（710010702），请过几个小时或明天再试，不要反复重试".into()
            }
            Self::Http(detail) => format!("豆包静默签到失败：{detail}"),
            Self::Other(detail) => format!("豆包签到失败：{detail}"),
        }
    }

    fn status(&self) -> RunStatus {
        match self {
            Self::MissingCookie | Self::Auth => RunStatus::NeedsAuth,
            Self::CookieUnreadable(_) => RunStatus::NeedsSetup,
            Self::NoTask | Self::Risk => RunStatus::Unavailable,
            Self::Http(_) | Self::Other(_) => RunStatus::Failed,
        }
    }

    fn into_outcome(self) -> Outcome {
        let status = self.status();
        Outcome {
            status,
            message: self.describe(),
            credits: None,
        }
    }

    fn into_probe(self) -> ProbeResult {
        let status = self.status();
        ProbeResult {
            checked_in: false,
            status,
            message: self.describe(),
            credits: None,
        }
    }
}

pub async fn probe(_ctx: &AdapterContext) -> ProbeResult {
    let jar = match load_cookie_jar() {
        Ok(jar) => jar,
        Err(error) => return error.into_probe(),
    };
    match fetch_status(&jar).await {
        Ok(status) if status.checked_in => ProbeResult {
            checked_in: true,
            status: RunStatus::Already,
            message: "今日已签到".into(),
            credits: status.credits,
        },
        Ok(_) => ProbeResult {
            checked_in: false,
            status: RunStatus::Idle,
            message: "今日待签到".into(),
            credits: None,
        },
        Err(error) => error.into_probe(),
    }
}

pub async fn check_in(_ctx: &AdapterContext) -> Outcome {
    let jar = match load_cookie_jar() {
        Ok(jar) => jar,
        Err(error) => return error.into_outcome(),
    };
    let status = match fetch_status(&jar).await {
        Ok(status) => status,
        Err(error) => return error.into_outcome(),
    };
    if status.checked_in {
        return Outcome {
            status: RunStatus::Already,
            message: "今日已签到，已自动跳过".into(),
            credits: status.credits,
        };
    }
    match claim(&jar).await {
        Ok(Claim::Already) => Outcome {
            status: RunStatus::Already,
            message: "今日已签到，已自动跳过".into(),
            credits: status.credits,
        },
        Ok(Claim::Signed { credits, days }) => {
            let credits = credits.or(status.credits);
            let days = if days > 0 {
                days
            } else {
                status.continuous_days + 1
            };
            Outcome {
                status: RunStatus::Success,
                message: match credits {
                    Some(value) if value != 0 => {
                        format!("签到成功，+{value} 额度（连续 {days} 天）")
                    }
                    _ => "签到成功".into(),
                },
                credits,
            }
        }
        Err(error) => error.into_outcome(),
    }
}

pub async fn detect(_ctx: &AdapterContext) -> DetectResult {
    let jar = match load_cookie_jar() {
        Ok(jar) => jar,
        Err(error) => {
            return DetectResult {
                ok: false,
                message: error.describe(),
                user_label: None,
            }
        }
    };
    match fetch_status(&jar).await {
        Ok(status) => DetectResult {
            ok: true,
            message: if status.checked_in {
                "豆包已登录，今日已签到".into()
            } else {
                "豆包已登录，今日待签到".into()
            },
            user_label: None,
        },
        Err(error) => DetectResult {
            ok: false,
            message: error.describe(),
            user_label: None,
        },
    }
}

async fn fetch_status(jar: &CookieJar) -> Result<SilentStatus, SilentError> {
    let url = api_url(DETAIL_URL, jar)?;
    let value = post_json(url, jar, json!({ "campaign_group_code": CAMPAIGN_GROUP })).await?;
    let code = code_of(&value);
    if code == LOGIN_INVALID {
        return Err(SilentError::Auth);
    }
    if code == RISK_BLOCKED {
        return Err(SilentError::Risk);
    }
    if code != 0 {
        return Err(SilentError::Other(format!(
            "任务面板返回异常：{}（code {}）",
            message_of(&value),
            code
        )));
    }
    let tasks = value
        .pointer("/data/tasks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(task) = tasks.iter().find(|task| {
        task.get("task_kind").and_then(Value::as_str) == Some("daily_signin")
            || task.get("campaign_code").and_then(Value::as_str) == Some("daily_signin")
    }) else {
        return Err(SilentError::NoTask);
    };
    let daily = task.get("daily_checkin").cloned().unwrap_or(Value::Null);
    Ok(SilentStatus {
        checked_in: daily
            .get("checked_in_today")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        credits: daily
            .pointer("/reward/reward_amount")
            .and_then(Value::as_i64),
        continuous_days: daily
            .get("continuous_days")
            .and_then(Value::as_i64)
            .unwrap_or(0),
    })
}

async fn claim(jar: &CookieJar) -> Result<Claim, SilentError> {
    let url = api_url(CHECKIN_URL, jar)?;
    let value = post_json(url, jar, json!({ "scene": CAMPAIGN_GROUP })).await?;
    let code = code_of(&value);
    if code == LOGIN_INVALID {
        return Err(SilentError::Auth);
    }
    if code == RISK_BLOCKED {
        return Err(SilentError::Risk);
    }
    if code != 0 {
        return Err(SilentError::Other(format!(
            "{}（code {}）",
            message_of(&value),
            code
        )));
    }
    if value
        .pointer("/data/idempotent")
        .and_then(Value::as_bool)
        == Some(true)
    {
        return Ok(Claim::Already);
    }
    if let Some(biz) = value.pointer("/data/biz_error") {
        let biz_code = biz
            .get("code")
            .map(|code| {
                code.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| code.to_string())
            })
            .unwrap_or_default();
        match biz_code.as_str() {
            "4" => return Ok(Claim::Already),
            "0" | "6" => {}
            _ => {
                return Err(SilentError::Other(
                    biz.get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("领取未成功（code {biz_code}）")),
                ))
            }
        }
    }
    let data = value.get("data");
    let checked = data
        .and_then(|data| data.get("checked_in"))
        .and_then(Value::as_bool);
    let reward_amount = data
        .and_then(|data| data.get("reward_amount"))
        .and_then(Value::as_i64);
    let continuous_days = data
        .and_then(|data| data.get("continuous_days"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    // 只有响应明确确认签到成功（checked_in=true 或带奖励/连续天数）才算完成，
    // 避免接口结构变化或空 data 被误判为成功而漏签。
    let confirmed = checked == Some(true) || reward_amount.is_some() || continuous_days > 0;
    if checked == Some(false) || !confirmed {
        return Err(SilentError::Other(
            "豆包未确认签到完成，请稍后重试".into(),
        ));
    }
    Ok(Claim::Signed {
        credits: reward_amount,
        days: continuous_days,
    })
}

async fn post_json(url: reqwest::Url, jar: &CookieJar, body: Value) -> Result<Value, SilentError> {
    let cookie = jar
        .cookies
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ");
    let csrf = jar
        .cookies
        .get("passport_csrf_token")
        .or_else(|| jar.cookies.get("passport_csrf_token_default"));
    let ua = if jar.device_id.is_empty() {
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) DoubaoDesktop/2.32.6 Chrome/147.0.7727.149 Safari/537.36".to_string()
    } else {
        format!(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Safari/537.36 SamanthaDoubao/{}",
            jar.pc_version
        )
    };
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::COOKIE,
        reqwest::header::HeaderValue::from_str(&cookie)
            .map_err(|_| SilentError::CookieUnreadable("Cookie 包含无法发送的字符".into()))?,
    );
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("application/json, text/plain, */*"),
    );
    headers.insert(
        reqwest::header::REFERER,
        reqwest::header::HeaderValue::from_static("https://www.doubao.com/pc/agent-explore"),
    );
    headers.insert(
        reqwest::header::ORIGIN,
        reqwest::header::HeaderValue::from_static("https://www.doubao.com"),
    );
    headers.insert(
        reqwest::header::USER_AGENT,
        reqwest::header::HeaderValue::from_str(&ua)
            .unwrap_or_else(|_| reqwest::header::HeaderValue::from_static("AutoCredit")),
    );
    headers.insert(
        reqwest::header::HeaderName::from_static("agw-js-conv"),
        reqwest::header::HeaderValue::from_static("str"),
    );
    if let Some(csrf) = csrf {
        if let Ok(value) = reqwest::header::HeaderValue::from_str(csrf) {
            headers.insert(
                reqwest::header::HeaderName::from_static("x-tt-passport-csrf-token"),
                value,
            );
        }
    }
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|error| SilentError::Http(format!("客户端初始化失败：{error}")))?;
    let response = client
        .post(url)
        .headers(headers)
        .json(&body)
        .send()
        .await
        .map_err(|error| SilentError::Http(format!("请求失败：{error}")))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| SilentError::Http(format!("读取响应失败：{error}")))?;
    serde_json::from_str(&text)
        .map_err(|_| SilentError::Http(format!("接口返回无法解析（HTTP {}）", status.as_u16())))
}

fn api_url(base: &str, jar: &CookieJar) -> Result<reqwest::Url, SilentError> {
    let mut url =
        reqwest::Url::parse(base).map_err(|error| SilentError::Http(format!("接口地址无效：{error}")))?;
    let (web_id, tea_uuid) = derived_ids(&jar.uid);
    {
        let mut query = url.query_pairs_mut();
        if jar.device_id.is_empty() {
            for (key, value) in [
                ("version_code", "20800"),
                ("language", "zh"),
                ("device_platform", "web"),
                ("doubao_device_platform", "web"),
                ("aid", "497858"),
                ("real_aid", "497858"),
                ("pkg_type", "release_version"),
                ("pc_version", "2.32.6"),
                ("doubao_pc_version", "5.72.66"),
                ("samantha_web", "1"),
                ("web_platform", "desktop"),
                ("use-olympus-account", "1"),
                ("web_tab_id", "0"),
            ] {
                query.append_pair(key, value);
            }
            query.append_pair("web_id", &web_id);
            query.append_pair("tea_uuid", &tea_uuid);
            query.append_pair("device_id", "");
            query.append_pair("region", "");
            query.append_pair("sys_region", "");
        } else {
            let version = if jar.pc_version.is_empty() {
                "2.32.6"
            } else {
                jar.pc_version.as_str()
            };
            for (key, value) in [
                ("version_code", "20800"),
                ("language", "zh"),
                ("device_platform", "web"),
                ("doubao_device_platform", "desktop"),
                ("aid", "582478"),
                ("os", "windows"),
                ("real_aid", "582478"),
                ("pkg_type", "release_version"),
            ] {
                query.append_pair(key, value);
            }
            query.append_pair("device_id", &jar.device_id);
            query.append_pair("pc_version", version);
            query.append_pair("doubao_pc_version", version);
            query.append_pair("web_id", &web_id);
            query.append_pair("tea_uuid", &jar.device_id);
            query.append_pair("region", "CN");
            query.append_pair("sys_region", "CN");
            query.append_pair("samantha_web", "1");
            query.append_pair("web_platform", "desktop");
            query.append_pair("use-olympus-account", "1");
            query.append_pair("runtime", "web");
            query.append_pair("runtime_version", "3.47.0");
            query.append_pair("client_platform", "pc_client");
            query.append_pair("channel", "win");
            query.append_pair("fp", &format!("verify_{}", jar.device_id));
            if !jar.install_id.is_empty() {
                query.append_pair("iid", &jar.install_id);
            }
        }
    }
    Ok(url)
}

fn load_cookie_jar() -> Result<CookieJar, SilentError> {
    let data_dir = doubao_data_dir();
    if !data_dir.exists() {
        return Err(SilentError::MissingCookie);
    }
    let local_state = fs::read_to_string(data_dir.join("Local State"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .ok_or_else(|| SilentError::CookieUnreadable("找不到豆包 Local State".into()))?;
    let key = master_key(&local_state)
        .ok_or_else(|| SilentError::CookieUnreadable("无法解密 Cookie 密钥".into()))?;
    let (device_id, install_id, pc_version) = device_info(&local_state, &data_dir);
    let mut unreadable: Option<String> = None;
    for profile in profile_names(&data_dir, &local_state) {
        let mut paths = vec![
            data_dir.join(&profile).join("Network").join("Cookies"),
            data_dir.join(&profile).join("Cookies"),
        ];
        paths.dedup();
        for path in paths {
            if !path.exists() {
                continue;
            }
            let bytes = match read_db_bytes(&path, &profile) {
                Ok(bytes) => bytes,
                Err(error) => {
                    unreadable.get_or_insert(error);
                    continue;
                }
            };
            let cookies = match cookies_from_db(&bytes, &key) {
                Ok(cookies) => cookies,
                Err(error) => {
                    unreadable.get_or_insert(error);
                    continue;
                }
            };
            if !cookies.contains_key("sessionid") && !cookies.contains_key("sessionid_ss") {
                continue;
            }
            let uid = cookie_uid(&cookies);
            return Ok(CookieJar {
                cookies,
                uid,
                device_id,
                install_id,
                pc_version,
            });
        }
    }
    if let Some(error) = unreadable {
        return Err(SilentError::CookieUnreadable(error));
    }
    Err(SilentError::MissingCookie)
}
fn doubao_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Doubao")
        .join("User Data")
}

fn profile_names(data_dir: &Path, local_state: &Value) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(last) = local_state
        .pointer("/profile/last_used")
        .and_then(Value::as_str)
    {
        names.push(last.to_string());
    }
    if !names.iter().any(|name| name == "Default") {
        names.push("Default".to_string());
    }
    if let Some(info) = local_state
        .pointer("/profile/info_cache")
        .and_then(Value::as_object)
    {
        for name in info.keys() {
            if !names.iter().any(|existing| existing == name) {
                names.push(name.clone());
            }
        }
    }
    if let Ok(entries) = fs::read_dir(data_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if (name == "Default" || name.starts_with("Profile ")) && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn device_info(local_state: &Value, data_dir: &Path) -> (String, String, String) {
    let device_id = local_state
        .pointer("/aha/device/device_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let install_id = local_state
        .pointer("/aha/device/install_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut versions = Vec::new();
    if let Ok(entries) = fs::read_dir(data_dir.join("hot_fix")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.chars().next().map(|ch| ch.is_ascii_digit()).unwrap_or(false) {
                versions.push(name.split('_').next().unwrap_or("").to_string());
            }
        }
    }
    versions.sort_by(|a, b| {
        let parse = |value: &str| -> Vec<u32> {
            value
                .split('.')
                .filter_map(|part| part.parse::<u32>().ok())
                .collect()
        };
        parse(a).cmp(&parse(b))
    });
    let pc_version = versions
        .pop()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "2.32.6".to_string());
    (device_id, install_id, pc_version)
}

fn master_key(local_state: &Value) -> Option<Vec<u8>> {
    let encoded = local_state
        .pointer("/os_crypt/encrypted_key")
        .and_then(Value::as_str)?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    if raw.len() < 5 || &raw[..5] != b"DPAPI" {
        return None;
    }
    crate::store::dpapi::unprotect(&raw[5..])
}

fn cookies_from_db(bytes: &[u8], key: &[u8]) -> Result<HashMap<String, String>, String> {
    if bytes.is_empty() {
        return Err("Cookie 数据库为空".into());
    }
    if bytes.len() > i32::MAX as usize {
        return Err("Cookie 数据库过大".into());
    }
    let mut connection =
        Connection::open_in_memory().map_err(|error| format!("无法打开 Cookie 数据库：{error}"))?;
    // 直接在内存中反序列化数据库镜像，Cookie 不写入磁盘。
    let ptr = unsafe { rusqlite::ffi::sqlite3_malloc(bytes.len() as i32) };
    if ptr.is_null() {
        return Err("无法分配 Cookie 数据库内存".into());
    }
    let data = unsafe {
        let dst = ptr as *mut u8;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        // SQLite 内存反序列化不支持 WAL 头部，会把读取版本 2 当成需要打开 -wal 文件；
        // 这里只读取镜像内容，将头部归一为回滚日志格式后再反序列化。
        if bytes.len() >= 20 && (*dst.add(18) == 2 || *dst.add(19) == 2) {
            *dst.add(18) = 1;
            *dst.add(19) = 1;
        }
        rusqlite::serialize::OwnedData::from_raw_nonnull(
            std::ptr::NonNull::new(dst).expect("sqlite allocation"),
            bytes.len(),
        )
    };
    connection
        .deserialize(DatabaseName::Main, data, true)
        .map_err(|error| format!("无法打开 Cookie 数据库：{error}"))?;
    let mut statement = connection
        .prepare(
            "SELECT host_key, name, value, encrypted_value FROM cookies \
             WHERE host_key LIKE '%doubao.com%'",
        )
        .map_err(|error| format!("无法查询 Cookie 数据库：{error}"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<Vec<u8>>>(3)?,
            ))
        })
        .map_err(|error| format!("无法读取 Cookie 行：{error}"))?;
    let mut best: HashMap<String, (usize, String)> = HashMap::new();
    let mut total_rows = 0usize;
    for row in rows.flatten() {
        total_rows += 1;
        let (host, name, plain, encrypted) = row;
        let value = match plain.filter(|value| !value.is_empty()) {
            Some(value) => Some(value),
            None => encrypted
                .as_deref()
                .and_then(|value| decrypt_cookie(value, key, &host)),
        };
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            continue;
        };
        let host_len = host.len();
        if best
            .get(&name)
            .map(|(length, _)| host_len >= *length)
            .unwrap_or(true)
        {
            best.insert(name, (host_len, value));
        }
    }
    if best.is_empty() && total_rows > 0 {
        return Err("Cookie 解密失败，可能为客户端新版加密格式或登录态已失效".into());
    }
    Ok(best
        .into_iter()
        .map(|(name, (_, value))| (name, value))
        .collect::<HashMap<_, _>>())
}

fn decrypt_cookie(value: &[u8], key: &[u8], host: &str) -> Option<String> {
    if value.len() >= 3 && (&value[..3] == b"v10" || &value[..3] == b"v11") {
        if value.len() < 3 + 12 + 16 {
            return None;
        }
        let cipher = Aes256Gcm::new_from_slice(key).ok()?;
        let nonce = Nonce::from_slice(&value[3..15]);
        let plain = cipher.decrypt(nonce, &value[15..]).ok()?;
        let bytes = if plain.len() > 32 {
            let host_hash = Sha256::digest(host.as_bytes());
            if plain[..32] == host_hash[..] {
                &plain[32..]
            } else {
                plain.as_slice()
            }
        } else {
            plain.as_slice()
        };
        let text = String::from_utf8_lossy(bytes).to_string();
        if !text.is_empty() && text.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
            return Some(text);
        }
        return None;
    }
    let text = String::from_utf8_lossy(value).to_string();
    if !text.is_empty() && text.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        Some(text)
    } else {
        None
    }
}

fn cookie_uid(cookies: &HashMap<String, String>) -> String {
    let session = cookies
        .get("sessionid")
        .or_else(|| cookies.get("sessionid_ss"))
        .or_else(|| cookies.get("sid_tt"));
    if let Some(multi) = cookies.get("multi_sids") {
        let decoded = percent_decode_str(multi).decode_utf8_lossy().to_string();
        let entries: Vec<&str> = decoded
            .split('|')
            .filter(|entry| !entry.is_empty())
            .collect();
        if let Some(session) = session {
            for entry in &entries {
                if let Some((uid, sid)) = entry.split_once(':') {
                    if sid.trim() == session {
                        return uid.trim().to_string();
                    }
                }
            }
        }
        if let Some(first) = entries.first() {
            if let Some((uid, _)) = first.split_once(':') {
                return uid.trim().to_string();
            }
        }
    }
    cookies
        .get("uid_tt")
        .map(|value| percent_decode_str(value).decode_utf8_lossy().to_string())
        .unwrap_or_default()
}

fn derived_ids(uid: &str) -> (String, String) {
    let seed = Sha256::digest(format!("doubao-dev:{uid}").as_bytes());
    let web_id = format!(
        "76{}",
        seed.iter()
            .take(8)
            .map(|byte| (byte % 10).to_string())
            .collect::<String>()
    );
    let mut tea_uuid = seed
        .iter()
        .skip(8)
        .take(8)
        .map(|byte| (byte % 10).to_string())
        .collect::<String>();
    while tea_uuid.len() < 16 {
        tea_uuid.push('7');
    }
    (web_id, tea_uuid)
}

fn code_of(value: &Value) -> i64 {
    value
        .get("code")
        .map(|code| {
            code.as_i64()
                .or_else(|| code.as_str().and_then(|text| text.parse().ok()))
                .unwrap_or(-1)
        })
        .unwrap_or(-1)
}

fn message_of(value: &Value) -> String {
    value
        .get("msg")
        .or_else(|| value.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn read_db_bytes(path: &Path, profile: &str) -> Result<Vec<u8>, String> {
    if let Ok(bytes) = fs::read(path) {
        return Ok(bytes);
    }
    #[cfg(windows)]
    {
        hot_copy_cookie_db(profile)
    }
    #[cfg(not(windows))]
    {
        let _ = profile;
        Err("无法读取豆包 Cookie 数据库".into())
    }
}

#[cfg(windows)]
fn hot_copy_cookie_db(profile: &str) -> Result<Vec<u8>, String> {
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use windows_sys::Win32::Foundation::{
        CloseHandle, DuplicateHandle, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileType, GetFinalPathNameByHandleW, FILE_TYPE_DISK,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE,
    };

    let mut pids = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot != INVALID_HANDLE_VALUE {
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snapshot, &mut entry) != 0 {
                loop {
                    let name = String::from_utf16_lossy(&entry.szExeFile);
                    if name
                        .trim_end_matches('\0')
                        .eq_ignore_ascii_case("Doubao.exe")
                    {
                        pids.push(entry.th32ProcessID);
                    }
                    if Process32NextW(snapshot, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snapshot);
        }
    }
    if pids.is_empty() {
        return Err("豆包客户端未运行，且无法直接读取 Cookie 数据库".into());
    }

    let needle = format!("\\{}\\network\\cookies", profile.to_lowercase());
    let current = unsafe { GetCurrentProcess() };
    let mut last_error: Option<String> = None;
    for pid in pids {
        let process = unsafe { OpenProcess(PROCESS_DUP_HANDLE, 0, pid) };
        if process.is_null() {
            continue;
        }
        for raw in (4..0x8000).step_by(4) {
            let mut duplicate = std::ptr::null_mut();
            let ok = unsafe {
                DuplicateHandle(
                    process,
                    raw as *mut _,
                    current,
                    &mut duplicate,
                    0,
                    0,
                    2,
                )
            };
            if ok == 0 {
                continue;
            }
            let matched = unsafe {
                if GetFileType(duplicate) == FILE_TYPE_DISK {
                    let mut buffer = [0u16; 2048];
                    let length = GetFinalPathNameByHandleW(
                        duplicate,
                        buffer.as_mut_ptr(),
                        buffer.len() as u32,
                        0,
                    );
                    if length > 0 && length < buffer.len() as u32 {
                        // 精确匹配 Cookies 文件，避免命中 Cookies-wal / Cookies-journal。
                        String::from_utf16_lossy(&buffer[..length as usize])
                            .to_lowercase()
                            .ends_with(&needle)
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if !matched {
                unsafe {
                    CloseHandle(duplicate);
                }
                continue;
            }
            let mut file = unsafe { fs::File::from_raw_handle(duplicate as RawHandle) };
            let mut bytes = Vec::new();
            let result = (|| {
                file.seek(SeekFrom::Start(0))
                    .map_err(|error| error.to_string())?;
                file.read_to_end(&mut bytes)
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>(())
            })();
            drop(file);
            match result {
                Ok(()) => {
                    unsafe {
                        CloseHandle(process);
                    }
                    return Ok(bytes);
                }
                Err(error) => {
                    last_error = Some(format!("读取豆包 Cookie 数据库失败：{error}"));
                }
            }
        }
        unsafe {
            CloseHandle(process);
        }
    }
    Err(last_error.unwrap_or_else(|| "豆包正在运行，但未能读取 Cookie 数据库".into()))
}
