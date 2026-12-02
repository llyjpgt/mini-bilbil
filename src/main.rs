#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bili;
mod config;
mod icons;
mod player;
mod sys;
mod ui;

use crate::bili::models::*;
use crate::bili::BiliClient;
use crate::config::{GlassTier, SessionConfig, ThemePref};
use crate::icons::{icon, IconKind};
use crate::player::{LoopMode, PlayerEngine};
use crate::sys::ime_bridge::ImeBridge;
use crate::sys::memory::{current_memory_stats, trim_working_set, MemoryStats};
use crate::sys::single_instance::{poll_wake_signal, SingleInstanceGuard};
use crate::sys::smtc::{SmtcController, SmtcEvent};
use crate::sys::tray::{TrayAction, TrayController};
use crate::sys::tray_popup::{render_offline_previews, PopupSnapshot};
use crate::sys::window_fx::{apply_window_glass_frame, detect_windows_light_mode};
use crate::ui::*;

use iced::widget::{
    button, canvas, column, container, horizontal_space, image, mouse_area, row, scrollable,
    slider, stack, text, text_input, Space,
};
use iced::{
    Alignment, Color, Element, Event, Font, Length, Padding, Point, Size, Subscription, Task, Theme,
};
use raw_window_handle::RawWindowHandle;
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusedInput {
    None,
    Search,
    Comment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Recommend,
    Search,
    Favorites,
    WatchLater,
    History,
    Queue,
    NowPlaying,
    AuthorSpace,
    Login,
}

#[derive(Debug, Clone)]
enum Message {
    Tick,
    AnimTick,
    MotionTick,
    WindowHandleResolved(Option<iced::window::Id>, Option<isize>),
    ScaleFactorResolved(f32),
    WindowEvent(Event),
    CloseRequested(iced::window::Id),
    DragWindow,
    MinimizeWindow,
    MinimizeToTray,
    ShowFromTray,
    QuitApp,

    // Theme & Glass & Navigation & Auth
    SetThemePref(ThemePref),
    ToggleTheme,
    SetGlassTier(GlassTier),
    SelectNavIndex(usize),
    SelectTab(NavTab),
    ToggleSettingsPopover,
    UserLoaded(Result<Option<UserInfo>, String>),
    StartQrLogin,
    QrGenerated(Result<QrCodeInfo, String>),
    QrPolled(QrPollStatus),
    Logout,

    // Content Feeds
    RefreshRecommend,
    RecommendLoaded(Result<Vec<VideoItem>, String>),
    SearchInputChanged(String),
    SubmitSearch,
    SearchLoaded(Result<Vec<VideoItem>, String>),
    FavFoldersLoaded(Result<Vec<FavFolder>, String>),
    SelectFavFolder(u64),
    FavVideosLoaded(Result<Vec<VideoItem>, String>),
    WatchLaterLoaded(Result<Vec<VideoItem>, String>),
    HistoryLoaded(Result<Vec<VideoItem>, String>),

    // Author Profile Space (UP主主页)
    OpenAuthorSpace { mid: u64, name: String },
    AuthorSpaceLoaded(Result<AuthorSpacePage, String>),
    SwitchAuthorSort(AuthorSort),
    LoadMoreAuthorVideos,
    CloseAuthorSpace,

    // Playback & Queue
    PlayFromList(Vec<VideoItem>, usize),
    PlayQueueIndex(usize),
    RemoveQueueIndex(usize),
    ClearQueue,
    VideoDetailAndStreamLoaded {
        track: VideoItem,
        detail: VideoDetail,
        streams: StreamUrls,
    },
    PlaybackLoadError(String),
    SelectPage(usize),
    QueueAllPagesOrSeason,
    TogglePlayPause,
    NextTrack,
    PrevTrack,
    CycleLoopMode,
    SeekChanged(f64),
    SeekRelease,
    VolumeChanged(f64),
    ToggleVideoMode,
    RelatedLoadedForAutoPlay(Result<Vec<VideoItem>, String>),

    // Interactions & Comments
    InteractionStatusLoaded(bool, bool),
    ToggleLike,
    LikeDone(Result<bool, String>),
    ToggleFavorite,
    FavoriteDone(Result<bool, String>),
    SwitchCommentSort(CommentSort),
    CommentsLoaded(Result<Vec<CommentItem>, String>),
    CommentInputChanged(String),
    SetReplyTarget(Option<(u64, String)>),
    SubmitComment,
    CommentPosted(Result<(), String>),

    // Pre-decoded rounded 16:9 RGBA thumbnails & tiny circular avatars
    CoverLoaded(String, Option<(u32, u32, Vec<u8>)>),
    UserAvatarLoaded(Option<(u32, u32, Vec<u8>)>),
    AuthorAvatarLoaded(u64, Option<(u32, u32, Vec<u8>)>),
    Noop,
}

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/app_icon_64.png");

fn load_app_icon_rgba() -> Option<(u32, u32, Vec<u8>)> {
    let img = ::image::load_from_memory(APP_ICON_PNG).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some((w, h, rgba.into_raw()))
}

fn build_window_icon() -> Option<iced::window::Icon> {
    let (w, h, rgba) = load_app_icon_rgba()?;
    iced::window::icon::from_rgba(rgba, w, h).ok()
}

struct BiliLiteApp {
    client: BiliClient,
    player: PlayerEngine,
    tray: Option<TrayController>,
    smtc: Option<SmtcController>,
    ime: Option<ImeBridge>,
    app_icon_handle: Option<image::Handle>,
    focused_input: FocusedInput,
    last_cursor: Point,
    search_input_id: text_input::Id,
    comment_input_id: text_input::Id,

    // Theme & Glass & Window state
    theme_pref: ThemePref,
    light_mode: bool,
    glass_tier: GlassTier,
    window_id: Option<iced::window::Id>,
    main_hwnd: isize,
    window_size: Size,
    scale_factor: f32,
    is_hidden_to_tray: bool,
    mem_stats: MemoryStats,
    last_mem_check: Instant,
    last_history_report: Instant,
    last_qr_poll: Instant,

    // Smooth macOS 27 CubicEase motion states (0% idle CPU/GPU once settled!)
    anim_phase: f32,
    nav_pill_anim: SmoothAnim,
    theme_pill_anim: SmoothAnim,
    glass_pill_anim: SmoothAnim,
    content_enter_y: SmoothAnim,

    // UI state
    active_tab: NavTab,
    prev_tab: NavTab,
    settings_open: bool,
    status_msg: String,
    is_loading: bool,
    user: Option<UserInfo>,
    user_avatar: Option<image::Handle>,

    // QR Login
    qr_key: Option<String>,
    qr_handle: Option<image::Handle>,
    qr_status: String,

    // Lists
    recommend_idx: u32,
    recommend_list: Vec<VideoItem>,
    search_query: String,
    search_list: Vec<VideoItem>,
    fav_folders: Vec<FavFolder>,
    selected_fav_folder: Option<u64>,
    fav_list: Vec<VideoItem>,
    watch_later_list: Vec<VideoItem>,
    history_list: Vec<VideoItem>,

    // Author Space (UP主主页)
    author_mid: u64,
    author_name: String,
    author_profile: Option<AuthorProfile>,
    author_avatar: Option<image::Handle>,
    author_sort: AuthorSort,
    author_page: u32,
    author_total: u64,
    author_has_more: bool,
    author_videos: Vec<VideoItem>,

    // Now Playing detail & comments
    current_detail: Option<VideoDetail>,
    current_liked: bool,
    current_favoured: bool,
    comments: Vec<CommentItem>,
    comment_sort: CommentSort,
    comment_input: String,
    reply_target: Option<(u64, String)>,

    seeking_value: Option<f64>,

    covers: CoverCache,
    in_flight_covers: HashSet<String>,
}

impl BiliLiteApp {
    fn resolve_light_mode(pref: ThemePref) -> bool {
        match pref {
            ThemePref::Light => true,
            ThemePref::Dark => false,
            ThemePref::Auto => detect_windows_light_mode(),
        }
    }

    fn nav_tab_to_seg_index(tab: NavTab) -> Option<usize> {
        match tab {
            NavTab::Recommend => Some(0),
            NavTab::Favorites => Some(1),
            NavTab::WatchLater => Some(2),
            NavTab::History => Some(3),
            NavTab::NowPlaying => Some(4),
            NavTab::Queue => Some(5),
            _ => None,
        }
    }

    fn has_active_motion(&self) -> bool {
        self.nav_pill_anim.is_active()
            || self.theme_pill_anim.is_active()
            || self.glass_pill_anim.is_active()
            || self.content_enter_y.is_active()
    }

    fn new() -> (Self, Task<Message>) {
        let session = SessionConfig::load();
        let initial_vol = session.volume;
        let theme_pref = match std::env::var("BILI_LIGHT_MODE").ok().as_deref() {
            Some("1") | Some("true") => ThemePref::Light,
            Some("0") | Some("false") => ThemePref::Dark,
            _ => session.theme_pref,
        };
        let light_mode = Self::resolve_light_mode(theme_pref);
        let glass_tier = session.glass_tier;
        let client = BiliClient::new(session);
        let tray = TrayController::new();
        let smtc = SmtcController::new();

        let mut content_enter_y = SmoothAnim::settled(0.0);
        content_enter_y.trigger_from(8.0, 0.0, 190.0);

        let app = Self {
            client: client.clone(),
            player: PlayerEngine::new(initial_vol),
            tray,
            smtc,
            ime: None,
            app_icon_handle: load_app_icon_rgba()
                .map(|(w, h, rgba)| image::Handle::from_rgba(w, h, rgba)),
            focused_input: FocusedInput::Search,
            last_cursor: Point::ORIGIN,
            search_input_id: text_input::Id::new("bili_search_input"),
            comment_input_id: text_input::Id::new("bili_comment_input"),
            theme_pref,
            light_mode,
            glass_tier,
            window_id: None,
            main_hwnd: 0,
            window_size: Size::new(720.0, 520.0),
            scale_factor: 1.0,
            is_hidden_to_tray: false,
            mem_stats: current_memory_stats(),
            last_mem_check: Instant::now(),
            last_history_report: Instant::now(),
            last_qr_poll: Instant::now(),
            anim_phase: 0.0,
            nav_pill_anim: SmoothAnim::settled(0.0),
            theme_pill_anim: SmoothAnim::settled(theme_pref.index() as f32),
            glass_pill_anim: SmoothAnim::settled(glass_tier.index() as f32),
            content_enter_y,
            active_tab: NavTab::Recommend,
            prev_tab: NavTab::Recommend,
            settings_open: false,
            status_msg: "纯音频就绪".to_string(),
            is_loading: true,
            user: None,
            user_avatar: None,
            qr_key: None,
            qr_handle: None,
            qr_status: String::new(),
            recommend_idx: 1,
            recommend_list: Vec::new(),
            search_query: String::new(),
            search_list: Vec::new(),
            fav_folders: Vec::new(),
            selected_fav_folder: None,
            fav_list: Vec::new(),
            watch_later_list: Vec::new(),
            history_list: Vec::new(),
            author_mid: 0,
            author_name: String::new(),
            author_profile: None,
            author_avatar: None,
            author_sort: AuthorSort::Pubdate,
            author_page: 1,
            author_total: 0,
            author_has_more: false,
            author_videos: Vec::new(),
            current_detail: None,
            current_liked: false,
            current_favoured: false,
            comments: Vec::new(),
            comment_sort: CommentSort::Hot,
            comment_input: String::new(),
            reply_target: None,
            seeking_value: None,
            covers: CoverCache::new(30),
            in_flight_covers: HashSet::new(),
        };

        let c1 = client.clone();
        let c2 = client.clone();
        let resolve_hwnd = iced::window::get_latest().then(|maybe_id| match maybe_id {
            Some(id) => Task::batch(vec![
                iced::window::run_with_handle(id, move |handle| {
                    let raw = match handle.as_raw() {
                        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as isize),
                        _ => None,
                    };
                    Message::WindowHandleResolved(Some(id), raw)
                }),
                iced::window::get_scale_factor(id).map(Message::ScaleFactorResolved),
            ]),
            None => Task::none(),
        });

        let init_tasks = Task::batch(vec![
            resolve_hwnd,
            Task::perform(async move { c1.fetch_nav_user().await }, Message::UserLoaded),
            Task::perform(
                async move { c2.fetch_recommend(1).await },
                Message::RecommendLoaded,
            ),
        ]);

        (app, init_tasks)
    }

    fn title(&self) -> String {
        if let Some(track) = self.player.current_track() {
            let icon = if self.player.is_playing { "▶" } else { "⏸" };
            format!("{icon} {} — mini bilbil", track.display_title())
        } else {
            "mini bilbil".to_string()
        }
    }

    fn theme(&self) -> Theme {
        if self.light_mode {
            Theme::Light
        } else {
            Theme::Dark
        }
    }

    fn app_style(&self, _theme: &Theme) -> iced::application::Appearance {
        let p = Palette::for_mode(self.light_mode, self.glass_tier);
        iced::application::Appearance {
            // Transparent clear color lets Windows 11 DWM Acrylic live Gaussian blur shine through!
            background_color: Color::TRANSPARENT,
            text_color: p.ink_primary,
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        let tick_ms = if self.is_hidden_to_tray { 250 } else { 60 };
        let mut subs = vec![
            iced::time::every(Duration::from_millis(tick_ms)).map(|_| Message::Tick),
            iced::window::close_requests().map(Message::CloseRequested),
            iced::event::listen().map(Message::WindowEvent),
        ];
        if !self.is_hidden_to_tray && self.has_active_motion() {
            // 60fps silky CubicEase motion ONLY during active 170ms/190ms transitions (0% idle cost!)
            subs.push(iced::time::every(Duration::from_millis(16)).map(|_| Message::MotionTick));
        }
        if !self.is_hidden_to_tray && self.player.is_playing {
            subs.push(iced::time::every(Duration::from_millis(33)).map(|_| Message::AnimTick));
        }
        Subscription::batch(subs)
    }

    fn video_stage_physical_rect(&self) -> (i32, i32, i32, i32) {
        let s = self.scale_factor.max(1.0);
        // Compact unified layout: left padding 14, top bar 44 + nav bar 38 + NowPlaying bar 34 + gaps 14 = 130
        let x = (14.0 * s) as i32;
        let y = (130.0 * s) as i32;
        let w = ((self.window_size.width - 28.0).max(320.0) * s) as i32;
        let h = (210.0 * s) as i32;
        (x, y, w, h)
    }

    fn popup_snapshot(&self) -> PopupSnapshot {
        PopupSnapshot {
            track_title: self
                .player
                .current_track()
                .map(|t| t.display_title())
                .unwrap_or_default(),
            is_playing: self.player.is_playing,
            light_mode: self.light_mode,
            private_ram_mb: self.mem_stats.private_mb,
        }
    }

    fn persist_appearance(&self) -> Task<Message> {
        let tp = self.theme_pref;
        let gt = self.glass_tier;
        let client = self.client.clone();
        Task::perform(
            async move {
                let mut s = client.session.write().await;
                s.theme_pref = tp;
                s.glass_tier = gt;
                s.save();
            },
            |_| Message::Noop,
        )
    }

    fn schedule_covers_for(&mut self, items: &[VideoItem]) -> Task<Message> {
        if self.is_hidden_to_tray {
            return Task::none();
        }
        let mut tasks = Vec::new();
        for item in items.iter().take(18) {
            let url = item.thumb_url();
            if url.is_empty()
                || self.covers.contains(&url)
                || self.in_flight_covers.contains(&url)
            {
                continue;
            }
            self.in_flight_covers.insert(url.clone());
            let client = self.client.clone();
            tasks.push(Task::perform(
                async move {
                    let decoded = match client.fetch_bytes(&url).await {
                        Ok(bytes) => tokio::task::spawn_blocking(move || {
                            // Full crisp 16:9 2x Retina rounded cover (384x216, r=20)
                            decode_rounded_thumbnail(&bytes, 384, 216, 20.0)
                        })
                        .await
                        .ok()
                        .flatten(),
                        Err(_) => None,
                    };
                    (url, decoded)
                },
                |(u, d)| Message::CoverLoaded(u, d),
            ));
        }
        Task::batch(tasks)
    }

    fn load_track_task(&mut self, track: VideoItem) -> Task<Message> {
        self.status_msg = "缓冲中…".to_string();
        self.current_liked = false;
        self.current_favoured = false;
        self.comments.clear();
        self.reply_target = None;

        if self.player.video_mode {
            let _ = self.player.disable_video_mode();
        }

        let client = self.client.clone();
        Task::perform(
            async move {
                let detail = client.fetch_video_detail(&track.bvid).await?;
                let cid = if track.cid != 0 {
                    track.cid
                } else {
                    detail.pages.first().map(|p| p.cid).unwrap_or(0)
                };
                if cid == 0 {
                    return Err("无法解析 cid".to_string());
                }
                let streams = client.fetch_dash_streams(&detail.bvid, cid).await?;
                let mut resolved_track = track;
                resolved_track.aid = detail.aid;
                resolved_track.cid = cid;
                if resolved_track.duration_secs == 0 {
                    resolved_track.duration_secs = detail.duration;
                }
                if resolved_track.cover.is_empty() {
                    resolved_track.cover = detail.cover.clone();
                }
                if resolved_track.author_mid == 0 {
                    resolved_track.author_mid = detail.author_mid;
                }
                Ok((resolved_track, detail, streams))
            },
            |res: Result<(VideoItem, VideoDetail, StreamUrls), String>| match res {
                Ok((track, detail, streams)) => Message::VideoDetailAndStreamLoaded {
                    track,
                    detail,
                    streams,
                },
                Err(e) => Message::PlaybackLoadError(e),
            },
        )
    }

    fn report_current_history_task(&self) -> Task<Message> {
        if let Some(track) = self.player.current_track().cloned() {
            let pos = self.player.position as u64;
            let client = self.client.clone();
            return Task::perform(
                async move {
                    client.report_history(track.aid, track.cid, pos).await;
                },
                |_| Message::Noop,
            );
        }
        Task::none()
    }

    fn trigger_next_track(&mut self, user_forced: bool) -> Task<Message> {
        if let Some(idx) = self.player.next_index(user_forced) {
            self.player.current_index = Some(idx);
            if let Some(track) = self.player.queue.get(idx).cloned() {
                return self.load_track_task(track);
            }
        } else if self.player.loop_mode == LoopMode::AutoRelated {
            if let Some(cur) = self.player.current_track().cloned() {
                let client = self.client.clone();
                self.status_msg = "匹配下一首…".to_string();
                return Task::perform(
                    async move { client.fetch_related(&cur.bvid).await },
                    Message::RelatedLoadedForAutoPlay,
                );
            }
        }
        Task::none()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Noop | Message::MotionTick => Task::none(),

            Message::AnimTick => {
                self.anim_phase = (self.anim_phase + 0.065) % (std::f32::consts::TAU * 10.0);
                Task::none()
            }

            Message::SetThemePref(pref) => {
                self.theme_pref = pref;
                self.light_mode = Self::resolve_light_mode(pref);
                self.theme_pill_anim.animate_to(pref.index() as f32, 170.0);
                apply_window_glass_frame(self.main_hwnd, self.light_mode);
                self.persist_appearance()
            }

            Message::ToggleTheme => {
                let next = if self.light_mode {
                    ThemePref::Dark
                } else {
                    ThemePref::Light
                };
                self.update(Message::SetThemePref(next))
            }

            Message::SetGlassTier(tier) => {
                self.glass_tier = tier;
                self.glass_pill_anim.animate_to(tier.index() as f32, 170.0);
                self.persist_appearance()
            }

            Message::SelectNavIndex(idx) => {
                let tab = match idx {
                    0 => NavTab::Recommend,
                    1 => NavTab::Favorites,
                    2 => NavTab::WatchLater,
                    3 => NavTab::History,
                    4 => NavTab::NowPlaying,
                    _ => NavTab::Queue,
                };
                self.update(Message::SelectTab(tab))
            }

            Message::WindowHandleResolved(id, hwnd) => {
                if let Some(wid) = id {
                    self.window_id = Some(wid);
                }
                if let Some(h) = hwnd {
                    self.main_hwnd = h;
                    if self.ime.is_none() {
                        self.ime = ImeBridge::attach(h);
                    }
                    apply_window_glass_frame(h, self.light_mode);
                }
                Task::none()
            }

            Message::ScaleFactorResolved(sf) => {
                if sf > 0.5 {
                    self.scale_factor = sf;
                    if let Some(ime) = &self.ime {
                        ime.set_candidate_pos((180.0 * sf) as i32, (42.0 * sf) as i32);
                    }
                }
                Task::none()
            }

            Message::WindowEvent(ev) => {
                match ev {
                    Event::Window(wev) => match wev {
                        iced::window::Event::Resized(size) => {
                            self.window_size = size;
                            if self.player.video_mode && self.active_tab == NavTab::NowPlaying {
                                let (x, y, w, h) = self.video_stage_physical_rect();
                                self.player.update_video_bounds(x, y, w, h, true);
                            }
                        }
                        iced::window::Event::Opened { size, .. } => {
                            self.window_size = size;
                        }
                        _ => {}
                    },
                    Event::Mouse(mev) => match mev {
                        iced::mouse::Event::CursorMoved { position } => {
                            self.last_cursor = position;
                        }
                        iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left) => {
                            let s = self.scale_factor.max(1.0);
                            if self.last_cursor.y <= 46.0
                                && self.last_cursor.x >= 110.0
                                && self.last_cursor.x <= 420.0
                            {
                                self.focused_input = FocusedInput::Search;
                                if let Some(ime) = &self.ime {
                                    ime.set_candidate_pos((180.0 * s) as i32, (42.0 * s) as i32);
                                }
                            } else if self.active_tab == NavTab::NowPlaying
                                && !self.settings_open
                                && self.last_cursor.y >= 150.0
                                && self.last_cursor.y <= self.window_size.height - 65.0
                            {
                                self.focused_input = FocusedInput::Comment;
                                if let Some(ime) = &self.ime {
                                    ime.set_candidate_pos(
                                        (40.0 * s) as i32,
                                        (self.last_cursor.y * s) as i32,
                                    );
                                }
                            } else {
                                self.focused_input = FocusedInput::None;
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
                Task::none()
            }

            Message::DragWindow => {
                if let Some(id) = self.window_id {
                    iced::window::drag(id)
                } else {
                    Task::none()
                }
            }

            Message::MinimizeWindow => {
                if let Some(id) = self.window_id {
                    iced::window::minimize(id, true)
                } else {
                    Task::none()
                }
            }

            Message::CloseRequested(id) => {
                self.window_id = Some(id);
                self.update(Message::MinimizeToTray)
            }

            Message::MinimizeToTray => {
                self.settings_open = false;
                if self.player.video_mode {
                    let _ = self.player.disable_video_mode();
                }
                self.covers.clear();
                self.in_flight_covers.clear();
                self.is_hidden_to_tray = true;
                trim_working_set();
                self.mem_stats = current_memory_stats();

                if let Some(id) = self.window_id {
                    iced::window::change_mode(id, iced::window::Mode::Hidden)
                } else {
                    iced::window::get_latest().then(|id| {
                        id.map(|i| iced::window::change_mode(i, iced::window::Mode::Hidden))
                            .unwrap_or_else(Task::none)
                    })
                }
            }

            Message::ShowFromTray => {
                self.is_hidden_to_tray = false;
                self.content_enter_y.trigger_from(9.0, 0.0, 190.0);
                if self.theme_pref == ThemePref::Auto {
                    let next_light = detect_windows_light_mode();
                    if next_light != self.light_mode {
                        self.light_mode = next_light;
                    }
                }
                apply_window_glass_frame(self.main_hwnd, self.light_mode);
                let show_task = if let Some(id) = self.window_id {
                    Task::batch(vec![
                        iced::window::change_mode(id, iced::window::Mode::Windowed),
                        iced::window::minimize(id, false),
                        iced::window::gain_focus(id),
                    ])
                } else {
                    Task::none()
                };
                let visible_list = match self.active_tab {
                    NavTab::Recommend => self.recommend_list.clone(),
                    NavTab::Search => self.search_list.clone(),
                    NavTab::Favorites => self.fav_list.clone(),
                    NavTab::WatchLater => self.watch_later_list.clone(),
                    NavTab::History => self.history_list.clone(),
                    NavTab::AuthorSpace => self.author_videos.clone(),
                    _ => Vec::new(),
                };
                let mut tasks = vec![show_task, self.schedule_covers_for(&visible_list)];
                if let Some(cur) = self.player.current_track().cloned() {
                    tasks.push(self.schedule_covers_for(&[cur]));
                }
                Task::batch(tasks)
            }

            Message::QuitApp => {
                self.player.teardown_video_host();
                // Drop TrayController immediately so Shell_NotifyIcon(NIM_DELETE) cleans the tray icon cleanly
                self.tray = None;
                let vol = self.player.volume;
                let tp = self.theme_pref;
                let gt = self.glass_tier;
                let client = self.client.clone();
                if let Ok(mut s) = client.session.try_write() {
                    s.volume = vol;
                    s.theme_pref = tp;
                    s.glass_tier = gt;
                    s.save();
                }
                iced::exit()
            }

            Message::Tick => {
                let mut tasks = Vec::new();

                // Single-instance wake: if user clicked the Desktop/Start shortcut while already running, restore!
                if poll_wake_signal() {
                    tasks.push(self.update(Message::ShowFromTray));
                }

                // 0. Deliver committed Chinese IME text straight into active search / comment input
                if let Some(ime) = &self.ime {
                    let commits = ime.poll_commits();
                    if !commits.is_empty() {
                        let combined: String = commits.into_iter().collect();
                        match self.focused_input {
                            FocusedInput::Comment => {
                                self.comment_input.push_str(&combined);
                                tasks.push(text_input::move_cursor_to_end(
                                    self.comment_input_id.clone(),
                                ));
                            }
                            FocusedInput::Search => {
                                self.search_query.push_str(&combined);
                                tasks.push(text_input::move_cursor_to_end(
                                    self.search_input_id.clone(),
                                ));
                            }
                            FocusedInput::None => {
                                if self.active_tab == NavTab::NowPlaying {
                                    self.comment_input.push_str(&combined);
                                    tasks.push(text_input::move_cursor_to_end(
                                        self.comment_input_id.clone(),
                                    ));
                                } else {
                                    self.search_query.push_str(&combined);
                                    tasks.push(text_input::focus(self.search_input_id.clone()));
                                    tasks.push(text_input::move_cursor_to_end(
                                        self.search_input_id.clone(),
                                    ));
                                }
                            }
                        }
                    }
                }

                let eof = self.player.tick();
                if eof {
                    tasks.push(self.report_current_history_task());
                    tasks.push(self.trigger_next_track(false));
                }

                let snap = self.popup_snapshot();
                let tray_actions = self
                    .tray
                    .as_ref()
                    .map(|t| t.poll_actions(&snap))
                    .unwrap_or_default();
                for act in tray_actions {
                    match act {
                        TrayAction::ShowWindow => tasks.push(self.update(Message::ShowFromTray)),
                        TrayAction::TogglePlay => {
                            tasks.push(self.update(Message::TogglePlayPause))
                        }
                        TrayAction::NextTrack => tasks.push(self.update(Message::NextTrack)),
                        TrayAction::PrevTrack => tasks.push(self.update(Message::PrevTrack)),
                        TrayAction::ToggleTheme => tasks.push(self.update(Message::ToggleTheme)),
                        TrayAction::Quit => return self.update(Message::QuitApp),
                    }
                }

                let smtc_events = self
                    .smtc
                    .as_ref()
                    .map(|s| s.poll_events())
                    .unwrap_or_default();
                for ev in smtc_events {
                    match ev {
                        SmtcEvent::Play => {
                            self.player.set_playing(true);
                            if let Some(smtc) = &self.smtc {
                                smtc.set_playing(true);
                            }
                        }
                        SmtcEvent::Pause => {
                            self.player.set_playing(false);
                            if let Some(smtc) = &self.smtc {
                                smtc.set_playing(false);
                            }
                        }
                        SmtcEvent::Next => tasks.push(self.update(Message::NextTrack)),
                        SmtcEvent::Previous => tasks.push(self.update(Message::PrevTrack)),
                    }
                }

                if self.player.is_playing
                    && self.last_history_report.elapsed() >= Duration::from_secs(15)
                {
                    self.last_history_report = Instant::now();
                    tasks.push(self.report_current_history_task());
                }

                if self.last_mem_check.elapsed() >= Duration::from_secs(2) {
                    self.last_mem_check = Instant::now();
                    self.mem_stats = current_memory_stats();
                }

                if self.active_tab == NavTab::Login
                    && self.qr_key.is_some()
                    && self.last_qr_poll.elapsed() >= Duration::from_secs(2)
                {
                    self.last_qr_poll = Instant::now();
                    if let Some(key) = self.qr_key.clone() {
                        let client = self.client.clone();
                        tasks.push(Task::perform(
                            async move { client.poll_qr(&key).await },
                            Message::QrPolled,
                        ));
                    }
                }

                Task::batch(tasks)
            }

            Message::ToggleSettingsPopover => {
                self.settings_open = !self.settings_open;
                self.content_enter_y.trigger_from(9.0, 0.0, 190.0);
                Task::none()
            }

            Message::SelectTab(tab) => {
                let changed = self.active_tab != tab || self.settings_open;
                self.settings_open = false;
                if let Some(idx) = Self::nav_tab_to_seg_index(tab) {
                    self.nav_pill_anim.animate_to(idx as f32, 170.0);
                }
                if changed {
                    self.content_enter_y.trigger_from(9.0, 0.0, 190.0);
                }
                if self.active_tab == NavTab::NowPlaying
                    && tab != NavTab::NowPlaying
                    && self.player.video_mode
                {
                    let _ = self.player.disable_video_mode();
                    self.status_msg = "纯音频".to_string();
                }

                self.active_tab = tab;
                match tab {
                    NavTab::Recommend => {
                        if self.recommend_list.is_empty() {
                            self.update(Message::RefreshRecommend)
                        } else {
                            let list = self.recommend_list.clone();
                            self.schedule_covers_for(&list)
                        }
                    }
                    NavTab::Favorites => {
                        if let Some(u) = &self.user {
                            let mid = u.mid;
                            let client = self.client.clone();
                            self.is_loading = true;
                            Task::perform(
                                async move { client.fetch_fav_folders(mid).await },
                                Message::FavFoldersLoaded,
                            )
                        } else {
                            self.status_msg = "请先登录".to_string();
                            Task::none()
                        }
                    }
                    NavTab::WatchLater => {
                        let client = self.client.clone();
                        self.is_loading = true;
                        Task::perform(
                            async move { client.fetch_watch_later().await },
                            Message::WatchLaterLoaded,
                        )
                    }
                    NavTab::History => {
                        let client = self.client.clone();
                        self.is_loading = true;
                        Task::perform(
                            async move { client.fetch_history().await },
                            Message::HistoryLoaded,
                        )
                    }
                    NavTab::Login => self.update(Message::StartQrLogin),
                    _ => Task::none(),
                }
            }

            Message::UserLoaded(res) => {
                match res {
                    Ok(Some(u)) => {
                        let mid = u.mid;
                        let face_url = normalize_cover_url(&u.face, 96, 96);
                        self.user = Some(u);
                        let c1 = self.client.clone();
                        let mut batch = vec![Task::perform(
                            async move { c1.fetch_fav_folders(mid).await },
                            Message::FavFoldersLoaded,
                        )];
                        if !face_url.is_empty() {
                            let c2 = self.client.clone();
                            batch.push(Task::perform(
                                async move {
                                    let bytes = c2.fetch_bytes(&face_url).await.ok()?;
                                    decode_circular_avatar(&bytes, 72)
                                },
                                Message::UserAvatarLoaded,
                            ));
                        }
                        return Task::batch(batch);
                    }
                    Ok(None) => {
                        self.user = None;
                        self.user_avatar = None;
                    }
                    Err(e) => self.status_msg = e,
                }
                Task::none()
            }

            Message::StartQrLogin => {
                self.qr_key = None;
                self.qr_handle = None;
                self.qr_status = "正在生成二维码…".to_string();
                let client = self.client.clone();
                Task::perform(
                    async move { client.generate_qr().await },
                    Message::QrGenerated,
                )
            }

            Message::QrGenerated(res) => {
                match res {
                    Ok(info) => {
                        self.qr_handle = render_qr_handle(&info.url);
                        self.qr_key = Some(info.qrcode_key);
                        self.qr_status = "使用手机 B站 App 扫码登录".to_string();
                        self.last_qr_poll = Instant::now();
                    }
                    Err(e) => self.qr_status = e,
                }
                Task::none()
            }

            Message::QrPolled(status) => match status {
                QrPollStatus::WaitingScan => {
                    self.qr_status = "等待扫码…".to_string();
                    Task::none()
                }
                QrPollStatus::ScannedWaitingConfirm => {
                    self.qr_status = "已扫码，请在手机确认".to_string();
                    Task::none()
                }
                QrPollStatus::Expired => {
                    self.qr_key = None;
                    self.qr_status = "二维码已过期".to_string();
                    Task::none()
                }
                QrPollStatus::Confirmed { .. } => {
                    self.qr_key = None;
                    self.qr_handle = None;
                    self.active_tab = NavTab::Recommend;
                    let c1 = self.client.clone();
                    let c2 = self.client.clone();
                    Task::batch(vec![
                        Task::perform(async move { c1.fetch_nav_user().await }, Message::UserLoaded),
                        Task::perform(
                            async move { c2.fetch_recommend(1).await },
                            Message::RecommendLoaded,
                        ),
                    ])
                }
                QrPollStatus::Error(e) => {
                    self.qr_status = e;
                    Task::none()
                }
            },

            Message::Logout => {
                self.user = None;
                self.user_avatar = None;
                self.settings_open = false;
                self.fav_folders.clear();
                self.fav_list.clear();
                self.status_msg = "已退出".to_string();
                let client = self.client.clone();
                Task::perform(async move { client.logout().await }, |_| Message::Noop)
            }

            Message::RefreshRecommend => {
                self.recommend_idx = self.recommend_idx.wrapping_add(1).max(1);
                let idx = self.recommend_idx;
                let client = self.client.clone();
                self.is_loading = true;
                Task::perform(
                    async move { client.fetch_recommend(idx).await },
                    Message::RecommendLoaded,
                )
            }

            Message::RecommendLoaded(res) => {
                self.is_loading = false;
                match res {
                    Ok(list) => {
                        let t = self.schedule_covers_for(&list);
                        self.recommend_list = list;
                        t
                    }
                    Err(e) => {
                        self.status_msg = e;
                        Task::none()
                    }
                }
            }

            Message::SearchInputChanged(val) => {
                self.search_query = val;
                Task::none()
            }

            Message::SubmitSearch => {
                let q = self.search_query.trim().to_string();
                if q.is_empty() {
                    return Task::none();
                }
                if self.active_tab == NavTab::NowPlaying && self.player.video_mode {
                    let _ = self.player.disable_video_mode();
                }
                self.settings_open = false;
                self.active_tab = NavTab::Search;
                self.is_loading = true;
                let client = self.client.clone();
                Task::perform(
                    async move { client.search_videos(&q, 1).await },
                    Message::SearchLoaded,
                )
            }

            Message::SearchLoaded(res) => {
                self.is_loading = false;
                match res {
                    Ok(list) => {
                        let t = self.schedule_covers_for(&list);
                        self.search_list = list;
                        t
                    }
                    Err(e) => {
                        self.status_msg = e;
                        Task::none()
                    }
                }
            }

            Message::FavFoldersLoaded(res) => {
                self.is_loading = false;
                if let Ok(folders) = res {
                    let first_id = self
                        .selected_fav_folder
                        .filter(|id| folders.iter().any(|f| f.id == *id))
                        .or_else(|| folders.first().map(|f| f.id));
                    self.fav_folders = folders;
                    if let Some(fid) = first_id {
                        self.selected_fav_folder = Some(fid);
                        if self.active_tab == NavTab::Favorites {
                            return self.update(Message::SelectFavFolder(fid));
                        }
                    }
                }
                Task::none()
            }

            Message::SelectFavFolder(fid) => {
                self.selected_fav_folder = Some(fid);
                self.is_loading = true;
                let client = self.client.clone();
                Task::perform(
                    async move { client.fetch_fav_videos(fid, 1).await },
                    Message::FavVideosLoaded,
                )
            }

            Message::FavVideosLoaded(res) => {
                self.is_loading = false;
                match res {
                    Ok(list) => {
                        let t = self.schedule_covers_for(&list);
                        self.fav_list = list;
                        t
                    }
                    Err(e) => {
                        self.status_msg = e;
                        Task::none()
                    }
                }
            }

            Message::WatchLaterLoaded(res) => {
                self.is_loading = false;
                match res {
                    Ok(list) => {
                        let t = self.schedule_covers_for(&list);
                        self.watch_later_list = list;
                        t
                    }
                    Err(e) => {
                        self.status_msg = e;
                        Task::none()
                    }
                }
            }

            Message::HistoryLoaded(res) => {
                self.is_loading = false;
                match res {
                    Ok(list) => {
                        let t = self.schedule_covers_for(&list);
                        self.history_list = list;
                        t
                    }
                    Err(e) => {
                        self.status_msg = e;
                        Task::none()
                    }
                }
            }

            Message::OpenAuthorSpace { mid, name } => {
                if mid == 0 && name.trim().is_empty() {
                    return Task::none();
                }
                if self.active_tab == NavTab::NowPlaying && self.player.video_mode {
                    let _ = self.player.disable_video_mode();
                }
                if self.active_tab != NavTab::AuthorSpace {
                    self.prev_tab = self.active_tab;
                }
                self.settings_open = false;
                self.active_tab = NavTab::AuthorSpace;
                self.content_enter_y.trigger_from(9.0, 0.0, 190.0);
                self.author_mid = mid;
                self.author_name = name.clone();
                self.author_profile = None;
                self.author_avatar = None;
                self.author_sort = AuthorSort::Pubdate;
                self.author_page = 1;
                self.author_total = 0;
                self.author_has_more = false;
                self.author_videos.clear();
                self.is_loading = true;
                let client = self.client.clone();
                Task::perform(
                    async move {
                        client
                            .fetch_author_space(mid, &name, 1, AuthorSort::Pubdate)
                            .await
                    },
                    Message::AuthorSpaceLoaded,
                )
            }

            Message::SwitchAuthorSort(sort) => {
                if self.author_sort == sort {
                    return Task::none();
                }
                self.author_sort = sort;
                self.author_page = 1;
                self.author_has_more = false;
                self.author_videos.clear();
                self.is_loading = true;
                let mid = self.author_mid;
                let name = self.author_name.clone();
                let client = self.client.clone();
                Task::perform(
                    async move { client.fetch_author_space(mid, &name, 1, sort).await },
                    Message::AuthorSpaceLoaded,
                )
            }

            Message::LoadMoreAuthorVideos => {
                if self.is_loading || !self.author_has_more {
                    return Task::none();
                }
                let next_page = self.author_page + 1;
                self.is_loading = true;
                let mid = self.author_mid;
                let name = self.author_name.clone();
                let sort = self.author_sort;
                let client = self.client.clone();
                Task::perform(
                    async move {
                        client
                            .fetch_author_space(mid, &name, next_page, sort)
                            .await
                    },
                    Message::AuthorSpaceLoaded,
                )
            }

            Message::AuthorSpaceLoaded(res) => {
                self.is_loading = false;
                match res {
                    Ok(sp) => {
                        let mut avatar_task = Task::none();
                        if let Some(prof) = sp.profile {
                            if !prof.name.is_empty() {
                                self.author_name = prof.name.clone();
                            }
                            let face_url = normalize_cover_url(&prof.face, 96, 96);
                            let mid = prof.mid;
                            if !face_url.is_empty() {
                                let c = self.client.clone();
                                avatar_task = Task::perform(
                                    async move {
                                        let bytes = c.fetch_bytes(&face_url).await.ok()?;
                                        decode_circular_avatar(&bytes, 96)
                                    },
                                    move |decoded| Message::AuthorAvatarLoaded(mid, decoded),
                                );
                            }
                            self.author_profile = Some(prof);
                        }
                        self.author_page = sp.page;
                        self.author_total = sp.total_count.max(sp.videos.len() as u64);
                        self.author_has_more = sp.has_more;
                        let t = self.schedule_covers_for(&sp.videos);
                        if sp.page <= 1 {
                            self.author_videos = sp.videos;
                        } else {
                            for v in sp.videos {
                                if !self.author_videos.iter().any(|x| x.bvid == v.bvid) {
                                    self.author_videos.push(v);
                                }
                            }
                        }
                        Task::batch(vec![t, avatar_task])
                    }
                    Err(e) => {
                        self.status_msg = e;
                        Task::none()
                    }
                }
            }

            Message::CloseAuthorSpace => {
                let target = if self.prev_tab == NavTab::AuthorSpace {
                    NavTab::Recommend
                } else {
                    self.prev_tab
                };
                self.update(Message::SelectTab(target))
            }

            Message::PlayFromList(list, index) => {
                self.player.set_queue_and_select(list, index);
                if let Some(track) = self.player.current_track().cloned() {
                    self.load_track_task(track)
                } else {
                    Task::none()
                }
            }

            Message::PlayQueueIndex(idx) => {
                if idx < self.player.queue.len() {
                    self.player.current_index = Some(idx);
                    if let Some(track) = self.player.queue.get(idx).cloned() {
                        return self.load_track_task(track);
                    }
                }
                Task::none()
            }

            Message::RemoveQueueIndex(idx) => {
                if idx < self.player.queue.len() {
                    self.player.queue.remove(idx);
                    if let Some(cur) = self.player.current_index {
                        if self.player.queue.is_empty() {
                            self.player.current_index = None;
                        } else if idx < cur {
                            self.player.current_index = Some(cur - 1);
                        } else if idx == cur {
                            self.player.current_index = Some(cur.min(self.player.queue.len() - 1));
                        }
                    }
                }
                Task::none()
            }

            Message::ClearQueue => {
                self.player.queue.clear();
                self.player.current_index = None;
                Task::none()
            }

            Message::VideoDetailAndStreamLoaded {
                track,
                detail,
                streams,
            } => {
                if let Some(idx) = self.player.current_index {
                    if let Some(slot) = self.player.queue.get_mut(idx) {
                        *slot = track.clone();
                    }
                }
                let bitrate = streams.audio_bitrate_kbps;
                match self.player.start_audio_only(streams, 0.0) {
                    Ok(()) => {
                        self.status_msg = format!("纯音频 {bitrate}k");
                        if let Some(smtc) = &self.smtc {
                            smtc.update_metadata(&track.display_title(), &track.author, true);
                        }
                    }
                    Err(e) => self.status_msg = e,
                }

                let aid = detail.aid;
                let cid = track.cid;
                let bvid = detail.bvid.clone();
                let sort = self.comment_sort;
                self.current_detail = Some(detail);
                self.last_history_report = Instant::now();

                let c1 = self.client.clone();
                let c2 = self.client.clone();
                let c3 = self.client.clone();
                let cover_task = self.schedule_covers_for(&[track]);

                Task::batch(vec![
                    cover_task,
                    Task::perform(
                        async move { c1.fetch_comments(aid, sort).await },
                        Message::CommentsLoaded,
                    ),
                    Task::perform(
                        async move { c2.fetch_interaction_status(&bvid, aid).await },
                        |(l, f)| Message::InteractionStatusLoaded(l, f),
                    ),
                    Task::perform(
                        async move {
                            c3.report_history(aid, cid, 0).await;
                        },
                        |_| Message::Noop,
                    ),
                ])
            }

            Message::PlaybackLoadError(e) => {
                self.status_msg = e;
                Task::none()
            }

            Message::SelectPage(page_idx) => {
                if let Some(detail) = self.current_detail.clone() {
                    if let Some(p) = detail.pages.get(page_idx) {
                        let item = VideoItem {
                            bvid: detail.bvid.clone(),
                            aid: detail.aid,
                            cid: p.cid,
                            title: detail.title.clone(),
                            author: detail.author.clone(),
                            author_mid: detail.author_mid,
                            cover: detail.cover.clone(),
                            duration_secs: p.duration,
                            play_count: 0,
                            part_title: Some(format!("P{} {}", p.page, p.part)),
                        };
                        return self.load_track_task(item);
                    }
                }
                Task::none()
            }

            Message::QueueAllPagesOrSeason => {
                if let Some(detail) = self.current_detail.clone() {
                    if detail.pages.len() > 1 {
                        let items: Vec<VideoItem> = detail
                            .pages
                            .iter()
                            .map(|p| VideoItem {
                                bvid: detail.bvid.clone(),
                                aid: detail.aid,
                                cid: p.cid,
                                title: detail.title.clone(),
                                author: detail.author.clone(),
                                author_mid: detail.author_mid,
                                cover: detail.cover.clone(),
                                duration_secs: p.duration,
                                play_count: 0,
                                part_title: Some(format!("P{} {}", p.page, p.part)),
                            })
                            .collect();
                        self.player.set_queue_and_select(items, 0);
                    } else if detail.season_episodes.len() > 1 {
                        let cur_bvid = detail.bvid.clone();
                        let idx = detail
                            .season_episodes
                            .iter()
                            .position(|e| e.bvid == cur_bvid)
                            .unwrap_or(0);
                        self.player
                            .set_queue_and_select(detail.season_episodes.clone(), idx);
                    }
                }
                Task::none()
            }

            Message::TogglePlayPause => {
                self.player.toggle_pause();
                if let Some(smtc) = &self.smtc {
                    smtc.set_playing(self.player.is_playing);
                }
                self.report_current_history_task()
            }

            Message::NextTrack => self.trigger_next_track(true),

            Message::PrevTrack => {
                if let Some(idx) = self.player.prev_index() {
                    self.player.current_index = Some(idx);
                    if let Some(track) = self.player.queue.get(idx).cloned() {
                        return self.load_track_task(track);
                    }
                }
                Task::none()
            }

            Message::CycleLoopMode => {
                self.player.loop_mode = self.player.loop_mode.next();
                self.status_msg = self.player.loop_mode.label().to_string();
                Task::none()
            }

            Message::SeekChanged(val) => {
                self.seeking_value = Some(val);
                Task::none()
            }

            Message::SeekRelease => {
                if let Some(val) = self.seeking_value.take() {
                    self.player.seek(val);
                }
                Task::none()
            }

            Message::VolumeChanged(v) => {
                self.player.set_volume(v);
                Task::none()
            }

            Message::ToggleVideoMode => {
                if self.player.video_mode {
                    if self.player.disable_video_mode().is_ok() {
                        self.status_msg = "纯音频".to_string();
                        self.mem_stats = current_memory_stats();
                    }
                } else if self.main_hwnd != 0 {
                    self.active_tab = NavTab::NowPlaying;
                    let (x, y, w, h) = self.video_stage_physical_rect();
                    if let Err(e) = self.player.enable_video_mode(self.main_hwnd, x, y, w, h) {
                        self.status_msg = e;
                    } else {
                        self.status_msg = "画面中".to_string();
                    }
                }
                Task::none()
            }

            Message::RelatedLoadedForAutoPlay(res) => {
                if let Ok(list) = res {
                    let next = list.into_iter().find(|cand| {
                        !self
                            .player
                            .queue
                            .iter()
                            .rev()
                            .take(6)
                            .any(|q| q.bvid == cand.bvid)
                    });
                    if let Some(item) = next {
                        self.player.queue.push(item.clone());
                        self.player.current_index = Some(self.player.queue.len() - 1);
                        return self.load_track_task(item);
                    }
                }
                Task::none()
            }

            Message::InteractionStatusLoaded(liked, favoured) => {
                self.current_liked = liked;
                self.current_favoured = favoured;
                Task::none()
            }

            Message::ToggleLike => {
                if let Some(detail) = &self.current_detail {
                    let bvid = detail.bvid.clone();
                    let next = !self.current_liked;
                    let client = self.client.clone();
                    return Task::perform(
                        async move { client.set_like(&bvid, next).await.map(|_| next) },
                        Message::LikeDone,
                    );
                }
                Task::none()
            }

            Message::LikeDone(res) => {
                if let Ok(liked) = res {
                    self.current_liked = liked;
                }
                Task::none()
            }

            Message::ToggleFavorite => {
                let Some(detail) = &self.current_detail else {
                    return Task::none();
                };
                let Some(fid) = self
                    .selected_fav_folder
                    .or_else(|| self.fav_folders.first().map(|f| f.id))
                else {
                    return Task::none();
                };
                let aid = detail.aid;
                let add = !self.current_favoured;
                let client = self.client.clone();
                Task::perform(
                    async move { client.set_favorite(aid, fid, add).await.map(|_| add) },
                    Message::FavoriteDone,
                )
            }

            Message::FavoriteDone(res) => {
                if let Ok(fav) = res {
                    self.current_favoured = fav;
                }
                Task::none()
            }

            Message::SwitchCommentSort(sort) => {
                self.comment_sort = sort;
                if let Some(detail) = &self.current_detail {
                    let aid = detail.aid;
                    let client = self.client.clone();
                    return Task::perform(
                        async move { client.fetch_comments(aid, sort).await },
                        Message::CommentsLoaded,
                    );
                }
                Task::none()
            }

            Message::CommentsLoaded(res) => {
                if let Ok(list) = res {
                    self.comments = list;
                }
                Task::none()
            }

            Message::CommentInputChanged(val) => {
                self.comment_input = val;
                Task::none()
            }

            Message::SetReplyTarget(target) => {
                if target.is_some() {
                    self.focused_input = FocusedInput::Comment;
                }
                self.reply_target = target;
                Task::none()
            }

            Message::SubmitComment => {
                let Some(detail) = &self.current_detail else {
                    return Task::none();
                };
                let aid = detail.aid;
                let msg = self.comment_input.clone();
                let rpid = self.reply_target.as_ref().map(|(id, _)| *id);
                let client = self.client.clone();
                Task::perform(
                    async move { client.post_comment(aid, &msg, rpid).await },
                    Message::CommentPosted,
                )
            }

            Message::CommentPosted(res) => match res {
                Ok(()) => {
                    self.comment_input.clear();
                    self.reply_target = None;
                    self.update(Message::SwitchCommentSort(CommentSort::Latest))
                }
                Err(e) => {
                    self.status_msg = e;
                    Task::none()
                }
            },

            Message::CoverLoaded(url, decoded) => {
                if url.is_empty() {
                    return Task::none();
                }
                self.in_flight_covers.remove(&url);
                if !self.is_hidden_to_tray {
                    if let Some((w, h, rgba)) = decoded {
                        self.covers.insert(url, image::Handle::from_rgba(w, h, rgba));
                    }
                }
                Task::none()
            }

            Message::UserAvatarLoaded(decoded) => {
                if let Some((w, h, rgba)) = decoded {
                    self.user_avatar = Some(image::Handle::from_rgba(w, h, rgba));
                }
                Task::none()
            }

            Message::AuthorAvatarLoaded(mid, decoded) => {
                if self.author_mid == mid {
                    if let Some((w, h, rgba)) = decoded {
                        self.author_avatar = Some(image::Handle::from_rgba(w, h, rgba));
                    }
                }
                Task::none()
            }
        }
    }

    // ========================================================================
    // Unified 65% Compact Liquid Glass Sheet (720 x 520, Zero Box-in-Box!)
    // ========================================================================
    fn view(&self) -> Element<'_, Message> {
        let p = Palette::for_mode(self.light_mode, self.glass_tier);

        let top_bar = self.view_top_bar(p);
        let nav_bar = self.view_nav_bar(p);
        let top_hairline = container(Space::with_height(Length::Fixed(1.0)))
            .width(Length::Fill)
            .style(hairline_style(p.light));

        let body: Element<'_, Message> = if self.settings_open {
            self.view_settings_sheet(p)
        } else {
            self.view_content(p)
        };

        let enter_offset = self.content_enter_y.value();
        let content_wrap = container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                top: 8.0 + enter_offset,
                right: 14.0,
                bottom: 6.0,
                left: 14.0,
            });

        let bot_hairline = container(Space::with_height(Length::Fixed(1.0)))
            .width(Length::Fill)
            .style(hairline_style(p.light));
        let player_bar = self.view_compact_player(p);

        // Top 36px optical sheen layered UNDER interactive UI (zero click interception!).
        // Base of iced::widget::Stack must Fill height so main_col gets full window bounds!
        let sheen_layer = column![
            container(Space::with_height(Length::Fixed(36.0)))
                .width(Length::Fill)
                .height(Length::Fixed(36.0))
                .style(top_sheen_style(p.light))
        ]
        .width(Length::Fill)
        .height(Length::Fill);

        let main_col = column![
            top_bar,
            nav_bar,
            top_hairline,
            content_wrap,
            bot_hairline,
            player_bar,
        ]
        .width(Length::Fill)
        .height(Length::Fill);

        container(stack![sheen_layer, main_col])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(unified_glass_sheet(p.light, p.tier))
            .into()
    }

    fn view_top_bar(&self, p: Palette) -> Element<'_, Message> {
        let status_dot_col = if self.player.is_playing {
            p.status_teal
        } else {
            p.ink_tertiary
        };
        let status_txt = if self.player.is_playing {
            "播放中"
        } else {
            &self.status_msg
        };

        let brand_row = if let Some(handle) = &self.app_icon_handle {
            row![
                image(handle.clone())
                    .width(Length::Fixed(20.0))
                    .height(Length::Fixed(20.0))
                    .content_fit(iced::ContentFit::Contain),
                text("mini bilbil")
                    .font(editorial_latin_serif())
                    .size(16.0)
                    .color(p.ink_primary),
                container(Space::new(6.0, 6.0)).style(move |_| container::Style {
                    background: Some(iced::Background::Color(status_dot_col)),
                    border: iced::Border {
                        radius: 999.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                text(status_txt).size(11.5).color(p.ink_secondary),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
        } else {
            row![
                text("mini bilbil")
                    .font(editorial_latin_serif())
                    .size(16.0)
                    .color(p.ink_primary),
                container(Space::new(6.0, 6.0)).style(move |_| container::Style {
                    background: Some(iced::Background::Color(status_dot_col)),
                    border: iced::Border {
                        radius: 999.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                text(status_txt).size(11.5).color(p.ink_secondary),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
        };
        let brand = mouse_area(brand_row).on_press(Message::DragWindow);

        let search_capsule = container(
            row![
                icon(IconKind::Search, 13.5, p.ink_tertiary),
                text_input("搜索歌曲 / BV号…", &self.search_query)
                    .id(self.search_input_id.clone())
                    .on_input(Message::SearchInputChanged)
                    .on_submit(Message::SubmitSearch)
                    .size(12.5)
                    .padding([4, 3])
                    .style(borderless_search_input(p.light)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(220.0))
        .padding([2, 10])
        .style(search_shell_style(p.light));

        let drag_spacer = mouse_area(container(horizontal_space()).height(Length::Fixed(32.0)))
            .on_press(Message::DragWindow);

        // User avatar / settings trigger pill (real circular B站 avatar, fallback to coral initial)
        let user_btn: Element<'_, Message> = if let Some(u) = &self.user {
            let avatar_inner: Element<'_, Message> = if let Some(h) = &self.user_avatar {
                image(h.clone())
                    .width(Length::Fixed(24.0))
                    .height(Length::Fixed(24.0))
                    .into()
            } else {
                let initial = sanitize_display_text(&u.uname)
                    .chars()
                    .next()
                    .unwrap_or('B')
                    .to_string();
                container(text(initial).size(11).color(Color::WHITE))
                    .width(Length::Fixed(24.0))
                    .height(Length::Fixed(24.0))
                    .center_x(Length::Fixed(24.0))
                    .center_y(Length::Fixed(24.0))
                    .style(avatar_badge_style)
                    .into()
            };
            button(avatar_inner)
                .padding(2)
                .style(ghost_circle_btn(p.light, self.settings_open))
                .on_press(Message::ToggleSettingsPopover)
                .into()
        } else {
            button(text("登录").size(11.5).color(p.ink_primary))
                .padding([4, 10])
                .style(glass_capsule_btn(p.light, false))
                .on_press(Message::SelectTab(NavTab::Login))
                .into()
        };

        let controls = row![
            user_btn,
            button(icon(
                if p.light { IconKind::Moon } else { IconKind::Sun },
                14.0,
                p.ink_secondary,
            ))
            .padding(6)
            .style(ghost_circle_btn(p.light, false))
            .on_press(Message::ToggleTheme),
            button(icon(IconKind::Minimize, 13.0, p.ink_secondary))
                .padding(6)
                .style(ghost_circle_btn(p.light, false))
                .on_press(Message::MinimizeWindow),
            button(icon(IconKind::Close, 13.0, p.ink_secondary))
                .padding(6)
                .style(window_close_btn(p.light))
                .on_press(Message::MinimizeToTray),
        ]
        .spacing(3)
        .align_y(Alignment::Center);

        container(
            row![brand, Space::with_width(12), search_capsule, drag_spacer, controls]
                .spacing(6)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(44.0))
        .padding([6, 14])
        .into()
    }

    /// Compact macOS 27 Sliding Frosted Segmented Nav Bar (170ms CubicEase EaseOut!)
    fn view_nav_bar(&self, p: Palette) -> Element<'_, Message> {
        let labels = vec![
            "推荐".to_string(),
            "收藏".to_string(),
            "稍后再看".to_string(),
            "历史".to_string(),
            "正在播放".to_string(),
            format!("队列 {}", self.player.queue.len()),
        ];
        let sel_idx = if self.settings_open {
            usize::MAX
        } else {
            Self::nav_tab_to_seg_index(self.active_tab).unwrap_or(0)
        };

        let seg_track = sliding_segmented(
            &labels,
            sel_idx,
            self.nav_pill_anim.value(),
            66.0,
            28.0,
            12.0,
            p,
            Message::SelectNavIndex,
        );

        // Contextual right-side Over-Glass action pill (single clean button, zero clutter)
        let right_action: Element<'_, Message> = if self.settings_open {
            button(text("返回音乐").size(12).color(p.ink_primary))
                .padding([5, 11])
                .style(glass_capsule_btn(p.light, false))
                .on_press(Message::ToggleSettingsPopover)
                .into()
        } else {
            match self.active_tab {
                NavTab::Recommend => button(
                    row![
                        icon(IconKind::Refresh, 12.5, p.ink_primary),
                        text("换一批").size(12).color(p.ink_primary),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 11])
                .style(glass_capsule_btn(p.light, false))
                .on_press(Message::RefreshRecommend)
                .into(),
                NavTab::Favorites | NavTab::WatchLater | NavTab::History => {
                    let list = match self.active_tab {
                        NavTab::Favorites => &self.fav_list,
                        NavTab::WatchLater => &self.watch_later_list,
                        _ => &self.history_list,
                    };
                    button(
                        row![
                            icon(IconKind::Play, 11.0, Color::WHITE),
                            text("全部连播").size(12).color(Color::WHITE),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([5, 12])
                    .style(button_primary_coral())
                    .on_press_maybe(if list.is_empty() {
                        None
                    } else {
                        Some(Message::PlayFromList(list.clone(), 0))
                    })
                    .into()
                }
                NavTab::Queue => button(
                    row![
                        icon(IconKind::Trash, 12.5, p.ink_secondary),
                        text("清空").size(12).color(p.ink_secondary),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .style(glass_capsule_btn(p.light, false))
                .on_press(Message::ClearQueue)
                .into(),
                NavTab::AuthorSpace => button(text("← 返回").size(12).color(p.ink_primary))
                    .padding([5, 11])
                    .style(glass_capsule_btn(p.light, false))
                    .on_press(Message::CloseAuthorSpace)
                    .into(),
                _ => Space::with_width(0).into(),
            }
        };

        container(
            row![seg_track, horizontal_space(), right_action].align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(38.0))
        .padding([2, 14])
        .into()
    }

    /// Warm Editorial Settings Sheet (Claude Serif Display + Cream Card Controls)
    fn view_settings_sheet(&self, p: Palette) -> Element<'_, Message> {
        let theme_labels = vec!["自动".to_string(), "浅色".to_string(), "深色".to_string()];
        let appearance_seg = sliding_segmented(
            &theme_labels,
            self.theme_pref.index(),
            self.theme_pill_anim.value(),
            52.0,
            28.0,
            11.5,
            p,
            |i| Message::SetThemePref(ThemePref::from_index(i)),
        );

        let glass_labels = vec!["通透".to_string(), "标准".to_string(), "实纸".to_string()];
        let glass_seg = sliding_segmented(
            &glass_labels,
            self.glass_tier.index(),
            self.glass_pill_anim.value(),
            52.0,
            28.0,
            11.5,
            p,
            |i| Message::SetGlassTier(GlassTier::from_index(i)),
        );

        let user_line = if let Some(u) = &self.user {
            format!("{}  ·  UID {}", sanitize_display_text(&u.uname), u.mid)
        } else {
            "未登录 B站 账号".to_string()
        };

        let controls_card = container(
            column![
                row![
                    icon(IconKind::Sun, 15.0, p.ink_secondary),
                    text("外观主题").size(13.5).color(p.ink_primary),
                    horizontal_space(),
                    appearance_seg,
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                container(Space::with_height(Length::Fixed(1.0)))
                    .width(Length::Fill)
                    .style(hairline_style(p.light)),
                row![
                    icon(IconKind::WindowPanel, 15.0, p.ink_secondary),
                    text("画布质感").size(13.5).color(p.ink_primary),
                    horizontal_space(),
                    glass_seg,
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            ]
            .spacing(12),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(hero_glass_panel(p.light));

        let mut actions_col = column![button(
            row![
                icon(IconKind::Minimize, 14.0, p.ink_secondary),
                text("隐藏到系统托盘").size(13.5),
                horizontal_space(),
                text("后台纯音频播歌").size(11.5).color(p.ink_tertiary),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([9, 12])
        .style(popover_menu_btn(p.light, false))
        .on_press(Message::MinimizeToTray)]
        .spacing(4);

        if self.user.is_some() {
            actions_col = actions_col.push(
                button(
                    row![
                        icon(IconKind::Logout, 14.0, p.status_red),
                        text("退出当前 B站 账号").size(13.5),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([9, 12])
                .style(popover_menu_btn(p.light, true))
                .on_press(Message::Logout),
            );
        }

        actions_col = actions_col.push(
            button(
                row![
                    icon(IconKind::Power, 14.0, p.status_red),
                    text("彻底退出 mini bilbil").size(13.5),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([9, 12])
            .style(popover_menu_btn(p.light, true))
            .on_press(Message::QuitApp),
        );

        let sheet = column![
            row![
                column![
                    text("外观与账号")
                        .size(20.0)
                        .color(p.ink_primary),
                    row![
                        text(user_line).size(12).color(p.ink_secondary),
                        container(
                            text(format!("RAM {:.1} MB", self.mem_stats.private_mb))
                                .font(editorial_mono())
                                .size(11.0)
                                .color(p.ink_body),
                        )
                        .padding([2, 8])
                        .style(badge_pill_style(p.light, false)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(4),
                horizontal_space(),
            ],
            controls_card,
            container(actions_col)
                .padding([6, 6])
                .width(Length::Fill)
                .style(hero_glass_panel(p.light)),
        ]
        .spacing(12);

        container(sheet)
            .padding([6, 10])
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_content(&self, p: Palette) -> Element<'_, Message> {
        match self.active_tab {
            NavTab::Recommend => self.view_cover_grid(p, &self.recommend_list),
            NavTab::Search => self.view_cover_grid(p, &self.search_list),
            NavTab::Favorites => self.view_favorites(p),
            NavTab::WatchLater => self.view_cover_grid(p, &self.watch_later_list),
            NavTab::History => self.view_cover_grid(p, &self.history_list),
            NavTab::Queue => self.view_queue(p),
            NavTab::NowPlaying => self.view_now_playing(p),
            NavTab::AuthorSpace => self.view_author_space(p),
            NavTab::Login => self.view_login(p),
        }
    }

    fn view_favorites(&self, p: Palette) -> Element<'_, Message> {
        let mut seg_row = row![].spacing(4);
        for f in &self.fav_folders {
            let selected = self.selected_fav_folder == Some(f.id);
            seg_row = seg_row.push(
                button(text(format!("{} · {}", f.title, f.media_count)).size(11.5))
                    .padding([4, 10])
                    .style(segment_pill_btn(p.light, selected))
                    .on_press(Message::SelectFavFolder(f.id)),
            );
        }

        let folder_bar = container(
            scrollable(seg_row)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(3).scroller_width(3),
                ))
                .style(slim_scrollable(p.light)),
        )
        .padding(2)
        .style(segmented_track_style(p.light));

        column![
            folder_bar,
            Space::with_height(8),
            self.view_cover_grid(p, &self.fav_list),
        ]
        .into()
    }

    /// UP Author Profile Space: browse & pick songs from any creator's uploaded videos!
    fn view_author_space(&self, p: Palette) -> Element<'_, Message> {
        let display_name = if !self.author_name.is_empty() {
            self.author_name.as_str()
        } else {
            "UP 主主页"
        };
        let initial = display_name.chars().next().unwrap_or('U').to_string();

        let fans_badge: Option<Element<'_, Message>> = self
            .author_profile
            .as_ref()
            .filter(|pr| pr.fans > 0)
            .map(|pr| {
                let s = if pr.fans >= 10_000 {
                    format!("{:.1}万 粉丝", pr.fans as f64 / 10_000.0)
                } else {
                    format!("{} 粉丝", pr.fans)
                };
                container(text(s).size(11.0).color(p.ink_secondary))
                    .padding([2, 8])
                    .style(badge_pill_style(p.light, false))
                    .into()
            });

        let total_badge_txt = if self.author_total > 0 {
            format!("{} 投稿", self.author_total)
        } else if !self.author_videos.is_empty() {
            format!("{} 投稿", self.author_videos.len())
        } else {
            "加载中".to_string()
        };
        let total_badge = container(text(total_badge_txt).size(11.0).color(p.ink_secondary))
            .padding([2, 8])
            .style(badge_pill_style(p.light, false));

        let mut meta_badges = row![total_badge].spacing(6).align_y(Alignment::Center);
        if let Some(fb) = fans_badge {
            meta_badges = meta_badges.push(fb);
        }

        let bio = self
            .author_profile
            .as_ref()
            .map(|pr| pr.sign.trim())
            .filter(|s| !s.is_empty())
            .map(|s| truncate_visual(s, 46))
            .filter(|s| !s.is_empty());

        let mut info_col = column![
            row![
                text(truncate_visual(display_name, 22))
                    .size(16.5)
                    .color(p.ink_primary),
                meta_badges,
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(3)
        .width(Length::Fill);

        if let Some(bio_txt) = bio {
            info_col = info_col.push(text(bio_txt).size(11.5).color(p.ink_secondary));
        }

        let sort_seg = container(
            row![
                button(text("最新").size(11.5))
                    .padding([3, 9])
                    .style(segment_pill_btn(
                        p.light,
                        self.author_sort == AuthorSort::Pubdate
                    ))
                    .on_press(Message::SwitchAuthorSort(AuthorSort::Pubdate)),
                button(text("最多播放").size(11.5))
                    .padding([3, 9])
                    .style(segment_pill_btn(
                        p.light,
                        self.author_sort == AuthorSort::Click
                    ))
                    .on_press(Message::SwitchAuthorSort(AuthorSort::Click)),
            ]
            .spacing(2),
        )
        .padding(2)
        .style(segmented_track_style(p.light));

        let play_all_btn = button(
            row![
                icon(IconKind::Play, 11.0, Color::WHITE),
                text("全部连播").size(11.5).color(Color::WHITE),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([5, 11])
        .style(button_primary_coral())
        .on_press_maybe(if self.author_videos.is_empty() {
            None
        } else {
            Some(Message::PlayFromList(self.author_videos.clone(), 0))
        });

        let avatar_el: Element<'_, Message> = if let Some(h) = &self.author_avatar {
            image(h.clone())
                .width(Length::Fixed(40.0))
                .height(Length::Fixed(40.0))
                .into()
        } else {
            container(text(initial).size(15).color(Color::WHITE))
                .width(Length::Fixed(40.0))
                .height(Length::Fixed(40.0))
                .center_x(Length::Fixed(40.0))
                .center_y(Length::Fixed(40.0))
                .style(avatar_badge_style)
                .into()
        };

        let header = container(
            row![avatar_el, info_col, sort_seg, play_all_btn]
                .spacing(10)
                .align_y(Alignment::Center),
        )
        .padding([10, 12])
        .width(Length::Fill)
        .style(hero_glass_panel(p.light));

        let footer: Option<Element<'_, Message>> = if self.author_has_more {
            Some(
                container(
                    button(
                        text(if self.is_loading {
                            "正在加载更多…"
                        } else {
                            "加载更多投稿"
                        })
                        .size(12)
                        .color(p.ink_primary),
                    )
                    .padding([6, 18])
                    .style(glass_capsule_btn(p.light, false))
                    .on_press_maybe(if self.is_loading {
                        None
                    } else {
                        Some(Message::LoadMoreAuthorVideos)
                    }),
                )
                .width(Length::Fill)
                .center_x(Length::Fill)
                .padding([6, 0])
                .into(),
            )
        } else {
            None
        };

        column![
            header,
            Space::with_height(8),
            self.view_cover_grid_with_footer(p, &self.author_videos, footer),
        ]
        .into()
    }

    /// 3-Column Cover-First Gallery: 100% complete 16:9 covers + clickable UP author link!
    fn view_cover_grid<'a>(&'a self, p: Palette, items: &'a [VideoItem]) -> Element<'a, Message> {
        self.view_cover_grid_with_footer(p, items, None)
    }

    fn view_cover_grid_with_footer<'a>(
        &'a self,
        p: Palette,
        items: &'a [VideoItem],
        footer: Option<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        if self.is_loading && items.is_empty() {
            return container(text("正在加载…").size(13).color(p.ink_tertiary))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .into();
        }
        if items.is_empty() {
            return container(text("暂无内容").size(13).color(p.ink_tertiary))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .into();
        }

        let cur_bvid = self.player.current_track().map(|t| t.bvid.as_str());
        let mut grid = column![].spacing(10);

        for chunk_start in (0..items.len()).step_by(3) {
            let mut r = row![].spacing(10);
            for offset in 0..3 {
                let idx = chunk_start + offset;
                if let Some(item) = items.get(idx) {
                    let is_cur = cur_bvid == Some(item.bvid.as_str());
                    let thumb: Element<'_, Message> =
                        if let Some(h) = self.covers.get(&item.thumb_url()) {
                            image(h.clone())
                                .width(Length::Fill)
                                .height(Length::Fixed(116.0))
                                .into()
                        } else {
                            container(icon(IconKind::Waveform, 20.0, p.ink_tertiary))
                                .width(Length::Fill)
                                .height(Length::Fixed(116.0))
                                .center_x(Length::Fill)
                                .center_y(Length::Fixed(116.0))
                                .style(thumb_placeholder_style(p.light))
                                .into()
                        };

                    let short_title = truncate_visual(&item.title, 22);
                    let title_el: Element<'_, Message> = if is_cur {
                        let eq = canvas(WaveformIndicator {
                            phase: self.anim_phase,
                            playing: self.player.is_playing,
                            color: p.accent,
                        })
                        .width(Length::Fixed(13.0))
                        .height(Length::Fixed(12.0));
                        row![eq, text(short_title).size(12.5).color(p.accent)]
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .into()
                    } else {
                        text(short_title).size(12.5).color(p.ink_primary).into()
                    };

                    let play_zone = button(column![thumb, title_el].spacing(6))
                        .width(Length::Fill)
                        .padding(0)
                        .style(transparent_card_play_btn(p.light))
                        .on_press(Message::PlayFromList(items.to_vec(), idx));

                    let author_btn = button(text(truncate_visual(&item.author, 12)).size(11))
                        .padding([1, 4])
                        .style(inline_author_link_btn(p.light, false))
                        .on_press(Message::OpenAuthorSpace {
                            mid: item.author_mid,
                            name: item.author.clone(),
                        });

                    let meta_row = row![
                        author_btn,
                        horizontal_space(),
                        text(format_duration(item.duration_secs))
                            .font(editorial_mono())
                            .size(10.5)
                            .color(p.ink_tertiary),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center);

                    let card_box = container(column![play_zone, meta_row].spacing(4))
                        .width(Length::FillPortion(1))
                        .padding(7)
                        .style(editorial_card_box(p.light, is_cur));

                    r = r.push(card_box);
                } else {
                    r = r.push(Space::with_width(Length::FillPortion(1)));
                }
            }
            grid = grid.push(r);
        }

        if let Some(f) = footer {
            grid = grid.push(f);
        }

        scrollable(grid)
            .height(Length::Fill)
            .style(slim_scrollable(p.light))
            .into()
    }

    fn view_queue(&self, p: Palette) -> Element<'_, Message> {
        let mut col = column![].spacing(2);
        for (i, item) in self.player.queue.iter().enumerate() {
            let is_cur = self.player.current_index == Some(i);
            let idx_el: Element<'_, Message> = if is_cur {
                canvas(WaveformIndicator {
                    phase: self.anim_phase,
                    playing: self.player.is_playing,
                    color: p.accent,
                })
                .width(Length::Fixed(18.0))
                .height(Length::Fixed(12.0))
                .into()
            } else {
                text(format!("{:02}", i + 1))
                    .font(editorial_mono())
                    .size(11.0)
                    .color(p.ink_tertiary)
                    .width(Length::Fixed(20.0))
                    .into()
            };

            let main_btn = button(
                row![
                    idx_el,
                    text(truncate_visual(&item.display_title(), 40))
                        .size(13)
                        .color(if is_cur { p.accent } else { p.ink_primary })
                        .width(Length::Fill),
                    text(format_duration(item.duration_secs))
                        .font(editorial_mono())
                        .size(11.0)
                        .color(p.ink_tertiary),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([7, 8])
            .style(editorial_list_row_btn(p.light, is_cur))
            .on_press(Message::PlayQueueIndex(i));

            let author_btn = button(text(truncate_visual(&item.author, 12)).size(11.5))
                .padding([4, 6])
                .style(inline_author_link_btn(p.light, false))
                .on_press(Message::OpenAuthorSpace {
                    mid: item.author_mid,
                    name: item.author.clone(),
                });

            let del_btn = button(icon(IconKind::Close, 12.0, p.ink_tertiary))
                .padding(6)
                .style(ghost_circle_btn(p.light, false))
                .on_press(Message::RemoveQueueIndex(i));

            col = col.push(
                row![main_btn, author_btn, del_btn]
                    .spacing(4)
                    .align_y(Alignment::Center),
            );
            if i + 1 < self.player.queue.len() {
                col = col.push(
                    container(Space::with_height(Length::Fixed(1.0)))
                        .width(Length::Fill)
                        .style(hairline_style(p.light)),
                );
            }
        }

        scrollable(col)
            .height(Length::Fill)
            .style(slim_scrollable(p.light))
            .into()
    }

    fn view_now_playing(&self, p: Palette) -> Element<'_, Message> {
        let Some(track) = self.player.current_track() else {
            return container(
                column![
                    icon(IconKind::Headphones, 30.0, p.ink_tertiary),
                    Space::with_height(6),
                    text("尚未选择曲目").size(14).color(p.ink_primary),
                    text("在「推荐」或顶部搜索栏点选任意封面即可听歌")
                        .size(12)
                        .color(p.ink_tertiary),
                ]
                .align_x(Alignment::Center)
                .spacing(3),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into();
        };

        let stage: Element<'_, Message> = if self.player.video_mode {
            let vid_bar = row![
                text(truncate_visual(&track.display_title(), 38))
                    .size(15.0)
                    .color(p.ink_primary)
                    .width(Length::Fill),
                button(
                    row![
                        icon(IconKind::Headphones, 13.0, Color::WHITE),
                        text("切回纯音频").size(12).color(Color::WHITE),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 11])
                .style(button_primary_coral())
                .on_press(Message::ToggleVideoMode),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            column![
                vid_bar,
                Space::with_height(8),
                container(Space::with_height(Length::Fixed(210.0)))
                    .width(Length::Fill)
                    .height(Length::Fixed(210.0))
                    .style(video_stage_style(p.light)),
            ]
            .into()
        } else {
            let cover_el: Element<'_, Message> =
                if let Some(h) = self.covers.get(&track.thumb_url()) {
                    image(h.clone())
                        .width(Length::Fixed(148.0))
                        .height(Length::Fixed(84.0))
                        .into()
                } else {
                    container(icon(IconKind::Headphones, 22.0, CORAL_PRIMARY))
                        .width(Length::Fixed(148.0))
                        .height(Length::Fixed(84.0))
                        .center_x(Length::Fixed(148.0))
                        .center_y(Length::Fixed(84.0))
                        .style(thumb_placeholder_style(false))
                        .into()
                };

            let bitrate_str = self
                .player
                .current_streams
                .as_ref()
                .map(|s| format!("DASH AUDIO · {} kbps", s.audio_bitrate_kbps))
                .unwrap_or_else(|| "DASH AUDIO".to_string());

            let dark_actions = row![
                button(
                    row![
                        icon(IconKind::Video, 12.5, ON_DARK),
                        text("看画面").size(11.5).color(ON_DARK),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .style(button_secondary_on_dark(false))
                .on_press(Message::ToggleVideoMode),
                button(
                    row![
                        icon(IconKind::ThumbUp, 12.5, if self.current_liked { Color::WHITE } else { ON_DARK }),
                        text(if self.current_liked { "已赞" } else { "赞" })
                            .size(11.5)
                            .color(if self.current_liked { Color::WHITE } else { ON_DARK }),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .style(button_secondary_on_dark(self.current_liked))
                .on_press(Message::ToggleLike),
                button(
                    row![
                        icon(
                            if self.current_favoured {
                                IconKind::StarFilled
                            } else {
                                IconKind::Star
                            },
                            12.5,
                            if self.current_favoured { Color::WHITE } else { ON_DARK },
                        ),
                        text(if self.current_favoured { "已藏" } else { "收藏" })
                            .size(11.5)
                            .color(if self.current_favoured { Color::WHITE } else { ON_DARK }),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .style(button_secondary_on_dark(self.current_favoured))
                .on_press(Message::ToggleFavorite),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            let resolved_mid = if track.author_mid != 0 {
                track.author_mid
            } else {
                self.current_detail
                    .as_ref()
                    .map(|d| d.author_mid)
                    .unwrap_or(0)
            };

            // Signature Claude Dark Product Showcase Card (#181715) for authentic cream-to-dark rhythm!
            container(
                row![
                    cover_el,
                    column![
                        text(truncate_visual(&track.title, 44))
                            .size(15.5)
                            .color(ON_DARK),
                        row![
                            button(text(format!("{} ›", sanitize_display_text(&track.author))).size(11.5))
                                .padding([2, 6])
                                .style(inline_author_link_btn(false, true))
                                .on_press(Message::OpenAuthorSpace {
                                    mid: resolved_mid,
                                    name: track.author.clone(),
                                }),
                            text(&track.bvid)
                                .font(editorial_mono())
                                .size(10.5)
                                .color(ON_DARK_SOFT),
                            container(
                                text(bitrate_str)
                                    .font(editorial_mono())
                                    .size(10.0)
                                    .color(Color::WHITE),
                            )
                            .padding([2, 8])
                            .style(badge_pill_style(false, true)),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        Space::with_height(2),
                        dark_actions,
                    ]
                    .spacing(5)
                    .width(Length::Fill),
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .padding([12, 14])
            .width(Length::Fill)
            .style(dark_product_card)
            .into()
        };

        let mut extra_col = column![].spacing(8);
        if let Some(detail) = &self.current_detail {
            if detail.pages.len() > 1 {
                let mut prow = row![].spacing(5);
                for (i, pg) in detail.pages.iter().enumerate() {
                    let active = pg.cid == track.cid;
                    prow = prow.push(
                        button(text(format!("P{} {}", pg.page, truncate_visual(&pg.part, 12))).size(11.5))
                            .padding([4, 9])
                            .style(segment_pill_btn(p.light, active))
                            .on_press(Message::SelectPage(i)),
                    );
                }
                extra_col = extra_col.push(
                    row![
                        container(
                            scrollable(prow)
                                .direction(scrollable::Direction::Horizontal(
                                    scrollable::Scrollbar::new().width(2).scroller_width(2),
                                ))
                                .style(slim_scrollable(p.light)),
                        )
                        .width(Length::Fill)
                        .padding(2)
                        .style(segmented_track_style(p.light)),
                        button(text("全部分P入队").size(11))
                            .padding([4, 9])
                            .style(glass_capsule_btn(p.light, false))
                            .on_press(Message::QueueAllPagesOrSeason),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
            } else if detail.season_episodes.len() > 1 {
                let stitle = detail.season_title.as_deref().unwrap_or("合集");
                extra_col = extra_col.push(
                    row![
                        text(format!("合集 · {} ({} 集)", truncate_visual(stitle, 22), detail.season_episodes.len()))
                            .size(12)
                            .color(p.ink_secondary),
                        horizontal_space(),
                        button(text("合集连播").size(11.5))
                            .padding([4, 10])
                            .style(glass_capsule_btn(p.light, false))
                            .on_press(Message::QueueAllPagesOrSeason),
                    ]
                    .align_y(Alignment::Center),
                );
            }
        }

        let sort_seg = container(
            row![
                button(text("热门").size(11.5))
                    .padding([3, 10])
                    .style(segment_pill_btn(p.light, self.comment_sort == CommentSort::Hot))
                    .on_press(Message::SwitchCommentSort(CommentSort::Hot)),
                button(text("最新").size(11.5))
                    .padding([3, 10])
                    .style(segment_pill_btn(
                        p.light,
                        self.comment_sort == CommentSort::Latest
                    ))
                    .on_press(Message::SwitchCommentSort(CommentSort::Latest)),
            ]
            .spacing(2),
        )
        .padding(2)
        .style(segmented_track_style(p.light));

        let comment_header = row![
            text("评论").size(14.5).color(p.ink_primary),
            container(
                text(format!("{}", self.comments.len()))
                    .font(editorial_mono())
                    .size(11.0)
                    .color(p.ink_secondary),
            )
            .padding([1, 7])
            .style(badge_pill_style(p.light, false)),
            horizontal_space(),
            sort_seg,
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let placeholder = if let Some((_, uname)) = &self.reply_target {
            format!("回复 @{uname}…")
        } else {
            "写一条评论…".to_string()
        };

        let mut composer = row![
            text_input(&placeholder, &self.comment_input)
                .id(self.comment_input_id.clone())
                .on_input(Message::CommentInputChanged)
                .on_submit(Message::SubmitComment)
                .size(12.5)
                .width(Length::Fill)
                .padding([6, 12])
                .style(glass_comment_input(p.light)),
            button(
                row![
                    icon(IconKind::Send, 12.5, Color::WHITE),
                    text("发送").size(12).color(Color::WHITE),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .style(button_primary_coral())
            .on_press(Message::SubmitComment),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if self.reply_target.is_some() {
            composer = composer.push(
                button(text("取消").size(11.5))
                    .padding([5, 9])
                    .style(glass_capsule_btn(p.light, false))
                    .on_press(Message::SetReplyTarget(None)),
            );
        }

        let mut comment_list = column![].spacing(2);
        for (idx, c) in self.comments.iter().enumerate() {
            let mut c_col = column![
                row![
                    text(sanitize_display_text(&c.uname))
                        .size(12)
                        .color(p.ink_primary),
                    horizontal_space(),
                    text(format!("{} 赞", c.like_count))
                        .size(11)
                        .color(p.ink_tertiary),
                    button(text("回复").size(11).color(p.ink_secondary))
                        .padding([2, 6])
                        .style(ghost_circle_btn(p.light, false))
                        .on_press(Message::SetReplyTarget(Some((c.rpid, c.uname.clone())))),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text(sanitize_display_text(&c.message))
                    .size(12.5)
                    .color(p.ink_secondary),
            ]
            .spacing(3);

            for sub in &c.sub_replies {
                c_col = c_col.push(
                    text(format!(
                        "↳ {}：{}",
                        sanitize_display_text(&sub.uname),
                        sanitize_display_text(&sub.message)
                    ))
                    .size(11.5)
                    .color(p.ink_tertiary),
                );
            }

            comment_list = comment_list.push(container(c_col).padding([7, 4]).width(Length::Fill));
            if idx + 1 < self.comments.len() {
                comment_list = comment_list.push(
                    container(Space::with_height(Length::Fixed(1.0)))
                        .width(Length::Fill)
                        .style(hairline_style(p.light)),
                );
            }
        }

        let below_stage = scrollable(
            column![extra_col, comment_header, composer, comment_list].spacing(8),
        )
        .height(Length::Fill)
        .style(slim_scrollable(p.light));

        column![stage, Space::with_height(10), below_stage].into()
    }

    fn view_login(&self, p: Palette) -> Element<'_, Message> {
        let qr_widget: Element<'_, Message> = if let Some(h) = &self.qr_handle {
            container(
                image(h.clone())
                    .width(Length::Fixed(172.0))
                    .height(Length::Fixed(172.0)),
            )
            .padding(10)
            .style(hero_glass_panel(p.light))
            .into()
        } else {
            container(text("生成二维码…").size(12.5).color(p.ink_tertiary))
                .width(Length::Fixed(192.0))
                .height(Length::Fixed(192.0))
                .center_x(Length::Fixed(192.0))
                .center_y(Length::Fixed(192.0))
                .style(hero_glass_panel(p.light))
                .into()
        };

        container(
            column![
                text("扫码登录 B站").size(20.0).color(p.ink_primary),
                Space::with_height(8),
                qr_widget,
                Space::with_height(8),
                text(&self.qr_status).size(12.5).color(p.accent),
                Space::with_height(6),
                button(
                    row![
                        icon(IconKind::Refresh, 13.0, Color::WHITE),
                        text("刷新二维码").size(12).color(Color::WHITE),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([7, 16])
                .style(button_primary_coral())
                .on_press(Message::StartQrLogin),
            ]
            .align_x(Alignment::Center)
            .spacing(3),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
    }

    fn loop_icon(&self) -> IconKind {
        match self.player.loop_mode {
            LoopMode::Shuffle => IconKind::Shuffle,
            LoopMode::AutoRelated => IconKind::Sparkles,
            LoopMode::ListLoop | LoopMode::SingleLoop => IconKind::Loop,
        }
    }

    /// Compact Integrated Player Strip (part of the SAME unified Liquid Glass sheet!)
    fn view_compact_player(&self, p: Palette) -> Element<'_, Message> {
        let (title, subtitle, mini_cover): (String, String, Element<'_, Message>) =
            if let Some(t) = self.player.current_track() {
                let cov = if let Some(h) = self.covers.get(&t.thumb_url()) {
                    image(h.clone())
                        .width(Length::Fixed(52.0))
                        .height(Length::Fixed(30.0))
                        .into()
                } else {
                    container(icon(IconKind::Waveform, 14.0, p.accent))
                        .width(Length::Fixed(52.0))
                        .height(Length::Fixed(30.0))
                        .center_x(Length::Fixed(52.0))
                        .center_y(Length::Fixed(30.0))
                        .style(thumb_placeholder_style(p.light))
                        .into()
                };
                (
                    truncate_visual(&t.display_title(), 18),
                    truncate_visual(&t.author, 16),
                    cov,
                )
            } else {
                let cov = container(icon(IconKind::Headphones, 14.0, p.ink_tertiary))
                    .width(Length::Fixed(36.0))
                    .height(Length::Fixed(36.0))
                    .center_x(Length::Fixed(36.0))
                    .center_y(Length::Fixed(36.0))
                    .style(thumb_placeholder_style(p.light))
                    .into();
                ("未在播放".to_string(), self.status_msg.clone(), cov)
            };

        let left_info = button(
            row![
                mini_cover,
                column![
                    text(title).size(12.5).color(p.ink_primary),
                    text(subtitle).size(11).color(p.ink_secondary),
                ]
                .spacing(1)
                .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(200.0))
        .padding([3, 5])
        .style(editorial_list_row_btn(p.light, false))
        .on_press(Message::SelectTab(NavTab::NowPlaying));

        let pos = self.seeking_value.unwrap_or(self.player.position);
        let dur = self.player.duration.max(1.0);

        let transport = row![
            button(icon(
                self.loop_icon(),
                13.5,
                if self.player.loop_mode == LoopMode::SingleLoop {
                    p.accent
                } else {
                    p.ink_secondary
                },
            ))
            .padding(5)
            .style(ghost_circle_btn(p.light, false))
            .on_press(Message::CycleLoopMode),
            button(icon(IconKind::Prev, 14.0, p.ink_primary))
                .padding(5)
                .style(ghost_circle_btn(p.light, false))
                .on_press(Message::PrevTrack),
            button(icon(
                if self.player.is_playing {
                    IconKind::Pause
                } else {
                    IconKind::Play
                },
                14.0,
                p.hero_play_icon,
            ))
            .padding(8)
            .style(hero_play_btn(p.light))
            .on_press(Message::TogglePlayPause),
            button(icon(IconKind::Next, 14.0, p.ink_primary))
                .padding(5)
                .style(ghost_circle_btn(p.light, false))
                .on_press(Message::NextTrack),
            button(icon(
                if self.player.video_mode {
                    IconKind::Headphones
                } else {
                    IconKind::Video
                },
                13.5,
                if self.player.video_mode {
                    p.accent
                } else {
                    p.ink_secondary
                },
            ))
            .padding(5)
            .style(ghost_circle_btn(p.light, self.player.video_mode))
            .on_press(Message::ToggleVideoMode),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let progress_row = row![
            text(format_duration(pos as u64))
                .font(editorial_mono())
                .size(10.5)
                .color(p.ink_tertiary),
            slider(0.0..=dur, pos.min(dur), Message::SeekChanged)
                .on_release(Message::SeekRelease)
                .step(1.0)
                .width(Length::Fill)
                .style(apple_slider(p.light, p.accent)),
            text(format_duration(dur as u64))
                .font(editorial_mono())
                .size(10.5)
                .color(p.ink_tertiary),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let center = column![transport, progress_row]
            .spacing(2)
            .align_x(Alignment::Center)
            .width(Length::Fill);

        let vol_fill = if p.light {
            p.ink_body
        } else {
            ON_DARK_SOFT
        };
        let right = row![
            icon(IconKind::Volume, 14.0, p.ink_secondary),
            slider(0.0..=100.0, self.player.volume, Message::VolumeChanged)
                .step(1.0)
                .width(Length::Fixed(72.0))
                .style(apple_slider(p.light, vol_fill)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        container(
            row![left_info, center, right]
                .spacing(12)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(62.0))
        .padding([6, 14])
        .style(dock_surface_style(p.light))
        .into()
    }
}

fn load_font_file(path: &PathBuf) -> Option<Cow<'static, [u8]>> {
    std::fs::read(path).ok().map(Cow::Owned)
}

fn load_local_sf_pro() -> Option<Cow<'static, [u8]>> {
    let mut candidates = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts")
                .join("SF-Pro.ttf"),
        );
    }
    candidates.push(PathBuf::from(r"C:\Windows\Fonts\SF-Pro.ttf"));
    for p in candidates {
        if let Some(bytes) = load_font_file(&p) {
            return Some(bytes);
        }
    }
    None
}

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--render-preview") {
        let dir = args
            .get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("preview"));
        render_offline_previews(&dir);
        return Ok(());
    }

    // Enforce single instance: if already running, wake existing window and exit immediately!
    let Some(_single_instance_guard) = SingleInstanceGuard::acquire() else {
        return Ok(());
    };

    // Use OpenGL GPU backend by default: 120Hz silky-smooth GPU acceleration + ~387MB LESS RAM than DX12!
    if std::env::var_os("WGPU_BACKEND").is_none() {
        std::env::set_var("WGPU_BACKEND", "gl");
    }

    let noto_path = PathBuf::from(r"C:\Windows\Fonts\NotoSansSC-VF.ttf");
    let has_noto = noto_path.exists();
    let default_cjk_font = if has_noto {
        Font::with_name("Noto Sans SC")
    } else {
        Font::with_name("Microsoft YaHei UI")
    };

    let mut app = iced::application(BiliLiteApp::title, BiliLiteApp::update, BiliLiteApp::view)
        .subscription(BiliLiteApp::subscription)
        .theme(BiliLiteApp::theme)
        .style(BiliLiteApp::app_style)
        .default_font(default_cjk_font)
        .window(iced::window::Settings {
            size: Size::new(720.0, 520.0),
            min_size: Some(Size::new(620.0, 440.0)),
            icon: build_window_icon(),
            decorations: false,
            transparent: true,
            exit_on_close_request: false,
            ..Default::default()
        });

    if let Some(sf_bytes) = load_local_sf_pro() {
        app = app.font(sf_bytes);
    }

    app.run_with(BiliLiteApp::new)
}
