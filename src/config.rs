use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePref {
    #[default]
    Auto = 0,
    Light = 1,
    Dark = 2,
}

impl ThemePref {
    pub fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Light,
            2 => Self::Dark,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GlassTier {
    Clear = 0,
    #[default]
    Regular = 1,
    Tinted = 2,
}

impl GlassTier {
    pub fn index(self) -> usize {
        match self {
            Self::Clear => 0,
            Self::Regular => 1,
            Self::Tinted => 2,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Clear,
            2 => Self::Tinted,
            _ => Self::Regular,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionConfig {
    pub sessdata: String,
    pub bili_jct: String,
    pub dede_user_id: String,
    pub dede_user_id_ck_md5: String,
    pub buvid3: String,
    pub buvid4: String,
    pub volume: f64,
    pub default_fav_folder_id: Option<u64>,
    #[serde(default)]
    pub theme_pref: ThemePref,
    #[serde(default)]
    pub glass_tier: GlassTier,
}

impl SessionConfig {
    pub fn cookie_header(&self) -> String {
        let mut parts = Vec::new();
        if !self.buvid3.is_empty() {
            parts.push(format!("buvid3={}", self.buvid3));
        }
        if !self.buvid4.is_empty() {
            parts.push(format!("buvid4={}", self.buvid4));
        }
        if !self.sessdata.is_empty() {
            parts.push(format!("SESSDATA={}", self.sessdata));
        }
        if !self.bili_jct.is_empty() {
            parts.push(format!("bili_jct={}", self.bili_jct));
        }
        if !self.dede_user_id.is_empty() {
            parts.push(format!("DedeUserID={}", self.dede_user_id));
        }
        if !self.dede_user_id_ck_md5.is_empty() {
            parts.push(format!("DedeUserID__ckMd5={}", self.dede_user_id_ck_md5));
        }
        parts.join("; ")
    }

    pub fn config_path() -> PathBuf {
        if let Some(dirs) = ProjectDirs::from("com", "bililite", "bili-lite") {
            let dir = dirs.config_dir();
            let _ = fs::create_dir_all(dir);
            return dir.join("session.json");
        }
        PathBuf::from("session.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(data) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<SessionConfig>(&data) {
                if cfg.volume <= 0.0 || cfg.volume > 100.0 {
                    cfg.volume = 80.0;
                }
                return cfg;
            }
        }
        Self {
            volume: 80.0,
            ..Default::default()
        }
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}
