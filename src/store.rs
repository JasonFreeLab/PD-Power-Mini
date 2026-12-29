//! 设置持久化：
//! - Windows：`%APPDATA%\pd-power-mini\settings.json`
//! - Linux/WSL：`$XDG_CONFIG_HOME/pd-power-mini/settings.json`，未设置时 `~/.config/...`

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const MAX_PTS_DEFAULT: usize = 4000;
pub const MAX_PTS_MIN: usize = 200;
pub const MAX_PTS_MAX: usize = 100_000;

pub fn clamp_max_pts(v: usize) -> usize {
    v.clamp(MAX_PTS_MIN, MAX_PTS_MAX)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub lang: String,
    pub theme: String,
    pub poll_ms: u32,
    pub info_ms: u32,
    pub slot_dyn: bool,
    pub port: String,
    /// 趋势缓冲区上限（0.31 起上游网页版可调，默认 4000）。
    pub max_pts: usize,
    /// 上次成功连接的设备型号，设备停在 bootloader 时用来预填手动机型。
    pub last_model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: "zh".to_string(),
            theme: "dark".to_string(),
            poll_ms: 200,
            info_ms: 0,
            slot_dyn: false,
            port: String::new(),
            max_pts: MAX_PTS_DEFAULT,
            last_model: String::new(),
        }
    }
}

fn path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var("APPDATA").ok().filter(|s| !s.is_empty())?;
    #[cfg(not(windows))]
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|h| format!("{h}/.config"))
        })?;
    Some(PathBuf::from(base).join("pd-power-mini").join("settings.json"))
}

pub fn load() -> Settings {
    let Some(p) = path() else {
        return Settings::default();
    };
    match std::fs::read_to_string(&p) {
        Ok(s) => {
            let mut st: Settings = serde_json::from_str(&s).unwrap_or_default();
            st.max_pts = clamp_max_pts(st.max_pts);
            st
        }
        Err(_) => Settings::default(),
    }
}

pub fn save(s: &Settings) {
    let Some(p) = path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(p, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_include_buffer_cap_and_last_model() {
        let s = Settings::default();
        assert_eq!(s.max_pts, 4000);
        assert_eq!(s.last_model, "");
    }

    #[test]
    fn legacy_settings_json_gets_new_defaults() {
        let legacy = r#"{"lang":"en","theme":"light","poll_ms":200,"info_ms":0,"slot_dyn":false,"port":""}"#;
        let s: Settings = serde_json::from_str(legacy).expect("legacy json");
        assert_eq!(s.max_pts, 4000);
        assert_eq!(s.last_model, "");
    }

    #[test]
    fn max_pts_is_clamped_to_supported_range() {
        assert_eq!(clamp_max_pts(0), 200);
        assert_eq!(clamp_max_pts(199), 200);
        assert_eq!(clamp_max_pts(200), 200);
        assert_eq!(clamp_max_pts(100000), 100000);
        assert_eq!(clamp_max_pts(100001), 100000);
    }
}
