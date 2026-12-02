use crate::sys::tray_popup::{LiquidTrayPopup, PopupAction, PopupSnapshot};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy)]
pub enum TrayAction {
    ShowWindow,
    TogglePlay,
    NextTrack,
    PrevTrack,
    ToggleTheme,
    Quit,
}

/// Tray icon controller with custom macOS 27 Liquid Glass right-click popup (replaces ugly Win32 HMENU!).
pub struct TrayController {
    _tray: TrayIcon,
    popup: LiquidTrayPopup,
}

impl TrayController {
    pub fn new() -> Option<Self> {
        let icon = build_tray_icon()?;
        // Intentionally NO .with_menu(...) so Windows never draws the ugly default white HMENU!
        let tray = TrayIconBuilder::new()
            .with_tooltip("mini bilbil · 极简低内存 B站听歌")
            .with_icon(icon)
            .build()
            .ok()?;

        Some(Self {
            _tray: tray,
            popup: LiquidTrayPopup::new(),
        })
    }

    pub fn poll_actions(&self, snapshot: &PopupSnapshot) -> Vec<TrayAction> {
        let mut actions = Vec::new();
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            match ev {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    actions.push(TrayAction::ShowWindow);
                }
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    self.popup.show_at_cursor(snapshot.clone());
                }
                _ => {}
            }
        }
        for act in self.popup.poll_actions() {
            actions.push(match act {
                PopupAction::ShowWindow => TrayAction::ShowWindow,
                PopupAction::TogglePlay => TrayAction::TogglePlay,
                PopupAction::NextTrack => TrayAction::NextTrack,
                PopupAction::PrevTrack => TrayAction::PrevTrack,
                PopupAction::ToggleTheme => TrayAction::ToggleTheme,
                PopupAction::Quit => TrayAction::Quit,
            });
        }
        actions
    }
}

const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/app_icon_64.png");

/// Decode embedded rounded-square app icon PNG for crisp Windows taskbar tray display.
fn build_tray_icon() -> Option<Icon> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?;
    let rgba = img
        .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let (w, h) = rgba.dimensions();
    Icon::from_rgba(rgba.into_raw(), w, h).ok()
}
