pub mod mpv_ffi;

use crate::bili::models::{StreamUrls, VideoItem};
use crate::player::mpv_ffi::MpvHandle;
use crate::sys::memory::trim_working_set;
use crate::sys::video_host::VideoHostWindow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopMode {
    ListLoop,
    SingleLoop,
    Shuffle,
    AutoRelated,
}

impl LoopMode {
    pub fn next(self) -> Self {
        match self {
            Self::ListLoop => Self::SingleLoop,
            Self::SingleLoop => Self::Shuffle,
            Self::Shuffle => Self::AutoRelated,
            Self::AutoRelated => Self::ListLoop,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ListLoop => "列表循环",
            Self::SingleLoop => "单曲循环",
            Self::Shuffle => "随机播放",
            Self::AutoRelated => "自动连播",
        }
    }
}

pub struct PlayerEngine {
    mpv: Option<MpvHandle>,
    video_host: Option<VideoHostWindow>,
    pub video_mode: bool,
    pub is_playing: bool,
    pub position: f64,
    pub duration: f64,
    pub volume: f64,
    pub loop_mode: LoopMode,
    pub queue: Vec<VideoItem>,
    pub current_index: Option<usize>,
    pub current_streams: Option<StreamUrls>,
    pending_video_audio_url: Option<String>,
    shuffle_seed: u64,
}

impl PlayerEngine {
    pub fn new(initial_volume: f64) -> Self {
        Self {
            mpv: None,
            video_host: None,
            video_mode: false,
            is_playing: false,
            position: 0.0,
            duration: 0.0,
            volume: initial_volume.clamp(0.0, 100.0),
            loop_mode: LoopMode::AutoRelated,
            queue: Vec::new(),
            current_index: None,
            current_streams: None,
            pending_video_audio_url: None,
            shuffle_seed: 0x9E3779B97F4A7C15,
        }
    }

    pub fn current_track(&self) -> Option<&VideoItem> {
        self.current_index.and_then(|i| self.queue.get(i))
    }

    pub fn set_queue_and_select(&mut self, items: Vec<VideoItem>, index: usize) {
        self.queue = items;
        self.current_index = if index < self.queue.len() {
            Some(index)
        } else if !self.queue.is_empty() {
            Some(0)
        } else {
            None
        };
    }

    pub fn start_audio_only(&mut self, streams: StreamUrls, start_pos: f64) -> Result<(), String> {
        // Destroy any video handle + child HWND first to free GPU/decoder memory immediately
        self.teardown_video_host();
        self.video_mode = false;
        self.current_streams = Some(streams.clone());

        // Reuse or recreate pure-audio mpv
        if self.mpv.is_none() || start_pos > 0.5 {
            self.mpv = None;
            self.mpv = Some(MpvHandle::new_audio_only(self.volume, start_pos)?);
        }
        if let Some(mpv) = &self.mpv {
            mpv.set_volume(self.volume);
            mpv.load_url(&streams.audio_url)?;
            mpv.set_paused(false);
        }
        self.is_playing = true;
        self.position = start_pos;
        Ok(())
    }

    /// Enable on-demand video by creating native Win32 child HWND and switching to a GPU mpv instance.
    pub fn enable_video_mode(
        &mut self,
        parent_hwnd: isize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> Result<(), String> {
        let streams = self
            .current_streams
            .clone()
            .ok_or("当前没有正在播放的视频流")?;
        let video_url = streams
            .video_url
            .clone()
            .ok_or("该视频未提供可用画面流")?;

        let resume_pos = self.position;
        let was_paused = !self.is_playing;

        // Destroy audio-only handle first
        self.mpv = None;
        self.video_host = None;

        let host = VideoHostWindow::create(parent_hwnd, x, y, w, h)
            .ok_or("创建视频渲染子窗口失败")?;
        let hwnd = host.hwnd();

        let mpv = MpvHandle::new_with_video(hwnd, self.volume, resume_pos)?;
        mpv.load_url(&video_url)?;
        if was_paused {
            mpv.set_paused(true);
        }

        // Attach external DASH audio track explicitly once FILE_LOADED fires (100% reliable audio!)
        self.pending_video_audio_url = if streams.audio_url != video_url {
            Some(streams.audio_url)
        } else {
            None
        };
        self.video_host = Some(host);
        self.mpv = Some(mpv);
        self.video_mode = true;
        Ok(())
    }

    /// Immediately destroy video decoder, GPU context, and Win32 child HWND, resuming pure audio seamlessly.
    pub fn disable_video_mode(&mut self) -> Result<(), String> {
        if !self.video_mode {
            return Ok(());
        }
        let resume_pos = self.position;
        let was_paused = !self.is_playing;
        let streams = self.current_streams.clone();

        // 1. Terminate video mpv (frees GPU textures & hardware decoder buffers)
        self.mpv = None;
        // 2. Destroy Win32 child HWND
        self.video_host = None;
        self.video_mode = false;
        // 3. Reclaim freed physical pages
        trim_working_set();

        // 4. Resume ultra-light audio-only playback from exact timestamp
        if let Some(st) = streams {
            let mpv = MpvHandle::new_audio_only(self.volume, resume_pos)?;
            mpv.load_url(&st.audio_url)?;
            if was_paused {
                mpv.set_paused(true);
            }
            self.mpv = Some(mpv);
        }
        Ok(())
    }

    pub fn update_video_bounds(&self, x: i32, y: i32, w: i32, h: i32, visible: bool) {
        if let Some(host) = &self.video_host {
            host.set_bounds(x, y, w, h);
            host.set_visible(visible);
        }
    }

    pub fn teardown_video_host(&mut self) {
        if self.video_mode {
            self.mpv = None;
            self.video_host = None;
            self.video_mode = false;
            trim_working_set();
        }
    }

    pub fn toggle_pause(&mut self) {
        if let Some(mpv) = &self.mpv {
            let next_paused = self.is_playing;
            mpv.set_paused(next_paused);
            self.is_playing = !next_paused;
        }
    }

    pub fn set_playing(&mut self, playing: bool) {
        if let Some(mpv) = &self.mpv {
            mpv.set_paused(!playing);
            self.is_playing = playing;
        }
    }

    pub fn set_volume(&mut self, volume: f64) {
        self.volume = volume.clamp(0.0, 100.0);
        if let Some(mpv) = &self.mpv {
            mpv.set_volume(self.volume);
        }
    }

    pub fn seek(&mut self, secs: f64) {
        let target = secs.clamp(0.0, self.duration.max(1.0));
        self.position = target;
        if let Some(mpv) = &self.mpv {
            mpv.seek_absolute(target);
        }
    }

    /// Poll mpv playback position, pause state, and detect natural EOF.
    /// Returns true if natural EOF occurred.
    pub fn tick(&mut self) -> bool {
        let Some(mpv) = &self.mpv else {
            return false;
        };
        let (eof, loaded) = mpv.poll_eof();
        if loaded {
            if let Some(audio_url) = self.pending_video_audio_url.take() {
                let _ = mpv.add_audio_track(&audio_url);
                mpv.set_volume(self.volume);
            }
        }
        if let Some(pos) = mpv.get_double("time-pos") {
            if pos >= 0.0 {
                self.position = pos;
            }
        }
        if let Some(dur) = mpv.get_double("duration") {
            if dur > 0.0 {
                self.duration = dur;
            }
        }
        if let Some(paused) = mpv.get_flag("pause") {
            self.is_playing = !paused;
        }
        eof
    }

    /// Compute the next queue index according to loop mode. Returns None when AutoRelated needs to fetch a related track.
    pub fn next_index(&mut self, user_forced: bool) -> Option<usize> {
        let len = self.queue.len();
        if len == 0 {
            return None;
        }
        let cur = self.current_index.unwrap_or(0);
        match self.loop_mode {
            LoopMode::SingleLoop if !user_forced => Some(cur),
            LoopMode::ListLoop | LoopMode::SingleLoop => Some((cur + 1) % len),
            LoopMode::Shuffle => {
                if len == 1 {
                    return Some(0);
                }
                self.shuffle_seed = self
                    .shuffle_seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let mut next = ((self.shuffle_seed >> 33) as usize) % len;
                if next == cur {
                    next = (cur + 1) % len;
                }
                Some(next)
            }
            LoopMode::AutoRelated => {
                if cur + 1 < len {
                    Some(cur + 1)
                } else {
                    None
                }
            }
        }
    }

    pub fn prev_index(&self) -> Option<usize> {
        let len = self.queue.len();
        if len == 0 {
            return None;
        }
        let cur = self.current_index.unwrap_or(0);
        if cur > 0 {
            Some(cur - 1)
        } else {
            Some(len - 1)
        }
    }
}
