use super::*;
use crate::{api::keys::EnvBlock, i18n::messages, preferences::Sound};
use std::{fs::File, io::Read, path::Path};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Refuse,
    Transcript,
    Keys,
}

impl Place {
    pub(super) fn target(self, element: El) -> El {
        let target = element.on_drop_files(move |state: &mut State, paths, tx| {
            if let Some(path) = paths.first() {
                self.receive(state, path, tx);
            }
        });
        if self == Self::Refuse {
            target
        } else {
            target.on_drop_hover(move |state: &mut State, over, _| {
                if over && !(self == Self::Keys && state.keys_add_frozen()) {
                    state.file_hover = Some(self);
                } else if state.file_hover == Some(self) {
                    state.file_hover = None;
                }
            })
        }
    }

    fn receive(self, state: &mut State, path: &Path, tx: &mut Tx) {
        let accepted = match self {
            Self::Refuse => {
                // Desktop accepts attachments in the wiki editor when the area is on.
                let wiki = if state.area_on("wiki") { "on" } else { "off" };
                state.error = Some(messages::file_drop_refused(wiki));
                false
            }
            Self::Transcript => {
                let Some(accepted) = state.source_file(path, tx) else { return };
                accepted
            }
            Self::Keys if state.keys_add_frozen() => {
                state.error = Some(messages::file_drop_keys_saving().into());
                false
            }
            Self::Keys => state.drop_keys(path, tx),
        };
        state.play_user_sound(if accepted { Sound::Drop } else { Sound::Error });
    }
}

pub(super) fn hint(state: &State, look: Look) -> Option<El> {
    let (title, detail) = match state.file_hover? {
        Place::Transcript => (
            messages::desktop_capture_file_transcript_or_audio(),
            messages::desktop_capture_file_formats(),
        ),
        Place::Keys => (messages::file_drop_keys_title(), messages::file_drop_keys_detail()),
        Place::Refuse => return None,
    };
    Some(
        col().key("file-drop-hint")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(shade(0.55))
            .child(
                theme::sheet(col().padding(32.0).gap(8.0).radius(26.0).items_center(), look.blur)
                    .child(label(title, PANEL, text_1()))
                    .child(label(detail, BODY, text_2())),
            ),
    )
}

const MAX_KEY_FILE_BYTES: u64 = 256 * 1024;

/// Keep the raw file local to this call. Only names and protected values go to the preview.
pub(super) fn key_file(path: &Path) -> Result<Option<EnvBlock>, &'static str> {
    let invalid = messages::file_drop_no_keys_in_file;
    let unreadable = |_| messages::file_drop_unreadable();
    let metadata = path.metadata().map_err(unreadable)?;
    if !metadata.is_file() || metadata.len() > MAX_KEY_FILE_BYTES {
        return Err(invalid());
    }
    // SVG is an image despite being UTF-8. Other image and audio formats fail the byte check.
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svg")) {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_KEY_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(unreadable)?;
    let result = std::str::from_utf8(&bytes).ok().filter(|text| {
        text.len() as u64 <= MAX_KEY_FILE_BYTES
            && !text.chars().any(|c| c.is_ascii_control() && !matches!(c, '\t' | '\r' | '\n'))
    }).map(|text| {
        let parsed = crate::api::keys::parse_env_block(text.trim_start_matches('\u{feff}'));
        (!parsed.entries.is_empty() || !parsed.invalid.is_empty() || !parsed.empty.is_empty())
            .then_some(parsed)
    });
    bytes.fill(0);
    result.ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Api;

    #[test]
    fn file_kind_is_judged_by_the_receiving_place() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("notes.txt");
        std::fs::write(&transcript, "Notes from the rehearsal.").unwrap();
        let env = dir.path().join(".env");
        std::fs::write(&env, "FIXTURE_KEY=fixture-only\u{fffd}").unwrap();
        let binary = dir.path().join("binary.txt");
        std::fs::write(&binary, b"FIXTURE_KEY=fixture-only\0").unwrap();
        let malformed = dir.path().join("malformed.txt");
        std::fs::write(&malformed, b"FIXTURE_KEY=fixture-only\xff").unwrap();
        let large = dir.path().join("large.txt");
        File::create(&large).unwrap().set_len(MAX_KEY_FILE_BYTES + 1).unwrap();

        // Expected open dialog and refusal, for the same files at each destination.
        let cases = [
            (Place::Refuse, &transcript, false, false, true),
            (Place::Refuse, &binary, false, false, true),
            (Place::Refuse, &env, false, false, true),
            (Place::Transcript, &transcript, true, false, false),
            (Place::Transcript, &env, false, false, true),
            (Place::Keys, &transcript, false, true, false),
            (Place::Keys, &env, false, true, false),
            (Place::Keys, &binary, false, false, true),
            (Place::Keys, &malformed, false, false, true),
            (Place::Keys, &large, false, false, true),
        ];
        for (place, path, capture, keys, refused) in cases {
            let mut state = State::new();
            let mut mock = crate::mock::Mock::new();
            state.model.data = mock.snapshot().ok();
            state.mock = Some(mock);
            let mut tx = Tx::default();
            if place == Place::Refuse {
                state.open_panel(crate::api::Task::default(), &mut tx);
                state.panel.as_mut().unwrap().input.text = "Unsent comment".into();
            }
            place.receive(&mut state, path, &mut tx);
            assert_eq!(state.capture.visible, capture);
            assert_eq!(state.keys.add.is_some(), keys);
            assert_eq!(state.error.is_some(), refused);
            if place == Place::Refuse {
                assert_eq!(state.panel.as_ref().unwrap().input.text, "Unsent comment");
            }
            if keys {
                let form = state.keys.add.as_ref().unwrap();
                assert!(form.name.text.is_empty() && form.value.text.is_empty());
                if path == &env {
                    assert_eq!(form.block.as_ref().unwrap().entries[0].0, "FIXTURE_KEY");
                } else {
                    assert!(form.block.is_none() && form.error.is_some());
                }
                assert!(state.pending.is_none());
                state.leave_keys();
                assert!(state.keys.add.is_none());
            }
        }
    }

    #[test]
    fn keys_preview_accepts_drop_during_an_unrelated_write_but_save_waits() {
        let dir = tempfile::tempdir().unwrap();
        let env = dir.path().join(".env");
        std::fs::write(&env, "FIXTURE_KEY=fixture-only").unwrap();
        let mut state = State::new();
        state.pending = Some(crate::Pending {
            before: None, submitted: crate::Submitted::None, finish_sound: None, caption: None,
        });
        let mut tx = Tx::default();
        Place::Keys.receive(&mut state, &env, &mut tx);
        state.save_add_keys(&mut tx);
        let form = state.keys.add.as_ref().unwrap();
        assert_eq!(form.block.as_ref().unwrap().entries[0].0, "FIXTURE_KEY");
        assert!(!state.keys_add_frozen());
        assert!(state.error.is_none());
        assert!(matches!(state.pending.unwrap().submitted, crate::Submitted::None));
    }

    #[test]
    fn a_bad_file_in_an_open_keys_dialog_leaves_the_preview_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let env = dir.path().join(".env");
        std::fs::write(&env, "FIXTURE_KEY=fixture-only").unwrap();
        let mut state = State::new();
        let mut tx = Tx::default();
        Place::Keys.receive(&mut state, &env, &mut tx);
        Place::Keys.receive(&mut state, &dir.path().join("missing.env"), &mut tx);
        let form = state.keys.add.unwrap();
        assert_eq!(form.block.unwrap().entries[0].0, "FIXTURE_KEY");
        assert_eq!(form.error.as_deref(), Some(messages::file_drop_unreadable()));
        assert!(state.error.is_none());
    }
}
