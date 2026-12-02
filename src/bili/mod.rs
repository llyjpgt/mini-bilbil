pub mod api;
pub mod models;
pub mod wbi;

use crate::config::SessionConfig;
use reqwest::header::{HeaderMap, HeaderValue, COOKIE, ORIGIN, REFERER, USER_AGENT};
use std::sync::Arc;
use tokio::sync::RwLock;
use wbi::WbiKeys;

pub const BILI_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub const BILI_REFERER: &str = "https://www.bilibili.com/";

#[derive(Clone)]
pub struct BiliClient {
    pub http: reqwest::Client,
    pub session: Arc<RwLock<SessionConfig>>,
    pub wbi: Arc<RwLock<Option<WbiKeys>>>,
}

impl BiliClient {
    pub fn new(session: SessionConfig) -> Self {
        let mut default_headers = HeaderMap::new();
        default_headers.insert(USER_AGENT, HeaderValue::from_static(BILI_UA));
        default_headers.insert(REFERER, HeaderValue::from_static(BILI_REFERER));
        default_headers.insert(ORIGIN, HeaderValue::from_static("https://www.bilibili.com"));

        let http = reqwest::Client::builder()
            .default_headers(default_headers)
            .gzip(true)
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .expect("failed to build reqwest client");

        Self {
            http,
            session: Arc::new(RwLock::new(session)),
            wbi: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn cookie_header(&self) -> String {
        self.session.read().await.cookie_header()
    }

    pub async fn csrf(&self) -> String {
        self.session.read().await.bili_jct.clone()
    }

    pub async fn get_json(&self, url: &str) -> Result<serde_json::Value, String> {
        self.get_json_with_referer(url, "https://www.bilibili.com/").await
    }

    pub async fn get_json_with_referer(
        &self,
        url: &str,
        referer: &str,
    ) -> Result<serde_json::Value, String> {
        let cookie = self.cookie_header().await;
        let mut req = self.http.get(url).header(REFERER, referer);
        if !cookie.is_empty() {
            req = req.header(COOKIE, cookie);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("网络请求失败: {e}"))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("读取响应失败: {e}"))?;
        if !status.is_success() {
            return Err(format!("HTTP {status}: {}", &text[..text.len().min(160)]));
        }
        serde_json::from_str(&text).map_err(|e| format!("解析 JSON 失败: {e}"))
    }

    pub async fn post_form(
        &self,
        url: &str,
        form: &[(&str, String)],
    ) -> Result<serde_json::Value, String> {
        let cookie = self.cookie_header().await;
        let mut req = self.http.post(url).form(form);
        if !cookie.is_empty() {
            req = req.header(COOKIE, cookie);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("网络请求失败: {e}"))?;
        let text = resp
            .text()
            .await
            .map_err(|e| format!("读取响应失败: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("解析 JSON 失败: {e}"))
    }

    pub async fn ensure_buvid(&self) {
        let need = {
            let s = self.session.read().await;
            s.buvid3.is_empty()
        };
        if !need {
            return;
        }
        if let Ok(val) = self
            .get_json("https://api.bilibili.com/x/frontend/finger/spi")
            .await
        {
            if let Some(data) = val.get("data") {
                let b3 = data
                    .get("b_3")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let b4 = data
                    .get("b_4")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !b3.is_empty() {
                    let mut s = self.session.write().await;
                    s.buvid3 = b3;
                    s.buvid4 = b4;
                    s.save();
                }
            }
        }
    }

    pub async fn ensure_wbi(&self) -> Result<WbiKeys, String> {
        {
            let guard = self.wbi.read().await;
            if let Some(keys) = guard.as_ref() {
                if !keys.is_stale() {
                    return Ok(keys.clone());
                }
            }
        }
        let val = self
            .get_json("https://api.bilibili.com/x/web-interface/nav")
            .await?;
        let wbi_img = val
            .pointer("/data/wbi_img")
            .ok_or_else(|| "无法获取 WBI 密钥".to_string())?;
        let img_url = wbi_img
            .get("img_url")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let sub_url = wbi_img
            .get("sub_url")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let keys = WbiKeys::from_urls(img_url, sub_url);
        *self.wbi.write().await = Some(keys.clone());
        Ok(keys)
    }

    pub async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("图片下载失败: {e}"))?;
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| format!("读取图片字节失败: {e}"))
    }
}
