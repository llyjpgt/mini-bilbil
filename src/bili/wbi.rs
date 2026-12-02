use md5::{Digest, Md5};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

const MIXIN_KEY_ENC_TAB: [usize; 64] = [
    46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35, 27, 43, 5, 49, 33, 9, 42, 19, 29,
    28, 14, 39, 12, 38, 41, 13, 37, 48, 7, 16, 24, 55, 40, 61, 26, 17, 0, 1, 60, 51, 30, 4, 22, 25,
    54, 21, 56, 59, 6, 63, 57, 62, 11, 36, 20, 34, 44, 52,
];

#[derive(Debug, Clone)]
pub struct WbiKeys {
    pub mixin_key: String,
    pub fetched_at: u64,
}

impl WbiKeys {
    pub fn from_urls(img_url: &str, sub_url: &str) -> Self {
        let img_key = extract_key(img_url);
        let sub_key = extract_key(sub_url);
        let raw = format!("{img_key}{sub_key}");
        let raw_bytes = raw.as_bytes();
        let mut mixin = String::with_capacity(32);
        for &idx in MIXIN_KEY_ENC_TAB.iter().take(32) {
            if let Some(&b) = raw_bytes.get(idx) {
                mixin.push(b as char);
            }
        }
        Self {
            mixin_key: mixin,
            fetched_at: unix_secs(),
        }
    }

    pub fn is_stale(&self) -> bool {
        unix_secs().saturating_sub(self.fetched_at) > 3600
    }

    pub fn sign(&self, params: &[(&str, String)]) -> String {
        let mut sorted = BTreeMap::new();
        for (k, v) in params {
            let cleaned: String = v
                .chars()
                .filter(|c| !matches!(c, '!' | '\'' | '(' | ')' | '*'))
                .collect();
            sorted.insert((*k).to_string(), cleaned);
        }
        let wts = unix_secs().to_string();
        sorted.insert("wts".to_string(), wts);

        let query = sorted
            .iter()
            .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
            .collect::<Vec<_>>()
            .join("&");

        let mut hasher = Md5::new();
        hasher.update(query.as_bytes());
        hasher.update(self.mixin_key.as_bytes());
        let digest = hasher.finalize();
        let w_rid = format!("{:x}", digest);

        format!("{query}&w_rid={w_rid}")
    }
}

fn extract_key(url: &str) -> &str {
    let fname = url.rsplit('/').next().unwrap_or("");
    fname.split('.').next().unwrap_or("")
}

pub fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
