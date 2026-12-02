#![allow(dead_code)]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserInfo {
    pub mid: u64,
    pub uname: String,
    pub face: String,
    pub vip_status: u32,
}

#[derive(Debug, Clone)]
pub struct QrCodeInfo {
    pub url: String,
    pub qrcode_key: String,
}

#[derive(Debug, Clone)]
pub enum QrPollStatus {
    WaitingScan,
    ScannedWaitingConfirm,
    Expired,
    Confirmed {
        sessdata: String,
        bili_jct: String,
        dede_user_id: String,
        dede_user_id_ck_md5: String,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct VideoItem {
    pub bvid: String,
    pub aid: u64,
    pub cid: u64,
    pub title: String,
    pub author: String,
    pub author_mid: u64,
    pub cover: String,
    pub duration_secs: u64,
    pub play_count: u64,
    pub part_title: Option<String>,
}

impl VideoItem {
    pub fn thumb_url(&self) -> String {
        normalize_cover_url(&self.cover, 320, 200)
    }

    pub fn display_title(&self) -> String {
        if let Some(p) = &self.part_title {
            if !p.is_empty() && p != &self.title {
                return format!("{} - {}", self.title, p);
            }
        }
        self.title.clone()
    }
}

#[derive(Debug, Clone)]
pub struct PageItem {
    pub cid: u64,
    pub page: u32,
    pub part: String,
    pub duration: u64,
}

#[derive(Debug, Clone)]
pub struct VideoDetail {
    pub bvid: String,
    pub aid: u64,
    pub title: String,
    pub author: String,
    pub author_mid: u64,
    pub cover: String,
    pub desc: String,
    pub duration: u64,
    pub pages: Vec<PageItem>,
    pub season_episodes: Vec<VideoItem>,
    pub season_title: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AuthorProfile {
    pub mid: u64,
    pub name: String,
    pub face: String,
    pub sign: String,
    pub fans: u64,
    pub archive_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorSort {
    Pubdate,
    Click,
}

#[derive(Debug, Clone)]
pub struct AuthorSpacePage {
    pub profile: Option<AuthorProfile>,
    pub videos: Vec<VideoItem>,
    pub total_count: u64,
    pub page: u32,
    pub has_more: bool,
}

#[derive(Debug, Clone)]
pub struct StreamUrls {
    pub audio_url: String,
    pub audio_backup: Option<String>,
    pub audio_bitrate_kbps: u64,
    pub video_url: Option<String>,
    pub video_backup: Option<String>,
    pub video_desc: String,
}

#[derive(Debug, Clone)]
pub struct FavFolder {
    pub id: u64,
    pub title: String,
    pub media_count: u64,
}

#[derive(Debug, Clone)]
pub struct CommentItem {
    pub rpid: u64,
    pub uname: String,
    pub message: String,
    pub like_count: u64,
    pub ctime: u64,
    pub reply_count: u64,
    pub sub_replies: Vec<CommentItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentSort {
    Hot,
    Latest,
}

pub fn normalize_cover_url(raw: &str, w: u32, h: u32) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let url = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if raw.starts_with("http://") {
        raw.replacen("http://", "https://", 1)
    } else {
        raw.to_string()
    };
    if url.contains('@') {
        url
    } else {
        format!("{url}@{w}w_{h}h_1c.jpg")
    }
}

pub fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

pub fn format_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn parse_duration_str(s: &str) -> u64 {
    let parts: Vec<u64> = s
        .split(':')
        .filter_map(|p| p.trim().parse::<u64>().ok())
        .collect();
    match parts.as_slice() {
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        [s] => *s,
        _ => 0,
    }
}
