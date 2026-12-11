use rune::{AudioClip, AudioClipPlayer};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const SPRITE_WAV: &[u8] = include_bytes!("../assets/sound/zack-ui.wav");
const PALETTE_JSON: &str = include_str!("../assets/sound/palette.json");

pub const ROLE_COOLDOWN: Duration = Duration::from_millis(150);
pub const TACTILE_COOLDOWN: Duration = Duration::from_millis(80);
const MAX_VOICES: usize = 2;

static ACTIVE_VOICES: AtomicUsize = AtomicUsize::new(0);
static LOADED_PALETTE: OnceLock<Option<LoadedPalette>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Preferences {
    pub sounds: bool,
    pub notifications: bool,
    /// "Darstellung": Glut im Glas, or plain dark or light.
    pub look: crate::theme::Appearance,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            sounds: true,
            notifications: true,
            look: crate::theme::Appearance::Glut,
        }
    }
}

#[derive(Deserialize)]
struct RawPreferences {
    sounds: Option<bool>,
    completion_sound: Option<bool>,
    copy_sound: Option<bool>,
    notifications: Option<bool>,
    look: Option<String>,
}

impl<'de> Deserialize<'de> for Preferences {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawPreferences::deserialize(deserializer)?;
        Ok(Self::from_raw(raw))
    }
}

impl Preferences {
    fn from_raw(raw: RawPreferences) -> Self {
        let sounds = match raw.sounds {
            Some(value) => value,
            // Legacy copy opt-out wins even when completion_sound was on.
            None => raw.copy_sound != Some(false),
        };
        Self {
            sounds,
            notifications: raw.notifications.unwrap_or(true),
            look: raw.look.as_deref().map_or_else(Default::default, crate::theme::Appearance::parse),
        }
    }

    pub fn load() -> Self {
        crate::config::dir()
            .ok()
            .map(|dir| Self::load_from(&dir))
            .unwrap_or_default()
    }

    pub fn load_from(dir: &Path) -> Self {
        let Ok(bytes) = std::fs::read(dir.join("desktop-preferences.json")) else {
            return Self::default();
        };
        let Ok(raw) = serde_json::from_slice::<RawPreferences>(&bytes) else {
            return Self::default();
        };
        let needs_migration =
            raw.sounds.is_none() || raw.completion_sound.is_some() || raw.copy_sound.is_some();
        let prefs = Self::from_raw(raw);
        if needs_migration {
            let _ = prefs.save_to(dir);
        }
        prefs
    }

    pub fn save(self) -> io::Result<()> {
        let dir = crate::config::dir()?;
        self.save_to(&dir)
    }

    pub fn save_to(self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut file, &self)?;
        file.as_file().sync_all()?;
        file.persist(dir.join("desktop-preferences.json"))?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sound {
    Press,
    Toggle,
    Complete,
    Clear,
    Drop,
    Copy,
    Success,
    Error,
}

impl Sound {
    pub fn role_name(self) -> &'static str {
        match self {
            Self::Press => "press",
            Self::Toggle => "toggle",
            Self::Complete => "complete",
            Self::Clear => "clear",
            Self::Drop => "drop",
            Self::Copy => "copy",
            Self::Success => "success",
            Self::Error => "error",
        }
    }

    fn is_tactile(self) -> bool {
        matches!(
            self,
            Self::Press | Self::Toggle | Self::Complete | Self::Clear | Self::Drop
        )
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PaletteFile {
    map: HashMap<String, Vec<f64>>,
    gains: HashMap<String, f32>,
    #[serde(default)]
    detune_cents: HashMap<String, f32>,
}

struct RoleSpec {
    slices: Vec<(f64, f64)>,
    gain: f32,
    detune_cents: f32,
}

struct LoadedPalette {
    sample_rate: u32,
    samples: Vec<f32>,
    roles: HashMap<Sound, RoleSpec>,
}

fn decode_pcm16_mono_wav(bytes: &[u8]) -> Option<(u32, Vec<f32>)> {
    // i18n-ignore: WAV file signature bytes
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut offset = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits_per_sample = 0u16;
    let mut data_slice: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        offset += 8;
        if offset + size > bytes.len() {
            return None;
        }
        let chunk = &bytes[offset..offset + size];
        if id == b"fmt " && chunk.len() >= 16 {
            let format_tag = u16::from_le_bytes(chunk[0..2].try_into().ok()?);
            if format_tag != 1 {
                return None;
            }
            channels = u16::from_le_bytes(chunk[2..4].try_into().ok()?);
            sample_rate = u32::from_le_bytes(chunk[4..8].try_into().ok()?);
            bits_per_sample = u16::from_le_bytes(chunk[14..16].try_into().ok()?);
        } else if id == b"data" {
            data_slice = Some(chunk);
        }
        offset += size + (size & 1);
    }

    if sample_rate == 0 || channels == 0 || bits_per_sample != 16 {
        return None;
    }
    let data = data_slice?;
    let frame_bytes = 2 * channels as usize;
    let mut out = Vec::with_capacity(data.len() / frame_bytes);
    for frame in data.chunks_exact(frame_bytes) {
        let mut sum = 0.0f32;
        for ch in 0..channels as usize {
            let sample = i16::from_le_bytes([frame[ch * 2], frame[ch * 2 + 1]]);
            sum += sample as f32 / 32768.0;
        }
        out.push(sum / channels as f32);
    }
    Some((sample_rate, out))
}

fn parse_role(name: &str) -> Option<Sound> {
    let base = match name.rsplit_once('_') {
        Some((prefix, suffix)) if suffix.chars().all(|c| c.is_ascii_digit()) => prefix,
        _ => name,
    };
    match base {
        "press" => Some(Sound::Press),
        "toggle" => Some(Sound::Toggle),
        "complete" => Some(Sound::Complete),
        "clear" => Some(Sound::Clear),
        "drop" => Some(Sound::Drop),
        "copy" => Some(Sound::Copy),
        "success" => Some(Sound::Success),
        "error" => Some(Sound::Error),
        _ => None,
    }
}

fn load_palette() -> Option<LoadedPalette> {
    let (sample_rate, samples) = decode_pcm16_mono_wav(SPRITE_WAV)?;
    let file: PaletteFile = serde_json::from_str(PALETTE_JSON).ok()?;

    let mut entries: Vec<(&String, &Vec<f64>)> = file.map.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));

    let mut grouped: HashMap<Sound, Vec<(f64, f64)>> = HashMap::new();
    for (name, slice) in entries {
        if slice.len() >= 2
            && let Some(role) = parse_role(name)
        {
            grouped.entry(role).or_default().push((slice[0], slice[1]));
        }
    }

    let mut roles = HashMap::new();
    for (role, slices) in grouped {
        let key = role.role_name();
        let gain = file.gains.get(key).copied().unwrap_or(0.08);
        let detune_cents = file.detune_cents.get(key).copied().unwrap_or(0.0);
        roles.insert(
            role,
            RoleSpec {
                slices,
                gain,
                detune_cents,
            },
        );
    }

    Some(LoadedPalette {
        sample_rate,
        samples,
        roles,
    })
}

fn palette() -> Option<&'static LoadedPalette> {
    LOADED_PALETTE.get_or_init(load_palette).as_ref()
}

pub fn pick_variant(n: usize, last: Option<usize>, unit: f64) -> usize {
    if n <= 1 {
        return 0;
    }
    let skip = last.filter(|&index| index < n);
    let pool = if skip.is_some() { n - 1 } else { n };
    let clamped = unit.clamp(0.0, 0.999_999);
    let mut index = ((clamped * pool as f64) as usize).min(pool - 1);
    if let Some(prev) = skip
        && index >= prev
    {
        index += 1;
    }
    index
}

fn render_slice(pal: &LoadedPalette, role: Sound, variant: usize, rate: f64) -> Option<(u32, Vec<f32>)> {
    let spec = pal.roles.get(&role)?;
    let (offset_ms, duration_ms) = *spec.slices.get(variant)?;
    let sr = pal.sample_rate as f64;
    let start = ((offset_ms / 1000.0) * sr).round() as usize;
    let end = (((offset_ms + duration_ms) / 1000.0) * sr)
        .round()
        .min(pal.samples.len() as f64) as usize;
    if start >= end || end > pal.samples.len() {
        return None;
    }
    let raw = &pal.samples[start..end];
    let gain = spec.gain;

    if (rate - 1.0).abs() < 1e-4 {
        let scaled = raw.iter().map(|&s| s * gain).collect();
        return Some((pal.sample_rate, scaled));
    }

    let out_len = ((raw.len() as f64) / rate).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * rate;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = raw.get(idx).copied().unwrap_or(0.0);
        let b = raw.get(idx + 1).copied().unwrap_or(a);
        out.push((a + (b - a) * frac) * gain);
    }
    Some((pal.sample_rate, out))
}

struct VoiceGuard;

impl Drop for VoiceGuard {
    fn drop(&mut self) {
        ACTIVE_VOICES.fetch_sub(1, Ordering::AcqRel);
    }
}

fn acquire_voice() -> Option<VoiceGuard> {
    let mut current = ACTIVE_VOICES.load(Ordering::Acquire);
    while current < MAX_VOICES {
        match ACTIVE_VOICES.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return Some(VoiceGuard),
            Err(observed) => current = observed,
        }
    }
    None
}

/// Shared playback gate observed by background audio workers.
///
/// Closing the gate (mute, focus loss, or reduced motion) invalidates any
/// in-flight ticket before `AudioClipPlayer::play()` starts and wakes active
/// playback workers so they stop their player immediately.
pub(crate) struct PlaybackGate {
    enabled: AtomicBool,
    focused: AtomicBool,
    reduced_motion: AtomicBool,
    generation: AtomicU64,
    wait_mu: Mutex<()>,
    wait_cv: Condvar,
}

impl PlaybackGate {
    fn new(enabled: bool, focused: bool) -> Self {
        Self {
            enabled: AtomicBool::new(enabled),
            focused: AtomicBool::new(focused),
            reduced_motion: AtomicBool::new(false),
            generation: AtomicU64::new(1),
            wait_mu: Mutex::new(()),
            wait_cv: Condvar::new(),
        }
    }

    fn is_open(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
            && self.focused.load(Ordering::Acquire)
            && !self.reduced_motion.load(Ordering::Acquire)
    }

    fn update(&self, enabled: Option<bool>, focused: Option<bool>, reduced_motion: Option<bool>) {
        let _guard = self.wait_mu.lock().unwrap_or_else(|e| e.into_inner());
        let was_open = self.is_open();
        if let Some(v) = enabled {
            self.enabled.store(v, Ordering::Release);
        }
        if let Some(v) = focused {
            self.focused.store(v, Ordering::Release);
        }
        if let Some(v) = reduced_motion {
            self.reduced_motion.store(v, Ordering::Release);
        }
        if was_open && !self.is_open() {
            self.generation.fetch_add(1, Ordering::AcqRel);
            self.wait_cv.notify_all();
        }
    }

    fn acquire_ticket(&self) -> Option<u64> {
        let _guard = self.wait_mu.lock().unwrap_or_else(|e| e.into_inner());
        self.is_open()
            .then(|| self.generation.load(Ordering::Acquire))
    }

    fn ticket_valid(&self, ticket: u64) -> bool {
        self.is_open() && self.generation.load(Ordering::Acquire) == ticket
    }

    /// Waits until `duration` elapses or the gate invalidates `ticket`.
    /// Returns `true` when closed early, `false` when the clip finished normally.
    fn wait_until_done_or_closed(&self, ticket: u64, duration: Duration) -> bool {
        let mut guard = self.wait_mu.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = Instant::now() + duration;
        while self.ticket_valid(ticket) {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (next_guard, result) = self
                .wait_cv
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|e| e.into_inner());
            guard = next_guard;
            if result.timed_out() {
                break;
            }
        }
        !self.ticket_valid(ticket)
    }
}

trait PlaybackHandle {
    fn duration(&self) -> Duration;
    fn play(&self);
    fn stop(&self);
}

impl PlaybackHandle for AudioClipPlayer {
    fn duration(&self) -> Duration {
        AudioClipPlayer::duration(self)
    }
    fn play(&self) {
        AudioClipPlayer::play(self);
    }
    fn stop(&self) {
        AudioClipPlayer::stop(self);
    }
}

fn play_with_gate<P, F>(gate: &PlaybackGate, ticket: u64, open: F)
where
    P: PlaybackHandle,
    F: FnOnce() -> Option<P>,
{
    if !gate.ticket_valid(ticket) {
        return;
    }
    let Some(player) = open() else {
        return;
    };
    // Recheck after opening the audio device, holding the gate lock through
    // `play()` so a mute, focus loss or reduced-motion change cannot slip in
    // between the check and the start.
    {
        let _guard = gate.wait_mu.lock().unwrap_or_else(|e| e.into_inner());
        if !gate.ticket_valid(ticket) {
            return;
        }
        player.play();
    }
    let wait = player.duration() + Duration::from_millis(80);
    if gate.wait_until_done_or_closed(ticket, wait) {
        player.stop();
    }
}

fn spawn_playback(sample_rate: u32, samples: Vec<f32>, gate: Arc<PlaybackGate>, ticket: u64) {
    let Some(guard) = acquire_voice() else {
        return;
    };
    let _ = rune::task::spawn("zack-feedback-sound", move || {
        let _guard = guard;
        play_with_gate(&gate, ticket, move || {
            let clip = AudioClip::from_pcm_f32(sample_rate, 1, samples).ok()?;
            AudioClipPlayer::open(clip).ok()
        });
    });
}

pub struct SoundEngine {
    last_role: HashMap<Sound, Instant>,
    last_tactile: Option<Instant>,
    last_variant: HashMap<Sound, usize>,
    rng: u64,
    interacted: bool,
    gate: Arc<PlaybackGate>,
    #[cfg(test)]
    pub log: Vec<Sound>,
}

impl Default for SoundEngine {
    fn default() -> Self {
        Self {
            last_role: HashMap::new(),
            last_tactile: None,
            last_variant: HashMap::new(),
            rng: 0x9E37_79B9_7F4A_7C15,
            interacted: false,
            gate: Arc::new(PlaybackGate::new(true, true)),
            #[cfg(test)]
            log: Vec::new(),
        }
    }
}

impl SoundEngine {
    pub fn note_interaction(&mut self) {
        self.interacted = true;
    }

    pub fn sync_gate(&self, enabled: bool, focused: bool) {
        self.gate.update(Some(enabled), Some(focused), None);
    }

    pub fn set_reduced_motion(&self, reduced: bool) {
        self.gate.update(None, None, Some(reduced));
    }

    pub fn is_reduced_motion(&self) -> bool {
        self.gate.reduced_motion.load(Ordering::Acquire)
    }

    fn next_unit(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        ((x >> 11) as f64) / ((1u64 << 53) as f64)
    }

    /// Evaluates all gates (preference, first interaction, focus, reduced motion,
    /// cooldowns) and renders the exact PCM slice when permitted.
    pub fn trigger_at(
        &mut self,
        sound: Sound,
        enabled: bool,
        focused: bool,
        now: Instant,
    ) -> Option<(u32, Vec<f32>)> {
        self.sync_gate(enabled, focused);
        if !enabled || !self.interacted || !focused || self.is_reduced_motion() {
            return None;
        }
        if let Some(prev) = self.last_role.get(&sound)
            && now.saturating_duration_since(*prev) < ROLE_COOLDOWN
        {
            return None;
        }
        if sound.is_tactile()
            && let Some(prev) = self.last_tactile
            && now.saturating_duration_since(prev) < TACTILE_COOLDOWN
        {
            return None;
        }

        let pal = palette()?;
        let spec = pal.roles.get(&sound)?;
        let count = spec.slices.len();
        let unit = self.next_unit();
        let variant = pick_variant(count, self.last_variant.get(&sound).copied(), unit);
        let rate = if spec.detune_cents > 0.0 {
            let shift = (self.next_unit() * 2.0 - 1.0) * f64::from(spec.detune_cents);
            2.0_f64.powf(shift / 1200.0)
        } else {
            1.0
        };
        let rendered = render_slice(pal, sound, variant, rate)?;

        self.last_role.insert(sound, now);
        if sound.is_tactile() {
            self.last_tactile = Some(now);
        }
        self.last_variant.insert(sound, variant);
        #[cfg(test)]
        self.log.push(sound);
        Some(rendered)
    }

    pub fn play(&mut self, sound: Sound, enabled: bool, focused: bool, mock: bool) -> bool {
        let Some((sample_rate, samples)) = self.trigger_at(sound, enabled, focused, Instant::now())
        else {
            return false;
        };
        if !mock {
            if let Some(ticket) = self.gate.acquire_ticket() {
                spawn_playback(sample_rate, samples, Arc::clone(&self.gate), ticket);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_palette_decodes_all_roles() {
        let pal = palette().expect("embedded zack-ui.wav and palette.json must decode");
        assert_eq!(pal.sample_rate, 24_000);
        assert!(!pal.samples.is_empty());

        for role in [
            Sound::Press,
            Sound::Toggle,
            Sound::Complete,
            Sound::Clear,
            Sound::Drop,
            Sound::Copy,
            Sound::Success,
            Sound::Error,
        ] {
            let (sr, rendered) = render_slice(pal, role, 0, 1.0).expect("role slice renders");
            assert_eq!(sr, 24_000);
            assert!(!rendered.is_empty());
            let peak = rendered
                .iter()
                .map(|s| s.abs())
                .fold(0.0f32, f32::max);
            assert!(peak.is_finite() && peak > 0.01 && peak < 0.2, "{role:?} peak {peak}");
        }
    }

    #[test]
    fn preferences_default_on_and_migrate_legacy_opt_out() {
        assert!(Preferences::default().sounds);

        let dir = tempfile::tempdir().unwrap();
        let saved = Preferences {
            sounds: false,
            notifications: true,
            look: crate::theme::Appearance::Light,
        };
        saved.save_to(dir.path()).unwrap();
        assert_eq!(Preferences::load_from(dir.path()), saved);

        // Legacy copy opt-out wins even when completion_sound was true, and persists migrated schema once
        let path = dir.path().join("desktop-preferences.json");
        std::fs::write(
            &path,
            r#"{"completion_sound":true,"copy_sound":false,"notifications":true}"#,
        )
        .unwrap();
        assert!(!Preferences::load_from(dir.path()).sounds);
        let migrated = std::fs::read_to_string(&path).unwrap();
        assert!(
            migrated.contains(r#""sounds":false"#) && !migrated.contains("copy_sound"),
            "expected migrated file without legacy keys, got: {migrated}"
        );

        // Legacy default (copy_sound: true, completion_sound: false) becomes enabled and migrates
        std::fs::write(
            &path,
            r#"{"completion_sound":false,"copy_sound":true,"notifications":true}"#,
        )
        .unwrap();
        assert!(Preferences::load_from(dir.path()).sounds);
        let migrated_on = std::fs::read_to_string(&path).unwrap();
        assert!(
            migrated_on.contains(r#""sounds":true"#) && !migrated_on.contains("copy_sound"),
            "expected migrated file without legacy keys, got: {migrated_on}"
        );
    }

    #[test]
    fn sound_engine_respects_gates_and_cooldowns() {
        let mut engine = SoundEngine::default();
        let t0 = Instant::now();

        // Silent before first interaction
        assert!(engine.trigger_at(Sound::Press, true, true, t0).is_none());
        assert!(engine.log.is_empty());

        engine.note_interaction();

        // Silent when disabled, unfocused, or reduced motion is active
        assert!(engine.trigger_at(Sound::Press, false, true, t0).is_none());
        assert!(engine.trigger_at(Sound::Press, true, false, t0).is_none());
        engine.set_reduced_motion(true);
        assert!(engine.trigger_at(Sound::Press, true, true, t0).is_none());
        engine.set_reduced_motion(false);

        // Plays once allowed
        assert!(engine.trigger_at(Sound::Press, true, true, t0).is_some());
        // Same-role rapid repeat within 150 ms is dropped
        assert!(
            engine
                .trigger_at(Sound::Press, true, true, t0 + Duration::from_millis(140))
                .is_none()
        );
        // Outcome cue (Success/Error/Copy) is allowed immediately after Press
        assert!(
            engine
                .trigger_at(Sound::Success, true, true, t0 + Duration::from_millis(20))
                .is_some()
        );
        // After 150 ms Press plays again
        assert!(
            engine
                .trigger_at(Sound::Press, true, true, t0 + Duration::from_millis(160))
                .is_some()
        );
        assert_eq!(engine.log, vec![Sound::Press, Sound::Success, Sound::Press]);

        // closing the gate while the audio device is opening prevents play() from starting
        struct FakePlayer {
            dur: Duration,
            played: Arc<AtomicBool>,
            stopped: Arc<AtomicBool>,
            started_tx: Mutex<Option<std::sync::mpsc::Sender<()>>>,
        }
        impl PlaybackHandle for FakePlayer {
            fn duration(&self) -> Duration {
                self.dur
            }
            fn play(&self) {
                self.played.store(true, Ordering::Release);
                if let Some(tx) = self.started_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
            }
            fn stop(&self) {
                self.stopped.store(true, Ordering::Release);
            }
        }

        for close_reason in ["mute", "blur", "reduced_motion"] {
            let gate = Arc::new(PlaybackGate::new(true, true));
            let ticket = gate.acquire_ticket().expect("gate open");
            let played = Arc::new(AtomicBool::new(false));
            let stopped = Arc::new(AtomicBool::new(false));
            let gate_in_open = Arc::clone(&gate);
            let p_flag = Arc::clone(&played);
            let s_flag = Arc::clone(&stopped);
            play_with_gate(&gate, ticket, move || {
                match close_reason {
                    "mute" => gate_in_open.update(Some(false), None, None),
                    "blur" => gate_in_open.update(None, Some(false), None),
                    _ => gate_in_open.update(None, None, Some(true)),
                }
                Some(FakePlayer {
                    dur: Duration::from_secs(2),
                    played: p_flag,
                    stopped: s_flag,
                    started_tx: Mutex::new(None),
                })
            });
            assert!(
                !played.load(Ordering::Acquire),
                "{close_reason}: play() must not start when gate closed during device open"
            );
        }

        // closing the gate while a player is active stops it immediately
        for close_reason in ["mute", "blur", "reduced_motion"] {
            let gate = Arc::new(PlaybackGate::new(true, true));
            let ticket = gate.acquire_ticket().expect("gate open");
            let played = Arc::new(AtomicBool::new(false));
            let stopped = Arc::new(AtomicBool::new(false));
            let (tx, rx) = std::sync::mpsc::channel();
            let worker_gate = Arc::clone(&gate);
            let p_flag = Arc::clone(&played);
            let s_flag = Arc::clone(&stopped);
            let start = Instant::now();
            let handle = std::thread::spawn(move || {
                play_with_gate(&worker_gate, ticket, move || {
                    Some(FakePlayer {
                        dur: Duration::from_secs(5),
                        played: p_flag,
                        stopped: s_flag,
                        started_tx: Mutex::new(Some(tx)),
                    })
                });
            });
            rx.recv_timeout(Duration::from_secs(1))
                .expect("player started");
            match close_reason {
                "mute" => gate.update(Some(false), None, None),
                "blur" => gate.update(None, Some(false), None),
                _ => gate.update(None, None, Some(true)),
            }
            handle.join().expect("worker joined");
            assert!(played.load(Ordering::Acquire));
            assert!(
                stopped.load(Ordering::Acquire),
                "{close_reason}: active player must be stopped when gate closes"
            );
            assert!(
                start.elapsed() < Duration::from_millis(500),
                "{close_reason}: worker waited instead of stopping immediately"
            );
        }
    }

    #[test]
    fn pick_variant_never_repeats_immediately() {
        for last in 0..3 {
            for unit in [0.0, 0.25, 0.5, 0.75, 0.99] {
                let next = pick_variant(3, Some(last), unit);
                assert_ne!(next, last);
                assert!(next < 3);
            }
        }
    }
}
