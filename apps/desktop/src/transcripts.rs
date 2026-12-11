use crate::i18n::{Lang, messages};
use crate::{
    State, Submitted,
    api::{Edit, Page},
};
use chrono::{Local, NaiveDate, TimeZone, Utc};
use rune::{FileDialogOptions, TextEdit, Tx, WakeKey};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs::File, io::Read, path::Path};

const LIMIT: usize = 2_000_000;
pub const TEXT_EXTENSIONS: &[&str] = &["txt", "md", "vtt", "srt"];
const PROCESSING_WAKE: WakeKey = WakeKey::new(3);
const RECENT_WAKE: WakeKey = WakeKey::new(6);
const POLL_DELAY: f64 = 1.5;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub error: Option<String>,
    pub voice_failure: Option<String>,
    pub occurred_at: String,
    pub drafts: Drafts,
    pub created_by: Option<String>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Drafts {
    pub total: usize,
    pub pending: usize,
}

#[derive(Default)]
pub struct Form {
    id: crate::DraftId,
    pub file: Option<String>,
    pub paste: bool,
    pub text: TextEdit,
    pub title: TextEdit,
    pub date: TextEdit,
    pub instruction: TextEdit,
    pub project: Option<String>,
    pub error: Option<String>,
}

pub(crate) struct Revision {
    id: crate::DraftId,
    file: Option<String>,
    paste: bool,
    fields: [String; 4],
    project: Option<String>,
}

impl Revision {
    pub(crate) fn of(form: &Form) -> Self {
        Self {
            id: form.id, file: form.file.clone(), paste: form.paste,
            fields: form.fields().map(str::to_owned), project: form.project.clone(),
        }
    }

    pub(crate) fn matches(&self, form: &Form) -> bool {
        self.id == form.id && self.file == form.file && self.paste == form.paste
            && self.fields.each_ref().map(String::as_str) == form.fields()
            && self.project == form.project
    }
}

impl Form {
    pub fn has_text(&self) -> bool {
        self.file.is_some() || self.fields().into_iter().any(|field| !field.is_empty())
    }

    fn fields(&self) -> [&str; 4] {
        [&self.text.text, &self.title.text, &self.date.text, &self.instruction.text]
    }
}

pub struct Capture {
    pub form: Option<Form>,
    pub visible: bool,
    pub recent: Option<crate::api::Result<Vec<Source>>>,
    pub watches: Vec<Watch>,
    processing_due: Option<f64>,
    recent_due: Option<f64>,
    detail_due: Option<f64>,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            form: None,
            visible: false,
            recent: None,
            watches: Vec::new(),
            processing_due: Some(0.0),
            recent_due: Some(0.0),
            detail_due: Some(0.0),
        }
    }
}

impl Capture {
    // A missing deadline means the worker still owes us a reply.
    pub fn poll_slot(&mut self, page: &Page) -> Option<&mut Option<f64>> {
        match page {
            Page::Sources(true) => Some(&mut self.processing_due),
            Page::Sources(false) => Some(&mut self.recent_due),
            Page::Source(_, false) => Some(&mut self.detail_due),
            _ => None,
        }
    }

    pub fn received_poll(&mut self, page: &Page, clock: f64) {
        if let Some(slot) = self.poll_slot(page) {
            *slot = Some(clock + POLL_DELAY);
        }
    }
}

pub struct Watch {
    pub id: String,
    pub result: Option<Source>,
    expires: Option<f64>,
    last_checked: f64,
}

impl Source {
    pub fn status_label(&self) -> &str {
        match self.status.as_str() {
            "processing" => messages::desktop_capture_analysis_in_progress(),
            "ready" => messages::settings_areas_done(),
            "untranscribed" => messages::desktop_capture_transcription_not_set_up_short(),
            _ => messages::desktop_capture_failed(),
        }
    }

    pub fn reason(&self, owner: bool) -> &str {
        let error = match self.voice_failure.as_deref() {
            Some("transcription_failed") => Some(messages::server_errors_voice_failed()),
            Some("summary_failed") => Some(messages::server_errors_voice_summary_failed()),
            code => code.and_then(crate::api::agents::ai_problem_label),
        };
        match error.or(self.error.as_deref()) {
            Some(error) if !owner && error.contains("ANTHROPIC_API_KEY") => {
                messages::desktop_capture_missing_ai()
            }
            Some(error) => error,
            None => messages::desktop_capture_analysis_failed(),
        }
    }

    pub fn result_label(&self) -> String {
        if self.status == "failed" {
            return self.reason(false).into();
        }
        match self.drafts.pending {
            n if n > 0 => messages::desktop_capture_inbox_draft_count(n as i64),
            _ if self.drafts.total > 0 => messages::desktop_capture_analysed().into(),
            _ => messages::desktop_capture_no_tasks_from_meeting().into(),
        }
    }
}

impl State {
    pub fn open_transcripts(&mut self, tx: &mut Tx) {
        if self.model.data.is_none() {
            return;
        }
        self.close_overlays(tx);
        self.capture.form.get_or_insert_with(Form::default);
        self.capture.visible = true;
        self.load(Page::Sources(false));
        tx.focus("transcript-file", false);
    }

    pub fn choose_source_file(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: messages::desktop_capture_choose_transcript_or_audio().into(),
            ..Default::default()
        }
        .filter(messages::desktop_capture_transcript(), TEXT_EXTENSIONS)
        .filter(messages::desktop_capture_audio(), crate::voice::EXTENSIONS);
        tx.open_file(options, |state: &mut Self, result, tx| match result {
            Ok(Some(path)) => {
                state.source_file(&path, tx);
            }
            Ok(None) => {}
            Err(_) => state.source_error(messages::desktop_capture_cannot_open_file().into()),
        });
    }

    /// `Some(accepted)` once the importer has judged the file, `None` when it was ignored.
    pub fn source_file(&mut self, path: &Path, tx: &mut Tx) -> Option<bool> {
        if self.pending.is_some() {
            return None;
        }
        if crate::voice::mime(path).is_some() {
            self.attach_voice(path, tx);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            return Some(self.voice.attachment.as_ref().is_some_and(|a| Some(&a.name) == name.as_ref()));
        }
        match read_file(path) {
            Ok((name, text)) => {
                if !self.capture.visible {
                    self.open_transcripts(tx);
                }
                let language = self.workspace_language();
                if let Some(form) = &mut self.capture.form {
                    form.title = TextEdit::default();
                    form.title.text = title_from_file(&name, language);
                    form.text = TextEdit::default();
                    form.text.text = text;
                    form.file = Some(name);
                    form.error = None;
                    tx.focus("transcript-title", true);
                }
                Some(true)
            }
            Err(error) => {
                self.source_error(error);
                Some(false)
            }
        }
    }

    fn source_error(&mut self, error: String) {
        if self.capture.visible && let Some(form) = &mut self.capture.form {
            form.error = Some(error);
        } else {
            self.error = Some(error);
        }
    }

    pub fn send_transcript(&mut self, tx: &mut Tx) {
        let language = self.workspace_language();
        let Some(form) = self.capture.form.as_mut() else {
            return;
        };
        // With Meetings on, a transcript is a meeting: one intake, one card, the person's own.
        let as_meeting = form.payload(language).map(|payload| crate::api::meetings::MeetingEdit::Add {
            title: payload["title"].as_str().unwrap_or(messages::desktop_capture_transcript_in(language)).to_string(),
            text: payload["text"].as_str().unwrap_or_default().to_string(),
            started_at: payload.get("occurredAt").and_then(|at| at.as_str()).map(String::from),
            project: payload.get("project").and_then(|p| p.as_str()).map(String::from),
        });
        if self.area_on("meetings") {
            let Some(form) = self.capture.form.as_mut() else { return };
            match as_meeting {
                Ok(edit) => {
                    form.error = None;
                    self.meeting_submit(edit, crate::views::meetings::Action::Added, tx);
                }
                Err(error) => form.error = Some(error.into()),
            }
            return;
        }
        let Some(form) = self.capture.form.as_mut() else { return };
        match form.payload(language) {
            Ok(payload) => {
                form.error = None;
                let revision = Box::new(Revision::of(form));
                self.submit(Edit::Ingest(payload), Submitted::Transcript(revision), tx);
            }
            Err(error) => form.error = Some(error.into()),
        }
    }

    pub fn retry_source(&mut self, id: String, watch: bool, tx: &mut Tx) {
        self.submit(Edit::RetrySource(id), Submitted::SourceRetry { watch }, tx);
    }

    pub fn watch_source(&mut self, id: String) {
        self.capture.watches.retain(|watch| watch.id != id);
        self.capture.watches.push(Watch {
            id,
            result: None,
            expires: None,
            last_checked: f64::NEG_INFINITY,
        });
    }

    pub fn poll_sources(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let capture = &mut self.capture;
        let before = capture.watches.len();
        capture.watches.retain_mut(|watch| {
            if watch.result.is_some() {
                let until = *watch.expires.get_or_insert(clock + 12.0);
                if clock >= until {
                    return false;
                }
                tx.wake_at(until);
            }
            true
        });
        let watching = capture.watches.iter().any(|watch| watch.result.is_none());
        let recent = capture.visible
            && capture
                .recent
                .as_ref()
                .and_then(|sources| sources.as_ref().ok())
                .is_some_and(|sources| sources.iter().any(|source| source.status == "processing"));
        let mut changed = before != capture.watches.len();
        for (active, page, wake) in [
            (watching, Page::Sources(true), PROCESSING_WAKE),
            (recent, Page::Sources(false), RECENT_WAKE),
        ] {
            if !active {
                continue;
            }
            if self.capture.poll_slot(&page).and_then(|due| *due).is_some_and(|due| clock >= due) {
                self.load(page.clone());
                changed = true;
            }
            if let Some(due) = self.capture.poll_slot(&page).and_then(|due| *due).filter(|due| *due > clock) {
                tx.wake_at_key(wake, due);
            }
        }
        changed
    }

    pub fn checked_processing(&mut self, sources: Vec<Source>) {
        let clock = self.shell.clock;
        if !self.capture.detail_due.is_some_and(|due| clock >= due) {
            return;
        }
        let next = self
            .capture
            .watches
            .iter_mut()
            .filter(|watch| {
                watch.result.is_none() && !sources.iter().any(|source| source.id == watch.id)
            })
            .min_by(|a, b| a.last_checked.total_cmp(&b.last_checked));
        if let Some(watch) = next {
            watch.last_checked = clock;
            let id = watch.id.clone();
            self.load(Page::Source(id, false));
        }
    }

    pub fn received_source(&mut self, source: Source) {
        if source.status != "processing" {
            if let Some(watch) = self
                .capture
                .watches
                .iter_mut()
                .find(|watch| watch.id == source.id)
            {
                watch.result = Some(source);
            }
        }
    }
}

impl Form {
    pub fn fallback_title(&self, language: Lang) -> String {
        self.file.as_deref().map_or_else(
            || messages::desktop_capture_transcript_in(language).into(),
            |name| title_from_file(name, language),
        )
    }

    fn payload(&self, language: Lang) -> Result<Value, &'static str> {
        let text = self.text.text.trim();
        if text.is_empty() {
            return Err(messages::desktop_capture_empty_transcript());
        }
        if text.encode_utf16().count() > LIMIT {
            return Err(messages::desktop_capture_transcript_text_too_large());
        }
        let title = self.title.text.trim();
        let fallback = self.fallback_title(language);
        let mut payload = json!({
            "kind": "transcript",
            "title": if title.is_empty() { &fallback } else { title },
            "text": text,
            "meta": self.file.as_ref().map_or_else(|| json!({}), |file| json!({"fileName": file})),
        });
        if let Some(project) = &self.project {
            payload["project"] = json!(project);
        }
        let date = self.date.text.trim();
        if !date.is_empty() {
            let at = NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .ok()
                .and_then(|date| date.and_hms_opt(12, 0, 0))
                .and_then(|noon| Local.from_local_datetime(&noon).earliest())
                .ok_or(messages::desktop_capture_invalid_meeting_date())?;
            payload["occurredAt"] = json!(at.with_timezone(&Utc));
        }
        let instruction = self.instruction.text.trim();
        if !instruction.is_empty() {
            payload["instruction"] = json!(instruction);
        }
        Ok(payload)
    }
}

fn read_file(path: &Path) -> Result<(String, String), String> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let extension = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if !TEXT_EXTENSIONS.contains(&extension.as_str()) {
        return Err(messages::desktop_capture_unsupported_transcript().into());
    }
    const MAX_BYTES: usize = LIMIT * 4;
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes))
        .map_err(|_| messages::desktop_capture_cannot_open_file())?;
    let too_large = messages::desktop_capture_transcript_file_too_large();
    if bytes.len() > MAX_BYTES {
        return Err(too_large.into());
    }
    let raw = String::from_utf8_lossy(&bytes);
    let raw = raw.trim_start_matches('\u{feff}');
    let text = if matches!(extension.as_str(), "srt" | "vtt") {
        plain_subtitles(raw)
    } else {
        raw.trim().into()
    };
    if text.is_empty() {
        return Err(messages::desktop_capture_empty_file().into());
    }
    if text.encode_utf16().count() > LIMIT {
        return Err(too_large.into());
    }
    Ok((name, text))
}

fn title_from_file(name: &str, language: Lang) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let title = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut clean = String::new();
    let mut underscore = false;
    for ch in title.chars() {
        if ch != '_' || !underscore {
            clean.push(if ch == '_' { ' ' } else { ch });
        }
        underscore = ch == '_';
    }
    // source.ingest takes a title of any length: a long file name stays whole.
    let clean = clean.trim();
    if clean.is_empty() { messages::desktop_capture_transcript_in(language).into() } else { clean.into() }
}

fn plain_subtitles(text: &str) -> String {
    let mut spoken = Vec::new();
    let mut skip = false;
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    for line in normalized.lines().map(str::trim) {
        if line.is_empty() {
            skip = false;
            continue;
        }
        if ["WEBVTT", "NOTE", "STYLE", "REGION"].iter().any(|prefix| { // i18n-ignore: WebVTT syntax
            line.strip_prefix(prefix).is_some_and(|tail| {
                tail.chars()
                    .next()
                    .is_none_or(|ch| !ch.is_ascii_alphanumeric() && ch != '_')
            })
        }) {
            skip = true;
        }
        if skip || line.bytes().all(|ch| ch.is_ascii_digit()) || cue_time(line) {
            continue;
        }
        let mut line = line;
        let mut plain = String::new();
        if let Some((tag, tail)) = line
            .strip_prefix("<v")
            .and_then(|rest| rest.split_once('>'))
        {
            if let Some((class, name)) = tag.split_once(char::is_whitespace) {
                if class.is_empty() || class.starts_with('.') {
                    plain.push_str(name.trim_start());
                    plain.push_str(": ");
                    line = tail;
                }
            }
        }
        while let Some((before, tag)) = line.split_once('<') {
            let Some((_, tail)) = tag.split_once('>') else {
                break;
            };
            plain.push_str(before);
            line = tail;
        }
        plain.push_str(line);
        let plain = plain.trim();
        if !plain.is_empty() && spoken.last().is_none_or(|prev| prev != plain) {
            spoken.push(plain.to_string());
        }
    }
    spoken.join("\n")
}

fn cue_time(line: &str) -> bool {
    fn timestamp(value: &str) -> bool {
        let value = value.trim().split_whitespace().next().unwrap_or("");
        let Some((clock, fraction)) = value.split_once(['.', ',']) else {
            return false;
        };
        if fraction.len() != 3 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        let parts: Vec<_> = clock.split(':').collect();
        matches!(parts.len(), 2 | 3)
            && parts.iter().all(|part| {
                matches!(part.len(), 1 | 2) && part.bytes().all(|byte| byte.is_ascii_digit())
            })
            && parts.last().is_some_and(|part| part.len() == 2)
    }
    line.split_once("-->")
        .is_some_and(|(from, to)| timestamp(from) && timestamp(to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_subtitle_markup_and_repeated_cues() {
        let text = "WEBVTT\r\nKind: captions\r\n\r\nNOTE internal\r\nDo not show\r\n\r\n1\r\n00:03.200 --> 00:05.200 align:start\r\n<v.a Toni><b>Hallo</b>\r\n<v.a Toni>Hallo\r\n\r\n2\r\n00:00:05,200 --> 00:00:06,000\r\nMara meldet sich.";
        assert_eq!(plain_subtitles(text), "Toni: Hallo\nMara meldet sich.");
    }

    #[test]
    fn pasted_text_uses_empty_metadata() {
        let mut form = Form::default();
        assert!(form.payload(Lang::De).is_err());
        form.text.text = "Ein Treffen.\nEine Aufgabe.".into();
        let de = form.payload(Lang::De).unwrap();
        assert_eq!(de["meta"], json!({}));
        assert_eq!(de["title"], "Transkript");
        assert_eq!(form.payload(Lang::En).unwrap()["title"], "Transcript");
        assert_eq!(title_from_file("___.srt", Lang::De), "Transkript");
        assert_eq!(title_from_file("___.srt", Lang::En), "Transcript");
        form.file = Some("Team__Sync.srt".into());
        let payload = form.payload(Lang::De).unwrap();
        assert_eq!(payload["meta"]["fileName"], "Team__Sync.srt");
        assert_eq!(payload["title"], "Team Sync");
    }

    #[test]
    fn keeps_a_long_file_name_whole() {
        // source.ingest takes a title of any length.
        let name = format!("{}.vtt", ["Rückruf"; 25].join(" "));
        assert_eq!(title_from_file(&name, Lang::De).chars().count(), 199);
    }
}
