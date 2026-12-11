//! Dictation into text fields, as the web's `DictateButton`: press the microphone, speak,
//! press again; the recording goes to the server (`source.transcribe`, which keeps no audio)
//! and the words land at the caret, with a space on each side where they would otherwise run
//! together. One dictation at a time. Where the computer has no microphone the control is not
//! there at all; it never sits on screen without working. Never in a field for a secret.
use crate::i18n::messages;
use crate::{
    State,
    requests::Field,
    task_detail::TextField,
};
use rune::{TextEdit, Tx, WakeKey};
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
    mpsc::{self, Receiver},
};

const DICTATE_WAKE: WakeKey = WakeKey::new(42);
/// The demo's transcript: invented words, so screenshots and tests never hold a real voice.

/// The text field a dictation writes into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    ComposeTitle,
    ComposeBody,
    /// The comment field of the open task.
    Comment,
    /// The open task's title or description while it is being edited.
    Inline(TextField),
    Stand(usize, crate::DraftId),
    /// A free-text answer on an Inbox card. Never the credential field.
    Card(Field),
}

impl Spot {
    pub fn key(self) -> String {
        let name = match self {
            Self::ComposeTitle => "title".to_string(),
            Self::ComposeBody => "body".into(),
            Self::Comment => "comment".into(),
            Self::Inline(TextField::Title) => "inline-title".into(),
            Self::Inline(TextField::Body) => "inline-body".into(),
            Self::Stand(index, _) => format!("stand-{index}"),
            Self::Card(field) => format!("card-{}", field.key()),
        };
        format!("dictate-{name}")
    }
}

pub enum Phase {
    Listening { seconds: usize, level: f32 },
    Writing,
}

pub struct Dictation {
    pub spot: Spot,
    pub phase: Phase,
    /// Where the caret was when the dictation began (the press moves focus to the button).
    selection: (usize, usize),
    stop: Arc<AtomicU8>,
    updates: Receiver<Event>,
}

impl Drop for Dictation {
    fn drop(&mut self) {
        // Dropped before it is done (the field closed, sign-out): throw the recording away.
        self.stop.store(2, Ordering::Relaxed);
    }
}

pub enum Event {
    Meter(usize, f32),
    Recorded,
    Done(Result<String, String>),
}

#[derive(Default)]
pub struct Dictate {
    /// Whether this computer has a microphone (or the demo runs). Read at start and when the
    /// window comes back, never by opening the microphone.
    pub available: bool,
    pub active: Option<Dictation>,
}

/// Puts dictated words over the selection, with one space on each side where words would
/// otherwise run together, and the caret after the words (the web's `insertDictation`).
pub fn insert(field: &mut TextEdit, (start, end): (usize, usize), words: &str) {
    let words = words.trim();
    if words.is_empty() {
        return;
    }
    let length = field.text.len();
    let (start, end) = (start.min(length), end.min(length));
    let before = &field.text[..start];
    let after = &field.text[end..];
    let left = if !before.is_empty() && !before.ends_with(char::is_whitespace) { " " } else { "" };
    let right = if !after.is_empty() && !after.starts_with(|c: char| c.is_whitespace() || ".,;:!?)".contains(c)) { " " } else { "" };
    field.set_selection(start, end);
    field.insert(&format!("{left}{words}{right}"));
    field.set_caret(start + left.len() + words.len());
}

impl State {
    /// Whether the microphone shows: a microphone exists and the field takes plain text.
    pub fn dictation_offered(&self, spot: Spot) -> bool {
        self.dictate.available && !matches!(spot, Spot::Card(Field::Credential))
    }

    pub fn refresh_dictation(&mut self) {
        self.dictate.available = self.mock.is_some() || !rune::list_audio_input_devices().is_empty();
    }

    fn dictation_field(&mut self, spot: Spot) -> Option<&mut TextEdit> {
        match spot {
            Spot::ComposeTitle => self.composer.then_some(&mut self.title),
            Spot::ComposeBody => self.composer.then_some(&mut self.compose.body),
            Spot::Comment => self.panel.as_mut().map(|panel| &mut panel.input),
            Spot::Inline(field) => self.panel.as_mut()?.extra.inline.as_mut()
                .filter(|inline| inline.field == field).map(|inline| &mut inline.value),
            Spot::Stand(index, id) => self.panel.as_mut()?.extra.stand.as_mut()
                .filter(|editor| editor.id() == id)?.value.get_mut(index),
            Spot::Card(Field::Credential) => None,
            Spot::Card(field) => (self.inbox_ui.field.as_ref().map(|(_, f)| *f) == Some(field))
                .then(|| self.inbox_ui.field_text(field)),
        }
    }

    /// The microphone's press: start listening, or stop and write down what was said.
    pub fn dictate(&mut self, spot: Spot, tx: &mut Tx) {
        if let Some(active) = &self.dictate.active {
            if active.spot == spot && matches!(active.phase, Phase::Listening { .. }) {
                active.stop.store(1, Ordering::Relaxed);
            }
            return;
        }
        if !self.dictation_offered(spot) || self.voice.recording.is_some() {
            return;
        }
        let Some(field) = self.dictation_field(spot) else { return };
        let selection = if field.focused { field.range() } else { (field.text.len(), field.text.len()) };
        let (sender, updates) = mpsc::channel();
        let stop = Arc::new(AtomicU8::new(0));
        let worker_stop = stop.clone();
        let wake = self.waker.clone();
        let demo = self.mock.is_some();
        let config = self.config.clone();
        let started = std::thread::Builder::new().name("zack-dictate".into()).spawn(move || {
            let publish = |event| {
                let _ = sender.send(event);
                if let Some(wake) = &wake {
                    wake();
                }
            };
            let result = crate::voice::dictate(&worker_stop, demo, config.as_ref(), |seconds, level| {
                publish(Event::Meter(seconds, level));
            }, || publish(Event::Recorded));
            publish(Event::Done(result));
        });
        if started.is_ok() {
            self.dictate.active = Some(Dictation {
                spot,
                phase: Phase::Listening { seconds: 0, level: 0.0 },
                selection,
                stop,
                updates,
            });
            tx.wake_at_key(DICTATE_WAKE, tx.clock() + 0.1);
        } else {
            self.error = Some(messages::desktop_voice_mic_unavailable().into());
        }
    }

    pub fn poll_dictation(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        loop {
            let Some(event) = self.dictate.active.as_ref().and_then(|d| d.updates.try_recv().ok()) else { break };
            changed = true;
            let Some(active) = &mut self.dictate.active else { break };
            match event {
                Event::Meter(seconds, level) => {
                    if let Phase::Listening { .. } = active.phase {
                        active.phase = Phase::Listening { seconds, level };
                    }
                }
                Event::Recorded => active.phase = Phase::Writing,
                Event::Done(result) => {
                    let Some(done) = self.dictate.active.take() else { break };
                    match result {
                        Ok(text) if text.trim().is_empty() => self.error = Some(messages::desktop_voice_nothing_heard().into()),
                        Ok(text) => match self.dictation_field(done.spot) {
                            Some(field) => {
                                insert(field, done.selection, &text);
                                if matches!(done.spot, Spot::Stand(_, _)) {
                                    let mut units = 0;
                                    let keep = field.text.char_indices().find(|(_, ch)| {
                                        units += ch.len_utf16();
                                        units > crate::text_limits::STAND_LINE
                                    }).map(|(index, _)| index);
                                    if let Some(keep) = keep {
                                        let clipped = field.text[..keep].to_owned();
                                        field.replace_text(&clipped);
                                    }
                                }
                                let key = match done.spot {
                                    Spot::ComposeTitle => "composer-input".to_string(),
                                    Spot::ComposeBody => "composer-body".into(),
                                    Spot::Comment => "comment-input".into(),
                                    Spot::Inline(field) => field.key().into(),
                                    Spot::Stand(index, _) => format!("stand-{}", crate::task_detail::stand_fields()[index].0),
                                    Spot::Card(field) => field.key().into(),
                                };
                                tx.focus(key, true);
                            }
                            // The field closed while the words were being written down.
                            None => self.error = Some(messages::desktop_voice_field_closed().into()),
                        },
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
        if self.dictate.active.is_some() {
            tx.wake_at_key(DICTATE_WAKE, tx.clock() + 0.25);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str) -> TextEdit {
        let mut field = TextEdit::default();
        field.replace_text(text);
        field
    }

    #[test]
    fn dictated_words_land_at_the_caret_with_spaces_only_where_needed() {
        let mut empty = field("");
        insert(&mut empty, (0, 0), "  Hallo Welt ");
        assert_eq!(empty.text, "Hallo Welt");
        let mut end = field("Bitte");
        insert(&mut end, (5, 5), "prüfen");
        assert_eq!(end.text, "Bitte prüfen");
        let mut middle = field("Angebot.");
        insert(&mut middle, (7, 7), "bis Freitag");
        assert_eq!(middle.text, "Angebot bis Freitag.");
        let mut start = field("Freitag");
        insert(&mut start, (0, 0), "bis");
        assert_eq!(start.text, "bis Freitag");
        assert_eq!(start.range(), (3, 3));
        let mut selected = field("Das alte Wort hier");
        insert(&mut selected, (4, 13), "neue Wort");
        assert_eq!(selected.text, "Das neue Wort hier");
        let mut nothing = field("Bleibt");
        insert(&mut nothing, (6, 6), "   ");
        assert_eq!(nothing.text, "Bleibt");
    }

    #[test]
    fn the_demo_dictates_into_the_comment_field_and_never_into_a_credential() {
        use crate::{api::Api, mock::Mock};
        let mut state = State::new();
        let mut mock = Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        state.refresh_dictation();
        assert!(state.dictation_offered(Spot::Comment));
        assert!(!state.dictation_offered(Spot::Card(Field::Credential)));
        let mut tx = Tx::default();
        state.open_task(42, &mut tx);
        state.panel.as_mut().unwrap().input.replace_text("Notiz:");
        state.dictate(Spot::Comment, &mut tx);
        state.dictate(Spot::Comment, &mut tx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while state.dictate.active.is_some() && std::time::Instant::now() < deadline {
            state.poll_dictation(&mut tx);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(state.panel.as_ref().unwrap().input.text, "Notiz: Angebot für die Werkstatt bis Freitag prüfen");
    }
}
