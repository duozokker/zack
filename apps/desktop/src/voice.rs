use crate::i18n::messages;
use crate::{
    State, Submitted,
    api::{self, Edit, Loaded, NewTask, Page},
    config::Config,
    memo_audio::{Player, Prepared},
    transcripts::Source,
};
use reqwest::blocking::{Client, multipart};
use rune::{AudioInputConfig, AudioInputError, AudioInputState, AudioInputStream, Tx, WakeKey};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const RATE: usize = 48_000;
const WAV_RATE: usize = 16_000;
const SECONDS: usize = 300;
const MAX_FILE: u64 = 10 * 1024 * 1024;
const VOICE_WAKE: WakeKey = WakeKey::new(4);
const RECORDING_NAME: &str = "Sprachnotiz.wav";
pub const EXTENSIONS: &[&str] = &["webm", "mp4", "m4a", "mp3", "wav", "ogg", "flac"];

#[derive(Default)]
pub struct Voice {
    pub attachment: Option<Attachment>,
    pub recording: Option<Recording>,
    pub error: Option<String>,
    pub sources: HashMap<String, api::Result<Source>>,
    pub collapsed: bool,
    pub playback: Option<Playback>,
    pub created: Option<u32>,
    pub created_until: Option<f64>,
    upload: Option<Upload>,
    preview: Option<Receiver<Result<Prepared, String>>>,
    next_poll: f64,
    reading: Option<String>,
}

pub struct Attachment {
    pub(crate) id: crate::DraftId,
    pub name: String,
    path: PathBuf,
    mime: &'static str,
    pub(crate) uploaded: Option<String>,
    pub player: Option<Player>,
    _temp: Option<Arc<NamedTempFile>>,
}

pub struct Recording {
    pub(crate) id: crate::DraftId,
    stop: Arc<AtomicU8>,
    updates: Receiver<RecordEvent>,
    pub meter: Option<(usize, f32)>,
}

enum RecordEvent {
    Meter(usize, f32),
    Done(Result<Attachment, String>),
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop.store(2, Ordering::Relaxed);
    }
}

struct Upload {
    result: Receiver<Result<String, String>>,
    task: Value,
    submitted: Submitted,
}

pub enum Playback {
    Loading(String, Receiver<Result<(Prepared, NamedTempFile), String>>),
    Ready {
        id: String,
        player: Player,
        _file: NamedTempFile,
    },
    Failed(String),
}

impl Playback {
    pub fn id(&self) -> &str {
        match self {
            Self::Loading(id, _) | Self::Ready { id, .. } | Self::Failed(id) => id,
        }
    }
}

impl Voice {
    pub fn busy(&self) -> bool {
        self.upload.is_some()
    }

    pub fn loaded(&mut self, id: String, result: api::Result<Loaded>) {
        if self.reading.as_ref() == Some(&id) {
            self.reading = None;
        }
        let source = match result {
            Ok(Loaded::Source(source)) => Ok(source),
            Err(error) => Err(error),
            _ => return,
        };
        self.sources.insert(id, source);
    }
}

pub fn mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "webm" => "audio/webm",
        "mp4" | "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        _ => return None,
    })
}

impl State {
    pub fn attach_voice(&mut self, path: &Path, tx: &mut Tx) {
        if self.voice.busy() {
            return;
        }
        let Some(mime) = mime(path) else { return };
        self.open_composer(tx);
        match path.metadata() {
            Ok(info) if info.is_file() && info.len() > MAX_FILE => {
                self.voice.error = Some(messages::desktop_voice_file_too_large().into());
            }
            Ok(info) if info.is_file() && info.len() > 0 && File::open(path).is_ok() => {
                self.discard_voice();
                self.voice.attachment = Some(Attachment {
                    id: Default::default(),
                    name: path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    path: path.into(),
                    mime,
                    uploaded: None,
                    player: None,
                    _temp: None,
                });
            }
            _ => {
                self.voice.error =
                    Some(messages::desktop_voice_empty_or_unreadable().into())
            }
        }
    }

    pub fn discard_voice(&mut self) {
        self.voice.attachment = None;
        self.voice.preview = None;
        self.voice.recording = None;
        self.voice.error = None;
    }

    pub fn record_voice(&mut self, _: &mut Tx) {
        if let Some(recording) = &self.voice.recording {
            recording.stop.store(1, Ordering::Relaxed);
            return;
        }
        let (sender, updates) = mpsc::channel();
        let stop = Arc::new(AtomicU8::new(0));
        self.voice.error = None;
        let worker_stop = stop.clone();
        let wake = self.waker.clone();
        let demo = self.mock.is_some();
        let worker = thread::Builder::new()
            .name("zack-record".into())
            .spawn(move || {
                let publish = |event| {
                    let _ = sender.send(event);
                    if let Some(wake) = &wake {
                        wake();
                    }
                };
                let result = record(&worker_stop, demo, |seconds, level| {
                    publish(RecordEvent::Meter(seconds, level));
                });
                publish(RecordEvent::Done(result));
            });
        if worker.is_ok() {
            self.voice.recording = Some(Recording {
                id: Default::default(),
                stop,
                updates,
                meter: None,
            });
        } else {
            self.voice.error = Some(messages::desktop_voice_mic_open_failed().into());
        }
    }

    pub fn preview_voice(&mut self, _: &mut Tx) {
        let Some(attachment) = &self.voice.attachment else {
            return;
        };
        if let Some(player) = &attachment.player {
            toggle(player);
            return;
        }
        if self.voice.preview.is_some() {
            return;
        }
        let path = attachment.path.clone();
        let temp = attachment._temp.clone();
        let wake = self.waker.clone();
        let (sender, receiver) = mpsc::channel();
        if thread::Builder::new()
            .name("zack-preview".into())
            .spawn(move || {
                let prepared = Prepared::read(&path);
                drop(temp);
                let _ = sender.send(prepared);
                if let Some(wake) = wake {
                    wake();
                }
            })
            .is_ok()
        {
            self.voice.preview = Some(receiver);
        } else {
            self.voice.error = Some(messages::desktop_voice_unplayable().into());
        }
    }

    pub fn submit_voice(&mut self, task: NewTask, submitted: Submitted, tx: &mut Tx) {
        if self.pending.is_some() || self.voice.busy() || self.voice.recording.is_some() {
            return;
        }
        let Some(attachment) = &self.voice.attachment else {
            return;
        };
        let mut payload = task.payload();
        let fields = payload.as_object_mut().expect("task object");
        fields.remove("status");
        if fields.get("title").and_then(Value::as_str) == Some("") {
            fields.remove("title");
        }
        if let Some(id) = attachment.uploaded.as_ref().cloned() {
            payload["fileId"] = json!(id);
            self.submit(Edit::Voice(payload), submitted, tx);
            return;
        }
        if self.mock.is_some() {
            payload["fileId"] = json!("mock-audio");
            self.submit(Edit::Voice(payload), submitted, tx);
            return;
        }
        let Some(config) = self.config.clone() else {
            return;
        };
        let (sender, result) = mpsc::channel();
        let name = attachment.name.clone();
        let mime = attachment.mime;
        let path = attachment.path.clone();
        let temp = attachment._temp.clone();
        let wake = self.waker.clone();
        let worker = thread::Builder::new()
            .name("zack-upload".into())
            .spawn(move || {
                let result = upload(&config, &path, name, mime);
                drop(temp);
                let _ = sender.send(result);
                if let Some(wake) = wake {
                    wake();
                }
            });
        self.voice.error = None;
        if worker.is_ok() {
            self.voice.upload = Some(Upload {
                result,
                task: payload,
                submitted,
            });
        } else {
            self.voice.error = Some(messages::desktop_voice_upload_failed().into());
        }
    }

    pub fn play_memo(&mut self, id: &str, _: &mut Tx) {
        if let Some(Playback::Ready {
            id: playing,
            player,
            ..
        }) = &self.voice.playback
        {
            if playing == id {
                toggle(player);
                return;
            }
        }
        let Some(config) = self.config.clone() else {
            return;
        };
        if let Some(Playback::Loading(loading, _)) = &self.voice.playback {
            if loading == id {
                return;
            }
        }
        let (sender, rx) = mpsc::channel();
        let file_id = id.to_string();
        let wake = self.waker.clone();
        let launched = thread::Builder::new()
            .name("zack-memo".into())
            .spawn(move || {
                let result = download(&config, &file_id).and_then(|file| {
                    let prepared = Prepared::read(file.path())?;
                    Ok((prepared, file))
                });
                let _ = sender.send(result);
                if let Some(wake) = wake {
                    wake();
                }
            })
            .is_ok();
        self.voice.playback = Some(if launched {
            Playback::Loading(id.into(), rx)
        } else {
            Playback::Failed(id.into())
        });
    }

    pub fn poll_voice(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Some(event) = self.voice.recording.as_ref().and_then(|rec| {
            receive(&rec.updates, messages::desktop_voice_recording_failed())
                .map(|reply| reply.unwrap_or_else(|error| RecordEvent::Done(Err(error))))
        }) {
            changed = true;
            match event {
                RecordEvent::Meter(seconds, level) => {
                    if let Some(rec) = &mut self.voice.recording {
                        rec.meter = Some((seconds, level));
                    }
                }
                RecordEvent::Done(result) => {
                    self.voice.recording = None;
                    match result {
                        Ok(attachment) => self.voice.attachment = Some(attachment),
                        Err(error) => self.voice.error = Some(error),
                    }
                }
            }
        }
        if self.pending.is_none() {
            let uploaded = self.voice.upload.as_ref().and_then(|upload| {
                receive(&upload.result, messages::desktop_voice_upload_failed()).map(Result::flatten)
            });
            if let Some(result) = uploaded {
                let Some(mut upload) = self.voice.upload.take() else {
                    return changed;
                };
                if let Some(attachment) = &mut self.voice.attachment {
                    match result {
                        Ok(id) => {
                            attachment.uploaded = Some(id.clone());
                            upload.task["fileId"] = json!(id);
                            self.submit(Edit::Voice(upload.task), upload.submitted, tx);
                        }
                        Err(error) => self.voice.error = Some(error),
                    }
                }
                changed = true;
            }
        }
        let preview = self
            .voice
            .preview
            .as_ref()
            .and_then(|rx| receive(rx, messages::desktop_voice_unplayable()).map(Result::flatten));
        if let Some(result) = preview {
            self.voice.preview = None;
            if let Some(attachment) = &mut self.voice.attachment {
                match result.and_then(|prepared| prepared.player(self.waker.as_ref())) {
                    Ok(player) => {
                        player.play();
                        attachment.player = Some(player);
                    }
                    Err(error) => self.voice.error = Some(error),
                }
            }
            changed = true;
        }
        if let Some(Playback::Loading(id, rx)) = &self.voice.playback {
            if let Some(result) = receive(rx, messages::desktop_voice_unplayable()).map(Result::flatten) {
                let ready = result.and_then(|(prepared, file)| {
                    let player = prepared.player(self.waker.as_ref())?;
                    player.play();
                    Ok(Playback::Ready {
                        id: id.clone(),
                        player,
                        _file: file,
                    })
                });
                self.voice.playback = Some(ready.unwrap_or_else(|_| Playback::Failed(id.clone())));
                changed = true;
            }
        }
        if let Some(id) = self
            .panel
            .as_ref()
            .and_then(|panel| {
                panel
                    .task
                    .voice_file_id
                    .as_ref()
                    .and(panel.task.source_id.as_ref())
            })
            .cloned()
        {
            let refresh = match self.voice.sources.get(&id) {
                None => true,
                Some(Ok(source)) => source.status == "processing",
                _ => false,
            };
            if refresh && clock >= self.voice.next_poll && self.voice.reading.as_ref() != Some(&id)
            {
                self.voice.next_poll = clock + 2.0;
                self.voice.reading = Some(id.clone());
                self.load(Page::Source(id, true));
                changed = true;
            }
            if refresh {
                tx.wake_at_key(VOICE_WAKE, self.voice.next_poll.max(clock + 0.1));
            }
        }
        if self.voice.created.is_some() {
            let until = *self.voice.created_until.get_or_insert(clock + 6.0);
            if clock >= until {
                self.voice.created = None;
                changed = true;
            } else {
                tx.wake_at(until);
            }
        }
        let playing = self
            .voice
            .attachment
            .as_ref()
            .and_then(|a| a.player.as_ref())
            .is_some_and(Player::is_playing)
            || matches!(&self.voice.playback, Some(Playback::Ready { player, .. }) if player.is_playing());
        if playing {
            tx.wake_at(clock + 0.12);
            changed = true;
        }
        changed
    }
}

fn receive<T>(rx: &Receiver<T>, failure: &str) -> Option<Result<T, String>> {
    match rx.try_recv() {
        Ok(value) => Some(Ok(value)),
        Err(mpsc::TryRecvError::Disconnected) => Some(Err(failure.into())),
        Err(mpsc::TryRecvError::Empty) => None,
    }
}

fn toggle(player: &Player) {
    if player.is_playing() {
        player.pause();
    } else {
        player.play();
    }
}

/// Record until stopped, then have the server write it down (`dictate.rs`). The recording is
/// a temporary file that is gone when this returns; the demo writes down invented words.
pub(crate) fn dictate(
    stop: &AtomicU8,
    demo: bool,
    config: Option<&Config>,
    meter: impl Fn(usize, f32),
    recorded: impl Fn(),
) -> Result<String, String> {
    let recording = record(stop, demo, meter)?;
    recorded();
    if demo {
        return Ok(messages::desktop_voice_mock_dictation().into());
    }
    let config = config.ok_or(messages::desktop_api_unreachable())?;
    let file = upload(config, &recording.path, "Diktat.wav".into(), recording.mime)?;
    api::Http::waiting(config.clone(), Duration::from_secs(90))
        .and_then(|http| http.transcribe(&file))
        .map_err(|error| error.one_line())
}

fn record(stop: &AtomicU8, demo: bool, meter: impl Fn(usize, f32)) -> Result<Attachment, String> {
    let config = AudioInputConfig::new(RATE as u32, 1);
    let (stream, feeder) = if demo {
        AudioInputStream::open_synthetic(config).map(|(stream, feeder)| (stream, Some(feeder)))
    } else {
        AudioInputStream::open(config).map(|stream| (stream, None))
    }
    .map_err(|error| match error {
        AudioInputError::PermissionDenied(_) => messages::desktop_voice_mic_permission_required(),
        _ => messages::desktop_voice_mic_open_failed(),
    })?;
    let started = Instant::now();
    let mut samples = Vec::new();
    let mut buffer = [0.0; 4800];
    loop {
        if let Some(feeder) = &feeder {
            feeder.push_sine(330.0, 0.1, 4800);
        }
        loop {
            let length = stream.try_read_samples(&mut buffer);
            samples.extend_from_slice(&buffer[..length]);
            if length < buffer.len() || samples.len() >= RATE * SECONDS {
                break;
            }
        }
        let elapsed = started.elapsed();
        if stop.load(Ordering::Relaxed) != 0
            || elapsed.as_secs() >= SECONDS as u64
            || samples.len() >= RATE * SECONDS
        {
            break;
        }
        if matches!(stream.state(), AudioInputState::DeviceLost(_)) {
            return Err(messages::desktop_voice_recording_failed().into());
        }
        meter(
            elapsed.as_secs() as usize,
            stream.peak_level().sqrt().min(1.0),
        );
        thread::sleep(Duration::from_millis(100));
    }
    stream.stop();
    if stop.load(Ordering::Relaxed) == 2 || samples.is_empty() {
        return Err(messages::desktop_voice_empty_recording().into());
    }
    samples.truncate(RATE * SECONDS);
    let mut temp = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile()
        .map_err(|_| messages::desktop_voice_recording_failed())?;
    write_wav(&samples, temp.as_file_mut()).map_err(|_| messages::desktop_voice_recording_failed())?;
    Ok(Attachment {
        id: Default::default(),
        name: RECORDING_NAME.into(),
        path: temp.path().into(),
        mime: "audio/wav",
        uploaded: None,
        player: None,
        _temp: Some(Arc::new(temp)),
    })
}

fn write_wav(samples: &[f32], mut out: impl Write) -> std::io::Result<()> {
    // Windowed-sinc low-pass before decimating 48 kHz to 16 kHz.
    const TAPS: usize = 63;
    const WING: usize = TAPS / 2;
    const CUTOFF: f32 = 6800.0 / RATE as f32;
    let kernel: [f32; TAPS] = std::array::from_fn(|i| {
        let offset = i as f32 - WING as f32;
        let phase = 2.0 * std::f32::consts::PI * offset;
        let sinc = if i == WING {
            2.0 * CUTOFF
        } else {
            (CUTOFF * phase).sin() / (phase / 2.0)
        };
        let window = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (TAPS - 1) as f32).cos();
        sinc * window
    });
    let gain = kernel.iter().sum::<f32>();
    let ratio = RATE / WAV_RATE;
    let bytes = (samples.len().div_ceil(ratio) * 2) as u32;
    out.write_all(b"RIFF")?; // i18n-ignore: WAV file signature
    out.write_all(&(36 + bytes).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?; // i18n-ignore: WAV file signature
    out.write_all(&16_u32.to_le_bytes())?;
    out.write_all(&1_u16.to_le_bytes())?;
    out.write_all(&1_u16.to_le_bytes())?;
    out.write_all(&(WAV_RATE as u32).to_le_bytes())?;
    out.write_all(&(WAV_RATE as u32 * 2).to_le_bytes())?;
    out.write_all(&2_u16.to_le_bytes())?;
    out.write_all(&16_u16.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&bytes.to_le_bytes())?;
    let mut out = std::io::BufWriter::new(out);
    for center in (0..samples.len()).step_by(ratio) {
        let sum: f32 = kernel
            .iter()
            .enumerate()
            .map(|(i, weight)| {
                let index = (center + i).saturating_sub(WING).min(samples.len() - 1);
                samples[index] * weight
            })
            .sum();
        let pcm = ((sum / gain).clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        out.write_all(&pcm.to_le_bytes())?;
    }
    out.flush()
}

fn transfer_client() -> Result<Client, String> {
    api::client_builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| messages::desktop_api_unreachable().into())
}

fn upload(config: &Config, path: &Path, name: String, mime: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Uploaded {
        id: String,
    }
    #[derive(Deserialize)]
    struct Reply {
        data: Option<Uploaded>,
        error: Option<api::ApiError>,
    }
    let failure = || messages::desktop_voice_upload_failed().to_string();
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .map_err(|_| failure())?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(messages::desktop_voice_file_too_large().into());
    }
    let part = multipart::Part::bytes(bytes)
        .file_name(name)
        .mime_str(mime)
        .map_err(|_| failure())?;
    let response = transfer_client()?
        .post(format!("{}/api/v1/files", config.url))
        .bearer_auth(&config.token)
        .multipart(multipart::Form::new().part("file", part))
        .send()
        .map_err(|_| failure())?;
    let reply: Reply = response.json().map_err(|_| failure())?;
    reply
        .data
        .map(|file| file.id)
        .ok_or_else(|| reply.error.map_or_else(failure, |error| error.one_line()))
}

fn download(config: &Config, id: &str) -> Result<NamedTempFile, String> {
    let failure = || messages::desktop_voice_unplayable().to_string();
    let response = transfer_client()?
        .get(format!("{}/api/v1/files/{id}?play=1", config.url))
        .bearer_auth(&config.token)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|_| failure())?;
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let suffix = match content_type {
        Some("audio/mpeg") => ".mp3",
        Some("audio/mp4") => ".m4a",
        Some("audio/ogg") => ".ogg",
        Some("audio/flac") => ".flac",
        Some("audio/webm") => ".webm",
        _ => ".wav",
    };
    let mut file = tempfile::Builder::new()
        .suffix(suffix)
        .tempfile()
        .map_err(|_| failure())?;
    let bytes = std::io::copy(&mut response.take(MAX_FILE + 1), file.as_file_mut())
        .map_err(|_| failure())?;
    if bytes == 0 || bytes > MAX_FILE {
        return Err(failure());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_is_mono_16khz_and_suppresses_high_frequencies() {
        fn encode(frequency: f32) -> Vec<u8> {
            let samples: Vec<_> = (0..4800)
                .map(|i| (std::f32::consts::TAU * frequency * i as f32 / RATE as f32).sin())
                .collect();
            let mut wav = Vec::new();
            write_wav(&samples, &mut wav).unwrap();
            wav
        }
        let low = encode(900.0);
        let high = encode(12_000.0);
        assert_eq!(&low[..4], b"RIFF"); // i18n-ignore: WAV file signature
        assert_eq!(&low[22..28], &[1, 0, 128, 62, 0, 0]);
        assert_eq!(low.len(), 44 + 1600 * 2);
        let peak = |wav: &[u8]| {
            wav[244..wav.len() - 200]
                .chunks_exact(2)
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
                .max()
                .unwrap()
        };
        assert!(peak(&low) > 30_000);
        assert!(peak(&high) < 500);
        assert!(44 + SECONDS as u64 * WAV_RATE as u64 * 2 < MAX_FILE);
    }
}
