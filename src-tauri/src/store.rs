use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine;
use serde_json::Value;

use crate::models::{
    app_meta, checkin_date_key, local_date_key, now_iso, AppConfig, AppId, AppRuntime,
    BootstrapState, ConfigFile, GlobalSettings, NetworkStatus, RunStatus, APP_ORDER,
};

pub struct Store {
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
    config_path: PathBuf,
    secrets_path: PathBuf,
    pub config: ConfigFile,
    revision: u64,
    pub first_run: bool,
    secrets: HashMap<AppId, String>,
    secrets_ready: bool,
}

impl Store {
    pub fn load() -> Self {
        Self::load_from(data_dir())
    }

    fn load_from(data_dir: PathBuf) -> Self {
        let logs_dir = data_dir.join("logs");
        let _ = fs::create_dir_all(&logs_dir);

        let config_path = data_dir.join("config.json");
        let secrets_path = data_dir.join("secrets.bin");
        let first_run = !config_path.exists();

        let config = load_config(&config_path);
        let (secrets, secrets_ready) = load_secrets(&secrets_path, &data_dir);

        let mut store = Self {
            data_dir,
            logs_dir,
            config_path,
            secrets_path,
            config,
            revision: 0,
            first_run,
            secrets,
            secrets_ready,
        };
        store.normalize_today();
        store
    }

    pub fn settings(&self) -> &GlobalSettings {
        &self.config.settings
    }

    pub fn app(&self, id: AppId) -> &AppConfig {
        self.config.apps.get(&id).expect("app config")
    }

    pub fn runtime(&self, id: AppId) -> &AppRuntime {
        self.config.runtime.get(&id).expect("app runtime")
    }

    pub fn update_settings(&mut self, patch: Value) -> Result<(), String> {
        let patch = serde_json::from_value::<GlobalSettingsPatch>(patch)
            .map_err(|_| "设置格式无效")?;
        let mut next = self.config.clone();
        patch.apply(&mut next.settings);
        if !next.settings.developer_mode {
            next.settings.doubao_silent = false;
            if next.apps.get(&AppId::Doubao).is_some_and(|app| app.enabled) {
                AppConfigPatch {
                    enabled: Some(false),
                    ..Default::default()
                }
                .apply_to(&mut next, AppId::Doubao)?;
            }
        }
        self.commit(next)
    }

    pub fn update_app(&mut self, id: AppId, patch: Value) -> Result<(), String> {
        let patch = serde_json::from_value::<AppConfigPatch>(patch)
            .map_err(|_| "程序设置格式无效")?;
        let mut next = self.config.clone();
        patch.apply_to(&mut next, id)?;
        self.commit(next)
    }

    // 配置与关闭时的状态基线一起落盘，失败时继续使用原来的内存状态。
    fn commit(&mut self, next: ConfigFile) -> Result<(), String> {
        self.write_config(&next)
            .map_err(|_| "无法保存设置，请检查数据目录是否可写")?;
        self.config = next;
        Ok(())
    }

    pub fn update_runtime(&mut self, id: AppId, patch: AppRuntimePatch) {
        let enabled = self
            .config
            .apps
            .get(&id)
            .map(|app| app.enabled)
            .unwrap_or(false);
        if let Some(runtime) = self.config.runtime.get_mut(&id) {
            patch.apply(runtime);
            runtime.updated_at = Some(now_iso());
            if !enabled && runtime.status != RunStatus::Running {
                if runtime.disabled_baseline_status.is_none() {
                    // 旧配置或默认关闭的程序：第一次探测只建立基线，不算变化。
                    runtime.disabled_baseline_status = Some(runtime.status);
                    runtime.disabled_baseline_message = Some(runtime.message.clone());
                    runtime.disabled_change_status = None;
                    runtime.disabled_change_message = None;
                    runtime.disabled_change_at = None;
                } else if runtime.disabled_baseline_status != Some(runtime.status) {
                    if runtime.disabled_change_status != Some(runtime.status) {
                        runtime.disabled_change_at = Some(now_iso());
                    }
                    runtime.disabled_change_status = Some(runtime.status);
                    runtime.disabled_change_message = Some(runtime.message.clone());
                } else {
                    runtime.disabled_change_status = None;
                    runtime.disabled_change_message = None;
                    runtime.disabled_change_at = None;
                }
            }
            self.save();
        }
    }

    pub fn secrets_state(&self) -> HashMap<AppId, bool> {
        APP_ORDER
            .iter()
            .map(|id| (*id, self.has_pat(*id)))
            .collect()
    }

    pub fn get_pat(&self, id: AppId) -> String {
        self.secrets.get(&id).cloned().unwrap_or_default()
    }

    pub fn has_pat(&self, id: AppId) -> bool {
        self.secrets.get(&id).map(|v| !v.is_empty()).unwrap_or(false)
    }

    pub fn set_pat(&mut self, id: AppId, value: String) -> Result<(), String> {
        if id != AppId::Qoder && id != AppId::QoderCn {
            return Err("该程序不需要手动令牌".into());
        }
        self.secrets.insert(id, value.trim().to_string());
        self.save_secrets()
    }

    pub fn clear_pat(&mut self, id: AppId) -> Result<(), String> {
        self.secrets.remove(&id);
        self.save_secrets()
    }

    pub fn normalize_today(&mut self) {
        let today = local_date_key();
        for id in APP_ORDER {
            let reset_hour = if id == AppId::Qoder || id == AppId::QoderCn {
                10
            } else {
                0
            };
            let checkin_day = checkin_date_key(reset_hour);
            let runtime = self.config.runtime.entry(id).or_default();
            runtime.boot_pending = false;
            let stale_probe = runtime.probe_date.as_deref() != Some(today.as_str());
            if stale_probe && runtime.today_checked_in == Some(true) {
                runtime.today_checked_in = Some(false);
            }
            if runtime.last_attempt_date.as_deref() != Some(checkin_day.as_str()) {
                runtime.attempts = 0;
                if runtime.status == RunStatus::Failed || runtime.status == RunStatus::Cancelled {
                    runtime.status = RunStatus::Idle;
                    runtime.message = "等待签到".into();
                }
            }
            let keep_success = runtime.last_success_date.as_deref() == Some(checkin_day.as_str())
                || (runtime.probe_date.as_deref() == Some(today.as_str())
                    && runtime.today_checked_in == Some(true));
            if !keep_success && (runtime.status == RunStatus::Success || runtime.status == RunStatus::Already)
            {
                runtime.status = RunStatus::Idle;
                runtime.message = "等待签到".into();
            }
            if runtime.status == RunStatus::Running {
                runtime.status = RunStatus::Idle;
                runtime.message = "等待签到".into();
            }
        }
        self.save();
    }

    pub fn bootstrap(&mut self, version: String, is_packaged: bool) -> BootstrapState {
        // 在同一把配置锁内编号，避免较早的广播覆盖新保存的快照。
        self.revision += 1;
        BootstrapState {
            revision: self.revision,
            settings: self.config.settings.clone(),
            apps: self.config.apps.clone(),
            runtime: self.config.runtime.clone(),
            metas: APP_ORDER.iter().map(|id| app_meta(*id)).collect(),
            secrets: self.secrets_state(),
            version,
            data_dir: self.data_dir.to_string_lossy().to_string(),
            logs_dir: self.logs_dir.to_string_lossy().to_string(),
            is_packaged,
            network: NetworkStatus {
                online: true,
                checked_at: None,
            },
        }
    }

    fn save(&mut self) {
        self.config.version = 1;
        let _ = self.write_config(&self.config);
    }

    fn write_config(&self, config: &ConfigFile) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(config)?;
        let temp = self.config_path.with_extension("json.tmp");
        fs::write(&temp, text)?;
        fs::rename(&temp, &self.config_path)
    }

    fn save_secrets(&mut self) -> Result<(), String> {
        if !self.secrets_ready {
            return Err("系统安全存储不可用，无法保存访问令牌".into());
        }
        let payload = serde_json::to_vec(&self.secrets).map_err(|e| e.to_string())?;
        // 优先使用 Electron（Chromium v10）格式，保证两代实现可互相读取。
        let encrypted = match electron_key(&self.data_dir).and_then(|key| v10::encrypt(&payload, &key))
        {
            Some(blob) => blob,
            None => dpapi::protect(&payload)?,
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(encrypted);
        fs::write(&self.secrets_path, encoded).map_err(|e| e.to_string())
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct GlobalSettingsPatch {
    master_enabled: Option<bool>,
    default_time: Option<String>,
    auto_launch: Option<bool>,
    start_minimized: Option<bool>,
    close_to_tray: Option<bool>,
    show_checkin_popup: Option<bool>,
    boot_checkin: Option<bool>,
    boot_immediate: Option<bool>,
    theme: Option<crate::models::ThemeMode>,
    log_retention_days: Option<u32>,
    developer_mode: Option<bool>,
    allow_prerelease: Option<bool>,
    doubao_silent: Option<bool>,
}

impl GlobalSettingsPatch {
    fn apply(self, settings: &mut GlobalSettings) {
        if let Some(v) = self.master_enabled {
            settings.master_enabled = v;
        }
        if let Some(v) = self.default_time {
            if is_valid_time(&v) {
                settings.default_time = v;
            }
        }
        if let Some(v) = self.auto_launch {
            settings.auto_launch = v;
        }
        if let Some(v) = self.start_minimized {
            settings.start_minimized = v;
        }
        if let Some(v) = self.close_to_tray {
            settings.close_to_tray = v;
        }
        if let Some(v) = self.show_checkin_popup {
            settings.show_checkin_popup = v;
        }
        if let Some(v) = self.boot_checkin {
            settings.boot_checkin = v;
        }
        if let Some(v) = self.boot_immediate {
            settings.boot_immediate = v;
        }
        if let Some(v) = self.theme {
            settings.theme = v;
        }
        if let Some(v) = self.log_retention_days {
            settings.log_retention_days = v.clamp(1, 90);
        }
        if let Some(v) = self.developer_mode {
            settings.developer_mode = v;
        }
        if let Some(v) = self.allow_prerelease {
            settings.allow_prerelease = v;
        }
        if let Some(v) = self.doubao_silent {
            settings.doubao_silent = v;
        }
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct AppConfigPatch {
    enabled: Option<bool>,
    use_custom_time: Option<bool>,
    time: Option<String>,
    boot_checkin: Option<bool>,
    custom_path: Option<String>,
    custom_exe_path: Option<String>,
}

impl AppConfigPatch {
    fn apply_to(self, config: &mut ConfigFile, id: AppId) -> Result<(), String> {
        if id == AppId::Doubao && self.enabled == Some(true) && !config.settings.developer_mode {
            return Err("豆包签到属于实验功能，请先在设置中开启开发者模式".into());
        }
        let app = config.apps.get_mut(&id).ok_or("未知程序")?;
        let was_enabled = app.enabled;
        self.apply(app);
        if was_enabled != app.enabled {
            let runtime = config.runtime.entry(id).or_default();
            // 正在签到是临时状态，等在途请求返回后再建立关闭基线。
            let baseline = !app.enabled && runtime.status != RunStatus::Running;
            runtime.disabled_baseline_status = baseline.then_some(runtime.status);
            runtime.disabled_baseline_message = baseline.then(|| runtime.message.clone());
            runtime.disabled_change_status = None;
            runtime.disabled_change_message = None;
            runtime.disabled_change_at = None;
            runtime.boot_pending = false;
        }
        Ok(())
    }

    fn apply(self, app: &mut AppConfig) {
        if let Some(v) = self.enabled {
            app.enabled = v;
        }
        if let Some(v) = self.use_custom_time {
            app.use_custom_time = v;
        }
        if let Some(v) = self.time {
            if is_valid_time(&v) {
                app.time = v;
            }
        }
        if let Some(v) = self.boot_checkin {
            app.boot_checkin = v;
        }
        // 立即签到只在独立签到时间下生效，关闭独立时间时一并关闭。
        if !app.use_custom_time {
            app.boot_checkin = false;
        }
        if let Some(v) = self.custom_path {
            app.custom_path = Some(v.trim().to_string()).filter(|s| !s.is_empty());
        }
        if let Some(v) = self.custom_exe_path {
            app.custom_exe_path = Some(v.trim().to_string()).filter(|s| !s.is_empty());
        }
    }
}

#[derive(Default)]
pub struct AppRuntimePatch {
    pub status: Option<RunStatus>,
    pub message: Option<String>,
    pub credits: Option<Option<i64>>,
    pub last_success_date: Option<Option<String>>,
    pub last_success_at: Option<Option<String>>,
    pub last_attempt_at: Option<Option<String>>,
    pub last_attempt_date: Option<Option<String>>,
    pub attempts: Option<u32>,
    pub today_checked_in: Option<Option<bool>>,
    pub probe_date: Option<Option<String>>,
    pub user_label: Option<Option<String>>,
    pub boot_pending: Option<bool>,
}

impl AppRuntimePatch {
    fn apply(self, runtime: &mut AppRuntime) {
        if let Some(v) = self.status {
            runtime.status = v;
        }
        if let Some(v) = self.message {
            runtime.message = v;
        }
        if let Some(v) = self.credits {
            runtime.credits = v;
        }
        if let Some(v) = self.last_success_date {
            runtime.last_success_date = v;
        }
        if let Some(v) = self.last_success_at {
            runtime.last_success_at = v;
        }
        if let Some(v) = self.last_attempt_at {
            runtime.last_attempt_at = v;
        }
        if let Some(v) = self.last_attempt_date {
            runtime.last_attempt_date = v;
        }
        if let Some(v) = self.attempts {
            runtime.attempts = v;
        }
        if let Some(v) = self.today_checked_in {
            runtime.today_checked_in = v;
        }
        if let Some(v) = self.probe_date {
            runtime.probe_date = v;
        }
        if let Some(v) = self.user_label {
            runtime.user_label = v;
        }
        if let Some(v) = self.boot_pending {
            runtime.boot_pending = v;
        }
    }
}

pub fn is_valid_time(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    let hour: u32 = value[..2].parse().unwrap_or(99);
    let minute: u32 = value[3..].parse().unwrap_or(99);
    hour < 24 && minute < 60
}

#[cfg(test)]
mod toggle_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn disable_round_trip_and_failed_save_keep_consistent_state() {
        let dir = std::env::temp_dir().join(format!("autocredit-test-{}", uuid::Uuid::new_v4()));
        let mut store = Store::load_from(dir.clone());
        let id = AppId::QoderCn;
        let original = store.bootstrap(String::new(), false);
        store.update_app(id, json!({"enabled": false})).unwrap();
        let saved = store.bootstrap(String::new(), false);
        assert!(saved.revision > original.revision);
        assert!(!saved.apps[&id].enabled);
        let mut store = Store::load_from(dir.clone());
        assert!(!store.app(id).enabled);
        let baseline = store.runtime(id).disabled_baseline_status;
        assert_eq!(baseline, Some(RunStatus::Idle));

        // 模拟配置临时文件不可写；失败的启用操作不能清掉关闭时的状态基线。
        let tmp = dir.join("config.json.tmp");
        fs::create_dir(&tmp).unwrap();
        assert!(store.update_app(id, json!({"enabled": true})).is_err());
        assert!(!store.app(id).enabled);
        assert_eq!(store.runtime(id).disabled_baseline_status, baseline);
        assert!(!load_config(&store.config_path).apps[&id].enabled);
        fs::remove_dir(tmp).unwrap();
        store.update_app(id, json!({"enabled": true})).unwrap();
        assert!(store.app(id).enabled);
        assert!(store.runtime(id).disabled_baseline_status.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn closing_during_checkin_uses_the_final_result_as_baseline() {
        let dir = std::env::temp_dir().join(format!("autocredit-test-{}", uuid::Uuid::new_v4()));
        let mut store = Store::load_from(dir.clone());
        let id = AppId::Qoder;
        store.update_runtime(id, AppRuntimePatch {
            status: Some(RunStatus::Running),
            ..Default::default()
        });
        store.update_app(id, json!({"enabled": false})).unwrap();
        assert!(store.runtime(id).disabled_baseline_status.is_none());
        store.update_runtime(id, AppRuntimePatch {
            status: Some(RunStatus::Success),
            ..Default::default()
        });
        assert_eq!(store.runtime(id).disabled_baseline_status, Some(RunStatus::Success));
        assert!(store.runtime(id).disabled_change_status.is_none());
        assert!(!store.app(id).enabled);
        fs::remove_dir_all(dir).unwrap();
    }
}

pub(crate) fn data_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("AUTOCREDIT_DATA_DIR") {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("AutoCredit")
}

fn load_config(path: &Path) -> ConfigFile {
    let mut config = fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<ConfigFile>(&text).ok())
        .unwrap_or_default();

    for id in APP_ORDER {
        let app = config.apps.entry(id).or_insert_with(|| AppConfig {
            enabled: !matches!(id, AppId::Doubao | AppId::Minimax),
            ..Default::default()
        });
        // 立即签到依赖独立签到时间，旧配置里的残留状态需要清理。
        if !app.use_custom_time {
            app.boot_checkin = false;
        }
        config
            .runtime
            .entry(id)
            .or_insert_with(RunStatus::default_runtime);
    }
    config
}

fn load_secrets(path: &Path, data_dir: &Path) -> (HashMap<AppId, String>, bool) {
    let available = dpapi::available();
    let Some(text) = fs::read_to_string(path).ok() else {
        return (HashMap::new(), available);
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return (HashMap::new(), available);
    }

    let decoded = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .unwrap_or_default();
    let payload = if decoded.starts_with(b"v10") {
        // Electron safeStorage（Chromium v10，AES-256-GCM）
        electron_key(data_dir).and_then(|key| v10::decrypt(&decoded, &key))
    } else {
        dpapi::unprotect(&decoded)
    }
    .or_else(|| {
        // 兼容早期直接写入明文 JSON 的情况
        serde_json::from_slice::<HashMap<AppId, String>>(&decoded)
            .ok()
            .and_then(|v| serde_json::to_vec(&v).ok())
    });
    let secrets = payload
        .and_then(|bytes| serde_json::from_slice::<HashMap<AppId, String>>(&bytes).ok())
        .unwrap_or_default();
    (secrets, available)
}

/// 读取 Electron `Local State` 中的 `os_crypt.encrypted_key`（DPAPI 保护）。
fn electron_key(data_dir: &Path) -> Option<Vec<u8>> {
    let text = fs::read_to_string(data_dir.join("Local State")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let encoded = value.get("os_crypt")?.get("encrypted_key")?.as_str()?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let payload = raw.strip_prefix(b"DPAPI").unwrap_or(&raw);
    let key = dpapi::unprotect(payload)?;
    (key.len() == 32).then_some(key)
}

mod v10 {
    use aes_gcm::aead::{Aead, KeyInit};
    use aes_gcm::{Aes256Gcm, Key, Nonce};

    const PREFIX: &[u8] = b"v10";
    const NONCE: usize = 12;
    const TAG: usize = 16;

    pub fn decrypt(blob: &[u8], key: &[u8]) -> Option<Vec<u8>> {
        if key.len() != 32 || blob.len() < PREFIX.len() + NONCE + TAG {
            return None;
        }
        if !blob.starts_with(PREFIX) {
            return None;
        }
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
        let nonce = Nonce::from_slice(&blob[PREFIX.len()..PREFIX.len() + NONCE]);
        cipher.decrypt(nonce, &blob[PREFIX.len() + NONCE..]).ok()
    }

    pub fn encrypt(plain: &[u8], key: &[u8]) -> Option<Vec<u8>> {
        if key.len() != 32 {
            return None;
        }
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
        let nonce_bytes: [u8; NONCE] = rand::random();
        let nonce = Nonce::from_slice(&nonce_bytes);
        let mut out = PREFIX.to_vec();
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&cipher.encrypt(nonce, plain).ok()?);
        Some(out)
    }
}

#[cfg(windows)]
pub(crate) mod dpapi {
    use std::ptr;
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };

    const UI_FORBIDDEN: u32 = 0x1;

    pub fn available() -> bool {
        true
    }

    pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err("系统加密失败".into());
        }
        let result = unsafe {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        unsafe {
            LocalFree(output.pbData as HLOCAL);
        }
        Ok(result)
    }

    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return None;
        }
        let result = unsafe {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        unsafe {
            LocalFree(output.pbData as HLOCAL);
        }
        Some(result)
    }
}

#[cfg(not(windows))]
pub(crate) mod dpapi {
    pub fn available() -> bool {
        false
    }

    pub fn protect(_data: &[u8]) -> Result<Vec<u8>, String> {
        Err("当前平台不支持系统安全存储".into())
    }

    pub fn unprotect(_data: &[u8]) -> Option<Vec<u8>> {
        None
    }
}
