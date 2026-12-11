use crate::i18n::messages;
use rune::Waker;
use std::path::Path;

// The pinned Rune Player has native implementations on macOS and Windows. On Linux,
// Rune exposes the same audio formats through its PCM output and clip decoder.
#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use rune::{AudioClip, AudioClipPlayer, AudioOutputState};
    use std::time::Duration;

    pub struct Prepared(pub AudioClip);

    impl Prepared {
        pub fn read(path: &Path) -> Result<Self, String> {
            AudioClip::from_file(path)
                .map(Self)
                .map_err(|_| messages::desktop_voice_unplayable().into())
        }

        pub fn player(self, wake: Option<&Waker>) -> Result<Player, String> {
            let player = AudioClipPlayer::open(self.0).map_err(|_| messages::desktop_voice_unplayable().to_string())?;
            if let Some(wake) = wake {
                player.set_waker(wake.clone());
            }
            Ok(Player(player))
        }
    }

    #[derive(Clone)]
    pub struct Player(AudioClipPlayer);

    impl Player {
        pub fn play(&self) {
            self.0.play();
        }
        pub fn pause(&self) {
            self.0.pause();
        }
        pub fn is_playing(&self) -> bool {
            self.0.is_playing()
        }
        pub fn duration(&self) -> Option<f64> {
            Some(self.0.duration().as_secs_f64())
        }
        pub fn time(&self) -> f64 {
            self.0.frame_position() as f64 / f64::from(self.0.sample_rate())
        }
        pub fn seek(&self, seconds: f64) {
            self.0.seek(Duration::from_secs_f64(seconds));
        }
        pub fn failed(&self) -> bool {
            matches!(self.0.state(), AudioOutputState::DeviceLost(_))
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;
    use std::path::PathBuf;

    pub struct Prepared(PathBuf);

    impl Prepared {
        pub fn read(path: &Path) -> Result<Self, String> {
            Ok(Self(path.into()))
        }

        pub fn player(self, wake: Option<&Waker>) -> Result<Player, String> {
            let player = rune::Player::audio(self.0);
            if let Some(wake) = wake {
                player.set_waker(wake.clone());
            }
            Ok(Player(player))
        }
    }

    #[derive(Clone)]
    pub struct Player(rune::Player);

    impl Player {
        pub fn play(&self) {
            self.0.play();
        }
        pub fn pause(&self) {
            self.0.pause();
        }
        pub fn is_playing(&self) -> bool {
            self.0.is_playing()
        }
        pub fn duration(&self) -> Option<f64> {
            self.0.duration()
        }
        pub fn time(&self) -> f64 {
            self.0.time()
        }
        pub fn seek(&self, seconds: f64) {
            self.0.seek(seconds);
        }
        pub fn failed(&self) -> bool {
            matches!(self.0.state(), rune::PlayerState::Failed(_))
        }
    }
}

pub use platform::{Player, Prepared};
