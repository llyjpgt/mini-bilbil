use crate::bili::models::*;
use crate::bili::BiliClient;
use reqwest::header::SET_COOKIE;
use serde_json::Value;
use std::collections::HashMap;

impl BiliClient {
    /// Generate Bilibili Web QR code for mobile app scan login.
    pub async fn generate_qr(&self) -> Result<QrCodeInfo, String> {
        self.ensure_buvid().await;
        let val = self
            .get_json("https://passport.bilibili.com/x/passport-login/web/qrcode/generate")
            .await?;
        let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        if code != 0 {
            return Err(format!(
                "获取二维码失败: {}",
                val.get("message").and_then(|v| v.as_str()).unwrap_or("")
            ));
        }
        let url = val
            .pointer("/data/url")
            .and_then(|v| v.as_str())
            .ok_or("二维码响应缺少 url")?
            .to_string();
        let qrcode_key = val
            .pointer("/data/qrcode_key")
            .and_then(|v| v.as_str())
            .ok_or("二维码响应缺少 qrcode_key")?
            .to_string();
        Ok(QrCodeInfo { url, qrcode_key })
    }

    /// Poll QR code login status and extract session cookies on success.
    pub async fn poll_qr(&self, qrcode_key: &str) -> QrPollStatus {
        let url = format!(
            "https://passport.bilibili.com/x/passport-login/web/qrcode/poll?qrcode_key={}",
            urlencoding::encode(qrcode_key)
        );
        let resp = match self.http.get(&url).send().await {
            Ok(r) => r,
            Err(e) => return QrPollStatus::Error(format!("轮询失败: {e}")),
        };

        let mut cookies = HashMap::<String, String>::new();
        for hv in resp.headers().get_all(SET_COOKIE) {
            if let Ok(s) = hv.to_str() {
                if let Some(first) = s.split(';').next() {
                    if let Some((k, v)) = first.split_once('=') {
                        cookies.insert(k.trim().to_string(), v.trim().to_string());
                    }
                }
            }
        }

        let val: Value = match resp.json().await {
            Ok(v) => v,
            Err(e) => return QrPollStatus::Error(format!("解析轮询响应失败: {e}")),
        };

        let status_code = val.pointer("/data/code").and_then(|v| v.as_i64()).unwrap_or(-1);
        match status_code {
            86101 => QrPollStatus::WaitingScan,
            86090 => QrPollStatus::ScannedWaitingConfirm,
            86038 => QrPollStatus::Expired,
            0 => {
                // Also extract from redirect url query parameters as backup
                if let Some(redir) = val.pointer("/data/url").and_then(|v| v.as_str()) {
                    if let Some((_, q)) = redir.split_once('?') {
                        for pair in q.split('&') {
                            if let Some((k, v)) = pair.split_once('=') {
                                let decoded = urlencoding::decode(v)
                                    .map(|c| c.into_owned())
                                    .unwrap_or_else(|_| v.to_string());
                                cookies.entry(k.to_string()).or_insert(decoded);
                            }
                        }
                    }
                }
                let sessdata = cookies.get("SESSDATA").cloned().unwrap_or_default();
                let bili_jct = cookies.get("bili_jct").cloned().unwrap_or_default();
                let dede_user_id = cookies.get("DedeUserID").cloned().unwrap_or_default();
                let dede_user_id_ck_md5 =
                    cookies.get("DedeUserID__ckMd5").cloned().unwrap_or_default();
                if sessdata.is_empty() {
                    return QrPollStatus::Error("登录成功但未获取到 SESSDATA".to_string());
                }
                {
                    let mut s = self.session.write().await;
                    s.sessdata = sessdata.clone();
                    s.bili_jct = bili_jct.clone();
                    s.dede_user_id = dede_user_id.clone();
                    s.dede_user_id_ck_md5 = dede_user_id_ck_md5.clone();
                    s.save();
                }
                *self.wbi.write().await = None;
                QrPollStatus::Confirmed {
                    sessdata,
                    bili_jct,
                    dede_user_id,
                    dede_user_id_ck_md5,
                }
            }
            other => {
                let msg = val
                    .pointer("/data/message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("未知状态");
                QrPollStatus::Error(format!("扫码状态 {other}: {msg}"))
            }
        }
    }

    /// Fetch logged-in user profile and refresh WBI keys.
    pub async fn fetch_nav_user(&self) -> Result<Option<UserInfo>, String> {
        self.ensure_buvid().await;
        let val = self
            .get_json("https://api.bilibili.com/x/web-interface/nav")
            .await?;
        if let Some(wbi_img) = val.pointer("/data/wbi_img") {
            let img = wbi_img.get("img_url").and_then(|v| v.as_str()).unwrap_or("");
            let sub = wbi_img.get("sub_url").and_then(|v| v.as_str()).unwrap_or("");
            if !img.is_empty() && !sub.is_empty() {
                *self.wbi.write().await = Some(crate::bili::wbi::WbiKeys::from_urls(img, sub));
            }
        }
        let is_login = val
            .pointer("/data/isLogin")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !is_login {
            return Ok(None);
        }
        let data = val.get("data").ok_or("缺少用户数据")?;
        let mid = data.get("mid").and_then(|v| v.as_u64()).unwrap_or(0);
        let uname = data
            .get("uname")
            .and_then(|v| v.as_str())
            .unwrap_or("B站用户")
            .to_string();
        let face = data
            .get("face")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let vip_status = data
            .get("vipStatus")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        Ok(Some(UserInfo {
            mid,
            uname,
            face,
            vip_status,
        }))
    }

    pub async fn logout(&self) {
        let mut s = self.session.write().await;
        s.sessdata.clear();
        s.bili_jct.clear();
        s.dede_user_id.clear();
        s.dede_user_id_ck_md5.clear();
        s.save();
        *self.wbi.write().await = None;
    }

    /// Personalized homepage recommendations.
    pub async fn fetch_recommend(&self, fresh_idx: u32) -> Result<Vec<VideoItem>, String> {
        self.ensure_buvid().await;
        let wbi = self.ensure_wbi().await?;
        let qs = wbi.sign(&[
            ("fresh_type", "3".to_string()),
            ("version", "1".to_string()),
            ("ps", "16".to_string()),
            ("fresh_idx", fresh_idx.to_string()),
            ("fresh_idx_1h", fresh_idx.to_string()),
        ]);
        let url = format!("https://api.bilibili.com/x/web-interface/wbi/index/top/feed/rcmd?{qs}");
        let val = self.get_json(&url).await?;
        let items = val
            .pointer("/data/item")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut list = Vec::new();
        for item in items {
            let bvid = item
                .get("bvid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if bvid.is_empty() {
                continue;
            }
            list.push(VideoItem {
                bvid,
                aid: item.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
                cid: item.get("cid").and_then(|v| v.as_u64()).unwrap_or(0),
                title: item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author: item
                    .pointer("/owner/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author_mid: item
                    .pointer("/owner/mid")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                cover: item
                    .get("pic")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                duration_secs: item.get("duration").and_then(|v| v.as_u64()).unwrap_or(0),
                play_count: item
                    .pointer("/stat/view")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                part_title: None,
            });
        }
        Ok(list)
    }

    /// Search videos by keyword (or resolve BV/av directly).
    pub async fn search_videos(&self, keyword: &str, page: u32) -> Result<Vec<VideoItem>, String> {
        let trimmed = keyword.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        // Direct BV lookup convenience
        if let Some(bv) = extract_bvid(trimmed) {
            let detail = self.fetch_video_detail(&bv).await?;
            let cid = detail.pages.first().map(|p| p.cid).unwrap_or(0);
            return Ok(vec![VideoItem {
                bvid: detail.bvid,
                aid: detail.aid,
                cid,
                title: detail.title,
                author: detail.author,
                author_mid: detail.author_mid,
                cover: detail.cover,
                duration_secs: detail.duration,
                play_count: 0,
                part_title: None,
            }]);
        }

        self.ensure_buvid().await;
        let wbi = self.ensure_wbi().await?;
        let qs = wbi.sign(&[
            ("search_type", "video".to_string()),
            ("keyword", trimmed.to_string()),
            ("page", page.to_string()),
            ("page_size", "20".to_string()),
        ]);
        let url = format!("https://api.bilibili.com/x/web-interface/wbi/search/type?{qs}");
        let val = self.get_json(&url).await?;
        let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        if code != 0 {
            return Err(format!(
                "搜索失败 ({code}): {}",
                val.get("message").and_then(|v| v.as_str()).unwrap_or("")
            ));
        }

        let results = val
            .pointer("/data/result")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut list = Vec::new();
        for item in results {
            let bvid = item
                .get("bvid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if bvid.is_empty() {
                continue;
            }
            let raw_title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let dur_str = item.get("duration").and_then(|v| v.as_str()).unwrap_or("0");
            list.push(VideoItem {
                bvid,
                aid: item.get("aid").and_then(|v| v.as_u64()).unwrap_or(0),
                cid: 0,
                title: strip_html_tags(raw_title),
                author: item
                    .get("author")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author_mid: item.get("mid").and_then(|v| v.as_u64()).unwrap_or(0),
                cover: item
                    .get("pic")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                duration_secs: parse_duration_str(dur_str),
                play_count: item.get("play").and_then(|v| v.as_u64()).unwrap_or(0),
                part_title: None,
            });
        }
        Ok(list)
    }

    /// Fetch full video metadata, multi-P pages, and UGC season (合集) episodes.
    pub async fn fetch_video_detail(&self, bvid: &str) -> Result<VideoDetail, String> {
        let url = format!(
            "https://api.bilibili.com/x/web-interface/view?bvid={}",
            urlencoding::encode(bvid)
        );
        let val = self.get_json(&url).await?;
        let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        if code != 0 {
            return Err(format!(
                "获取视频信息失败 ({code}): {}",
                val.get("message").and_then(|v| v.as_str()).unwrap_or("")
            ));
        }
        let d = val.get("data").ok_or("视频详情数据为空")?;
        let aid = d.get("aid").and_then(|v| v.as_u64()).unwrap_or(0);
        let bvid = d
            .get("bvid")
            .and_then(|v| v.as_str())
            .unwrap_or(bvid)
            .to_string();
        let title = d
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let author = d
            .pointer("/owner/name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let author_mid = d
            .pointer("/owner/mid")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let cover = d
            .get("pic")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let desc = d
            .get("desc")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let duration = d.get("duration").and_then(|v| v.as_u64()).unwrap_or(0);

        let mut pages = Vec::new();
        if let Some(arr) = d.get("pages").and_then(|v| v.as_array()) {
            for p in arr {
                pages.push(PageItem {
                    cid: p.get("cid").and_then(|v| v.as_u64()).unwrap_or(0),
                    page: p.get("page").and_then(|v| v.as_u64()).unwrap_or(1) as u32,
                    part: p
                        .get("part")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    duration: p.get("duration").and_then(|v| v.as_u64()).unwrap_or(0),
                });
            }
        }

        // Extract UGC season (合集) episodes if present
        let mut season_episodes = Vec::new();
        let season_title = d
            .pointer("/ugc_season/title")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if let Some(sections) = d.pointer("/ugc_season/sections").and_then(|v| v.as_array()) {
            for sec in sections {
                if let Some(eps) = sec.get("episodes").and_then(|v| v.as_array()) {
                    for ep in eps {
                        let ebv = ep
                            .get("bvid")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        if ebv.is_empty() {
                            continue;
                        }
                        season_episodes.push(VideoItem {
                            bvid: ebv,
                            aid: ep.get("aid").and_then(|v| v.as_u64()).unwrap_or(0),
                            cid: ep.get("cid").and_then(|v| v.as_u64()).unwrap_or(0),
                            title: ep
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string(),
                            author: author.clone(),
                            author_mid,
                            cover: ep
                                .pointer("/arc/pic")
                                .and_then(|v| v.as_str())
                                .unwrap_or(&cover)
                                .to_string(),
                            duration_secs: ep
                                .pointer("/arc/duration")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0),
                            play_count: ep
                                .pointer("/arc/stat/view")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0),
                            part_title: None,
                        });
                    }
                }
            }
        }

        Ok(VideoDetail {
            bvid,
            aid,
            title,
            author,
            author_mid,
            cover,
            desc,
            duration,
            pages,
            season_episodes,
            season_title,
        })
    }

    /// Fetch related videos for auto-play next recommendation.
    pub async fn fetch_related(&self, bvid: &str) -> Result<Vec<VideoItem>, String> {
        let url = format!(
            "https://api.bilibili.com/x/web-interface/archive/related?bvid={}",
            urlencoding::encode(bvid)
        );
        let val = self.get_json(&url).await?;
        let arr = val
            .get("data")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut list = Vec::new();
        for item in arr.into_iter().take(15) {
            let bvid = item
                .get("bvid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if bvid.is_empty() {
                continue;
            }
            list.push(VideoItem {
                bvid,
                aid: item.get("aid").and_then(|v| v.as_u64()).unwrap_or(0),
                cid: item.get("cid").and_then(|v| v.as_u64()).unwrap_or(0),
                title: item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author: item
                    .pointer("/owner/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author_mid: item
                    .pointer("/owner/mid")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                cover: item
                    .get("pic")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                duration_secs: item.get("duration").and_then(|v| v.as_u64()).unwrap_or(0),
                play_count: item
                    .pointer("/stat/view")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                part_title: None,
            });
        }
        Ok(list)
    }

    /// Fetch DASH separated audio & video stream URLs.
    /// Audio stream is ALWAYS fetched separately so audio-only playback avoids downloading/decoding video.
    pub async fn fetch_dash_streams(&self, bvid: &str, cid: u64) -> Result<StreamUrls, String> {
        let wbi = self.ensure_wbi().await?;
        let qs = wbi.sign(&[
            ("bvid", bvid.to_string()),
            ("cid", cid.to_string()),
            ("fnval", "4048".to_string()),
            ("fnver", "0".to_string()),
            ("fourk", "1".to_string()),
        ]);
        let url = format!("https://api.bilibili.com/x/player/wbi/playurl?{qs}");
        let val = self.get_json(&url).await?;
        let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        if code != 0 {
            return Err(format!(
                "获取播放流失败 ({code}): {}",
                val.get("message").and_then(|v| v.as_str()).unwrap_or("")
            ));
        }

        // Prefer DASH separated streams
        if let Some(dash) = val.pointer("/data/dash") {
            let mut audio_candidates: Vec<(u64, String, Option<String>)> = Vec::new();
            if let Some(audios) = dash.get("audio").and_then(|v| v.as_array()) {
                for a in audios {
                    let bw = a.get("bandwidth").and_then(|v| v.as_u64()).unwrap_or(0);
                    let base = a
                        .get("baseUrl")
                        .or_else(|| a.get("base_url"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let backup = a
                        .get("backupUrl")
                        .or_else(|| a.get("backup_url"))
                        .and_then(|v| v.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    if !base.is_empty() {
                        audio_candidates.push((bw, base, backup));
                    }
                }
            }
            // Pick highest-bandwidth standard AAC audio (fast, low RAM, crisp 192kbps)
            audio_candidates.sort_by(|a, b| b.0.cmp(&a.0));
            let (bw, audio_url, audio_backup) = audio_candidates
                .into_iter()
                .next()
                .ok_or("未找到 DASH 音频流")?;

            // Pick best <=1080P H.264/AVC (codecid=7) video stream for smooth low-RAM on-demand video
            let mut video_url = None;
            let mut video_backup = None;
            let mut video_desc = String::new();
            if let Some(videos) = dash.get("video").and_then(|v| v.as_array()) {
                let mut best_score: i64 = -1;
                for v in videos {
                    let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                    let codecid = v.get("codecid").and_then(|x| x.as_u64()).unwrap_or(0);
                    let height = v.get("height").and_then(|x| x.as_u64()).unwrap_or(0);
                    let base = v
                        .get("baseUrl")
                        .or_else(|| v.get("base_url"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    if base.is_empty() {
                        continue;
                    }
                    // Prefer 720p/1080p H.264 (id <= 80, codecid == 7) to keep GPU/RAM light
                    let mut score = if id <= 80 { id as i64 * 10 } else { 500 };
                    if codecid == 7 {
                        score += 1000;
                    }
                    if score > best_score {
                        best_score = score;
                        video_url = Some(base.to_string());
                        video_backup = v
                            .get("backupUrl")
                            .or_else(|| v.get("backup_url"))
                            .and_then(|x| x.as_array())
                            .and_then(|arr| arr.first())
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string());
                        video_desc = format!("{}P", height);
                    }
                }
            }

            return Ok(StreamUrls {
                audio_url,
                audio_backup,
                audio_bitrate_kbps: bw / 1000,
                video_url,
                video_backup,
                video_desc,
            });
        }

        // Fallback to legacy durl if DASH unavailable
        if let Some(durl) = val
            .pointer("/data/durl/0/url")
            .and_then(|v| v.as_str())
        {
            return Ok(StreamUrls {
                audio_url: durl.to_string(),
                audio_backup: None,
                audio_bitrate_kbps: 128,
                video_url: Some(durl.to_string()),
                video_backup: None,
                video_desc: "默认".to_string(),
            });
        }

        Err("未获取到可用音视频地址".to_string())
    }

    /// Fetch user's created favorite folders.
    pub async fn fetch_fav_folders(&self, mid: u64) -> Result<Vec<FavFolder>, String> {
        let url = format!(
            "https://api.bilibili.com/x/v3/fav/folder/created/list-all?up_mid={mid}"
        );
        let val = self.get_json(&url).await?;
        let list = val
            .pointer("/data/list")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut folders = Vec::new();
        for f in list {
            folders.push(FavFolder {
                id: f.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
                title: f
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("默认收藏夹")
                    .to_string(),
                media_count: f.get("media_count").and_then(|v| v.as_u64()).unwrap_or(0),
            });
        }
        Ok(folders)
    }

    /// Fetch videos inside a specific favorite folder.
    pub async fn fetch_fav_videos(&self, media_id: u64, page: u32) -> Result<Vec<VideoItem>, String> {
        let url = format!(
            "https://api.bilibili.com/x/v3/fav/resource/list?media_id={media_id}&pn={page}&ps=20&platform=web"
        );
        let val = self.get_json(&url).await?;
        let medias = val
            .pointer("/data/medias")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut list = Vec::new();
        for m in medias {
            let bvid = m
                .get("bvid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if bvid.is_empty() {
                continue;
            }
            list.push(VideoItem {
                bvid,
                aid: m.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
                cid: 0,
                title: m
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author: m
                    .pointer("/upper/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author_mid: m
                    .pointer("/upper/mid")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                cover: m
                    .get("cover")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                duration_secs: m.get("duration").and_then(|v| v.as_u64()).unwrap_or(0),
                play_count: m
                    .pointer("/cnt_info/play")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                part_title: None,
            });
        }
        Ok(list)
    }

    /// Fetch Watch Later (稍后再看).
    pub async fn fetch_watch_later(&self) -> Result<Vec<VideoItem>, String> {
        let val = self
            .get_json("https://api.bilibili.com/x/v2/history/toview/web")
            .await?;
        let arr = val
            .pointer("/data/list")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut list = Vec::new();
        for item in arr {
            let bvid = item
                .get("bvid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if bvid.is_empty() {
                continue;
            }
            list.push(VideoItem {
                bvid,
                aid: item.get("aid").and_then(|v| v.as_u64()).unwrap_or(0),
                cid: item.get("cid").and_then(|v| v.as_u64()).unwrap_or(0),
                title: item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author: item
                    .pointer("/owner/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author_mid: item
                    .pointer("/owner/mid")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                cover: item
                    .get("pic")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                duration_secs: item.get("duration").and_then(|v| v.as_u64()).unwrap_or(0),
                play_count: item
                    .pointer("/stat/view")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                part_title: None,
            });
        }
        Ok(list)
    }

    /// Fetch Watch History (观看历史).
    pub async fn fetch_history(&self) -> Result<Vec<VideoItem>, String> {
        let val = self
            .get_json("https://api.bilibili.com/x/web-interface/history/cursor?max=0&view_at=0&business=archive&ps=24")
            .await?;
        let arr = val
            .pointer("/data/list")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut list = Vec::new();
        for item in arr {
            let bvid = item
                .pointer("/history/bvid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if bvid.is_empty() {
                continue;
            }
            list.push(VideoItem {
                bvid,
                aid: item
                    .pointer("/history/oid")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                cid: item
                    .pointer("/history/cid")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                title: item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author: item
                    .get("author_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                author_mid: item
                    .get("author_mid")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                cover: item
                    .get("cover")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                duration_secs: item.get("duration").and_then(|v| v.as_u64()).unwrap_or(0),
                play_count: 0,
                part_title: None,
            });
        }
        Ok(list)
    }

    /// Report playback progress back to Bilibili Watch History.
    pub async fn report_history(&self, aid: u64, cid: u64, progress_secs: u64) {
        let csrf = self.csrf().await;
        if csrf.is_empty() || aid == 0 || cid == 0 {
            return;
        }
        let _ = self
            .post_form(
                "https://api.bilibili.com/x/v2/history/report",
                &[
                    ("aid", aid.to_string()),
                    ("cid", cid.to_string()),
                    ("progress", progress_secs.to_string()),
                    ("platform", "web".to_string()),
                    ("csrf", csrf),
                ],
            )
            .await;
    }

    /// Fetch comments for a video (aid) with full pagination_str + legacy fallback.
    pub async fn fetch_comments(
        &self,
        aid: u64,
        sort: CommentSort,
    ) -> Result<Vec<CommentItem>, String> {
        let wbi = self.ensure_wbi().await?;
        let mode = match sort {
            CommentSort::Hot => "3",
            CommentSort::Latest => "2",
        };
        let qs = wbi.sign(&[
            ("oid", aid.to_string()),
            ("type", "1".to_string()),
            ("mode", mode.to_string()),
            ("plat", "1".to_string()),
            ("pagination_str", r#"{"offset":""}"#.to_string()),
        ]);
        let url = format!("https://api.bilibili.com/x/v2/reply/wbi/main?{qs}");
        let mut list: Vec<CommentItem> = Vec::new();
        if let Ok(val) = self.get_json(&url).await {
            if let Some(replies) = val.pointer("/data/replies").and_then(|v| v.as_array()) {
                list = replies.iter().map(parse_comment).collect();
            }
        }
        // Fallback to classic v2/reply if WBI main returned fewer than 2 comments
        if list.len() < 2 {
            let legacy_sort = match sort {
                CommentSort::Hot => 2,
                CommentSort::Latest => 0,
            };
            let legacy_url = format!(
                "https://api.bilibili.com/x/v2/reply?type=1&oid={aid}&sort={legacy_sort}&pn=1&ps=20"
            );
            if let Ok(val) = self.get_json(&legacy_url).await {
                if let Some(replies) = val.pointer("/data/replies").and_then(|v| v.as_array()) {
                    if replies.len() > list.len() {
                        list = replies.iter().map(parse_comment).collect();
                    }
                }
            }
        }
        Ok(list)
    }

    /// Post a comment or reply to a root comment.
    pub async fn post_comment(
        &self,
        aid: u64,
        message: &str,
        reply_to_rpid: Option<u64>,
    ) -> Result<(), String> {
        let csrf = self.csrf().await;
        if csrf.is_empty() {
            return Err("请先扫码登录 B站 账号后再发表评论".to_string());
        }
        let msg = message.trim();
        if msg.is_empty() {
            return Err("评论内容不能为空".to_string());
        }
        let mut form = vec![
            ("oid", aid.to_string()),
            ("type", "1".to_string()),
            ("message", msg.to_string()),
            ("plat", "1".to_string()),
            ("csrf", csrf),
        ];
        if let Some(rpid) = reply_to_rpid {
            form.push(("root", rpid.to_string()));
            form.push(("parent", rpid.to_string()));
        }
        let val = self
            .post_form("https://api.bilibili.com/x/v2/reply/add", &form)
            .await?;
        let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        if code != 0 {
            return Err(format!(
                "发送评论失败 ({code}): {}",
                val.get("message").and_then(|v| v.as_str()).unwrap_or("")
            ));
        }
        Ok(())
    }

    /// Check whether video is liked and favoured by current user.
    pub async fn fetch_interaction_status(&self, bvid: &str, aid: u64) -> (bool, bool) {
        let liked = self
            .get_json(&format!(
                "https://api.bilibili.com/x/web-interface/archive/has/like?bvid={}",
                urlencoding::encode(bvid)
            ))
            .await
            .ok()
            .and_then(|v| v.get("data").and_then(|d| d.as_i64()))
            .unwrap_or(0)
            == 1;

        let favoured = self
            .get_json(&format!(
                "https://api.bilibili.com/x/v2/fav/video/favoured?aid={aid}"
            ))
            .await
            .ok()
            .and_then(|v| v.pointer("/data/favoured").and_then(|d| d.as_bool()))
            .unwrap_or(false);

        (liked, favoured)
    }

    /// Toggle like on a video.
    pub async fn set_like(&self, bvid: &str, like: bool) -> Result<(), String> {
        let csrf = self.csrf().await;
        if csrf.is_empty() {
            return Err("请先扫码登录".to_string());
        }
        let val = self
            .post_form(
                "https://api.bilibili.com/x/web-interface/archive/like",
                &[
                    ("bvid", bvid.to_string()),
                    ("like", if like { "1" } else { "2" }.to_string()),
                    ("csrf", csrf),
                ],
            )
            .await?;
        let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        if code != 0 && code != 65006 {
            return Err(format!(
                "点赞操作失败 ({code}): {}",
                val.get("message").and_then(|v| v.as_str()).unwrap_or("")
            ));
        }
        Ok(())
    }

    /// Add or remove a video from a favorite folder.
    pub async fn set_favorite(
        &self,
        aid: u64,
        folder_id: u64,
        add: bool,
    ) -> Result<(), String> {
        let csrf = self.csrf().await;
        if csrf.is_empty() {
            return Err("请先扫码登录".to_string());
        }
        let (add_ids, del_ids) = if add {
            (folder_id.to_string(), String::new())
        } else {
            (String::new(), folder_id.to_string())
        };
        let val = self
            .post_form(
                "https://api.bilibili.com/x/v3/fav/resource/deal",
                &[
                    ("rid", aid.to_string()),
                    ("type", "2".to_string()),
                    ("add_media_ids", add_ids),
                    ("del_media_ids", del_ids),
                    ("csrf", csrf),
                ],
            )
            .await?;
        let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
        if code != 0 {
            return Err(format!(
                "收藏操作失败 ({code}): {}",
                val.get("message").and_then(|v| v.as_str()).unwrap_or("")
            ));
        }
        Ok(())
    }

    /// Fetch UP author profile card + paginated uploaded videos (WBI space API with search fallback).
    pub async fn fetch_author_space(
        &self,
        mid: u64,
        fallback_name: &str,
        page: u32,
        sort: AuthorSort,
    ) -> Result<AuthorSpacePage, String> {
        self.ensure_buvid().await;
        let referer = format!("https://space.bilibili.com/{mid}/video");

        // 1. Fetch lightweight author profile card on page 1
        let mut profile = None;
        if page == 1 && mid > 0 {
            let card_url = format!("https://api.bilibili.com/x/web-interface/card?mid={mid}");
            if let Ok(val) = self.get_json_with_referer(&card_url, &referer).await {
                if val.get("code").and_then(|v| v.as_i64()) == Some(0) {
                    if let Some(data) = val.get("data") {
                        let name = data
                            .pointer("/card/name")
                            .and_then(|v| v.as_str())
                            .unwrap_or(fallback_name)
                            .to_string();
                        let face = data
                            .pointer("/card/face")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let sign = data
                            .pointer("/card/sign")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let fans = data
                            .pointer("/follower")
                            .or_else(|| data.pointer("/card/fans"))
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0);
                        let archive_count = data
                            .get("archive_count")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0);
                        profile = Some(AuthorProfile {
                            mid,
                            name,
                            face,
                            sign,
                            fans,
                            archive_count,
                        });
                    }
                }
            }
        }

        // 2. Fetch uploaded videos via WBI space endpoint
        let order = match sort {
            AuthorSort::Pubdate => "pubdate",
            AuthorSort::Click => "click",
        };
        let ps = 24u32;

        if mid > 0 {
            if let Ok(wbi) = self.ensure_wbi().await {
                let qs = wbi.sign(&[
                    ("mid", mid.to_string()),
                    ("ps", ps.to_string()),
                    ("tid", "0".to_string()),
                    ("pn", page.to_string()),
                    ("order", order.to_string()),
                    ("platform", "web".to_string()),
                    ("web_location", "1550101".to_string()),
                ]);
                let url = format!("https://api.bilibili.com/x/space/wbi/arc/search?{qs}");
                if let Ok(val) = self.get_json_with_referer(&url, &referer).await {
                    if val.get("code").and_then(|v| v.as_i64()) == Some(0) {
                        let total_count = val
                            .pointer("/data/page/count")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0);
                        let vlist = val
                            .pointer("/data/list/vlist")
                            .and_then(|v| v.as_array())
                            .cloned()
                            .unwrap_or_default();
                        let mut videos = Vec::new();
                        for item in vlist {
                            let bvid = item
                                .get("bvid")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            if bvid.is_empty() {
                                continue;
                            }
                            let len_str =
                                item.get("length").and_then(|v| v.as_str()).unwrap_or("0");
                            let author = item
                                .get("author")
                                .and_then(|v| v.as_str())
                                .unwrap_or(fallback_name)
                                .to_string();
                            let play_count = item
                                .get("play")
                                .and_then(|v| {
                                    v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                                })
                                .unwrap_or(0);
                            videos.push(VideoItem {
                                bvid,
                                aid: item.get("aid").and_then(|v| v.as_u64()).unwrap_or(0),
                                cid: 0,
                                title: item
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                author,
                                author_mid: item
                                    .get("mid")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(mid),
                                cover: item
                                    .get("pic")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                duration_secs: parse_duration_str(len_str),
                                play_count,
                                part_title: None,
                            });
                        }
                        let loaded_so_far = (page as u64) * (ps as u64);
                        let has_more = total_count > loaded_so_far && !videos.is_empty();
                        return Ok(AuthorSpacePage {
                            profile,
                            videos,
                            total_count,
                            page,
                            has_more,
                        });
                    }
                }
            }
        }

        // 3. Resilient fallback: search videos by UP name & filter by mid/author if space API throttled
        if !fallback_name.trim().is_empty() {
            let searched = self.search_videos(fallback_name, page).await?;
            let filtered: Vec<VideoItem> = searched
                .into_iter()
                .filter(|v| {
                    (mid > 0 && v.author_mid == mid)
                        || v.author.eq_ignore_ascii_case(fallback_name)
                })
                .collect();
            let count = filtered.len() as u64;
            return Ok(AuthorSpacePage {
                profile,
                videos: filtered,
                total_count: count,
                page,
                has_more: false,
            });
        }

        Err("获取 UP 主投稿列表失败，请稍后重试".to_string())
    }
}

fn parse_comment(v: &Value) -> CommentItem {
    let sub_replies = v
        .get("replies")
        .and_then(|r| r.as_array())
        .map(|arr| arr.iter().take(3).map(parse_comment).collect())
        .unwrap_or_default();
    CommentItem {
        rpid: v.get("rpid").and_then(|x| x.as_u64()).unwrap_or(0),
        uname: v
            .pointer("/member/uname")
            .and_then(|x| x.as_str())
            .unwrap_or("匿名")
            .to_string(),
        message: v
            .pointer("/content/message")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        like_count: v.get("like").and_then(|x| x.as_u64()).unwrap_or(0),
        ctime: v.get("ctime").and_then(|x| x.as_u64()).unwrap_or(0),
        reply_count: v.get("rcount").and_then(|x| x.as_u64()).unwrap_or(0),
        sub_replies,
    }
}

fn extract_bvid(input: &str) -> Option<String> {
    if let Some(pos) = input.find("BV1") {
        let candidate: String = input[pos..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if candidate.len() == 12 {
            return Some(candidate);
        }
    }
    None
}
