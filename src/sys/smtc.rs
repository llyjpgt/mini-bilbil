use std::sync::mpsc::{self, Receiver, Sender};
use windows::core::HSTRING;
use windows::Foundation::TypedEventHandler;
use windows::Media::Playback::MediaPlayer;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
};

#[derive(Debug, Clone, Copy)]
pub enum SmtcEvent {
    Play,
    Pause,
    Next,
    Previous,
}

/// Integrates with Windows 10/11 System Media Transport Controls (media keys, headset buttons, volume flyout).
pub struct SmtcController {
    _player: MediaPlayer,
    smtc: SystemMediaTransportControls,
    rx: Receiver<SmtcEvent>,
}

impl SmtcController {
    pub fn new() -> Option<Self> {
        let player = MediaPlayer::new().ok()?;
        let cmd_mgr = player.CommandManager().ok()?;
        let _ = cmd_mgr.SetIsEnabled(false);

        let smtc = player.SystemMediaTransportControls().ok()?;
        let _ = smtc.SetIsEnabled(true);
        let _ = smtc.SetIsPlayEnabled(true);
        let _ = smtc.SetIsPauseEnabled(true);
        let _ = smtc.SetIsNextEnabled(true);
        let _ = smtc.SetIsPreviousEnabled(true);
        let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Stopped);

        let (tx, rx): (Sender<SmtcEvent>, Receiver<SmtcEvent>) = mpsc::channel();
        let handler = TypedEventHandler::new(
            move |_: &Option<SystemMediaTransportControls>,
                  args: &Option<SystemMediaTransportControlsButtonPressedEventArgs>| {
                if let Some(a) = args {
                    if let Ok(btn) = a.Button() {
                        let ev = match btn {
                            SystemMediaTransportControlsButton::Play => Some(SmtcEvent::Play),
                            SystemMediaTransportControlsButton::Pause => Some(SmtcEvent::Pause),
                            SystemMediaTransportControlsButton::Next => Some(SmtcEvent::Next),
                            SystemMediaTransportControlsButton::Previous => {
                                Some(SmtcEvent::Previous)
                            }
                            _ => None,
                        };
                        if let Some(e) = ev {
                            let _ = tx.send(e);
                        }
                    }
                }
                Ok(())
            },
        );
        let _ = smtc.ButtonPressed(&handler);

        Some(Self {
            _player: player,
            smtc,
            rx,
        })
    }

    pub fn poll_events(&self) -> Vec<SmtcEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub fn update_metadata(&self, title: &str, artist: &str, is_playing: bool) {
        let status = if is_playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        };
        let _ = self.smtc.SetPlaybackStatus(status);
        if let Ok(updater) = self.smtc.DisplayUpdater() {
            let _ = updater.SetType(MediaPlaybackType::Music);
            if let Ok(props) = updater.MusicProperties() {
                let _ = props.SetTitle(&HSTRING::from(title));
                let _ = props.SetArtist(&HSTRING::from(artist));
            }
            let _ = updater.Update();
        }
    }

    pub fn set_playing(&self, is_playing: bool) {
        let status = if is_playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        };
        let _ = self.smtc.SetPlaybackStatus(status);
    }
}
