//! The window comes back where it was, at the size and zoom it had.
use crate::state::State;
use rune::{Tx, WindowPlacement};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

/// How far the interface can be scaled, as a browser does it.
const STEPS: [f32; 7] = [0.8, 0.9, 1.0, 1.1, 1.25, 1.4, 1.6];
const NORMAL: usize = 2;
/// A window being dragged reports every step. Only where it stops is worth a write.
const SETTLE: f64 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zoom(usize);
impl Default for Zoom {
    fn default() -> Self {
        Self(NORMAL)
    }
}
impl Zoom {
    pub fn factor(self) -> f32 {
        STEPS[self.0.min(STEPS.len() - 1)]
    }
    fn step(self, by: i32) -> Self {
        match by {
            0 => Self::default(),
            _ => Self(
                self.0
                    .saturating_add_signed(by as isize)
                    .min(STEPS.len() - 1),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Saved {
    position: (i32, i32),
    size: (u32, u32),
    scale: f64,
    maximized: bool,
    #[serde(default)]
    zoom: Zoom,
}

#[derive(Clone, Debug, Default)]
pub struct Place {
    file: Option<PathBuf>,
    saved: Option<Saved>,
    /// Something changed and is not on disk yet. The clock it changed at, once a poll has seen it.
    dirty: Option<Option<f64>>,
}
impl Place {
    pub fn load(dir: Option<PathBuf>) -> Self {
        let file = dir.map(|d| d.join("window.json"));
        let saved = file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
            // A tiny window or an odd scale means the file is broken. Start fresh.
            .filter(|s| s.size.0 >= 400 && s.size.1 >= 300 && (0.5..=8.0).contains(&s.scale));
        Self {
            file,
            saved,
            dirty: None,
        }
    }
    pub fn placement(&self) -> Option<WindowPlacement> {
        self.saved.map(|s| WindowPlacement {
            position: s.position,
            content_size: s.size,
            scale: s.scale,
            maximized: s.maximized,
            ..WindowPlacement::default()
        })
    }
    pub fn zoom(&self) -> Zoom {
        self.saved.map(|s| s.zoom).unwrap_or_default()
    }
    /// Position and size of a new window that would not fit on the screen, in the middle of what is
    /// free there. Windows opens it as large as asked and lets it stick out, at 150 % on a usual
    /// screen with its close button. One a person put somewhere stays if it has the room.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn fit(&self, p: &WindowPlacement) -> Option<((i32, i32), (f32, f32))> {
        const EDGE: f64 = 16.0;
        let ((left, top), (wide, high)) = p.work_area?;
        let (w, h) = p.content_size;
        let small = w <= wide && h <= high;
        if p.maximized || p.full_screen || p.minimized || p.scale <= 0.0 {
            return None;
        }
        let end = |at: i32, size: u32| i64::from(at) + i64::from(size);
        let inside = p.position.0 >= left
            && p.position.1 >= top
            && end(p.position.0, w) <= end(left, wide)
            && end(p.position.1, h) <= end(top, high);
        if small && (inside || self.saved.is_some()) {
            return None;
        }
        let edge = (2.0 * EDGE * p.scale) as u32;
        let (w, h) = (
            w.min(wide.saturating_sub(edge)),
            h.min(high.saturating_sub(edge)),
        );
        let middle = |at: i32, room: u32, size: u32| at + (room.saturating_sub(size) / 2) as i32;
        let points = |size: u32| (f64::from(size) / p.scale) as f32;
        Some((
            (middle(left, wide, w), middle(top, high, h)),
            (points(w), points(h)),
        ))
    }
    fn note(&mut self, p: WindowPlacement, zoom: Zoom) {
        // Full screen is a visit, not a place.
        if p.minimized || p.full_screen {
            return;
        }
        // Maximized: keep the frame the window shrinks back to.
        let (position, size) = p.restore.unwrap_or((p.position, p.content_size));
        let next = Saved {
            position,
            size,
            scale: p.scale,
            maximized: p.maximized,
            zoom,
        };
        if self.saved != Some(next) {
            self.saved = Some(next);
            self.dirty = Some(None);
        }
    }
    fn write(&mut self) {
        self.dirty = None;
        let (Some(file), Some(saved)) = (&self.file, &self.saved) else {
            return;
        };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(file, serde_json::to_vec(saved)?)
        };
        if let Err(e) = write() {
            tracing::warn!("window place not saved: {e}");
        }
    }
}

pub fn moved(s: &mut State, p: WindowPlacement, tx: &mut Tx) -> bool {
    let zoom = s.shell.zoom;
    s.shell.place.note(p, zoom);
    if s.shell.place.dirty.is_some() {
        tx.wake_after(Duration::from_secs_f64(SETTLE));
    }
    // Nothing on screen changed.
    false
}
pub(super) fn poll(s: &mut State, now: f64) {
    match s.shell.place.dirty {
        Some(None) => s.shell.place.dirty = Some(Some(now)),
        Some(Some(at)) if now - at >= SETTLE => s.shell.place.write(),
        _ => {}
    }
}
/// The last word before the app ends. Wayland never reports a move, so ask once.
pub(super) fn save(s: &mut State) {
    let zoom = s.shell.zoom;
    if let Some(p) = s.shell.window.as_ref().and_then(|w| w.placement()) {
        s.shell.place.note(p, zoom);
    }
    s.shell.place.write();
}
/// 1 larger, -1 smaller, 0 back to normal.
pub fn zoom(s: &mut State, by: i32, tx: &mut Tx) {
    tx.instant();
    s.shell.zoom = s.shell.zoom.step(by);
    if let Some(saved) = &mut s.shell.place.saved {
        saved.zoom = s.shell.zoom;
        s.shell.place.write();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        std::env::temp_dir().join(format!("zack-window-{}", uuid::Uuid::new_v4()))
    }
    fn at(x: i32) -> WindowPlacement {
        WindowPlacement {
            position: (x, 40),
            content_size: (1200, 800),
            scale: 2.0,
            ..Default::default()
        }
    }

    #[test]
    fn a_window_larger_than_the_screen_gets_the_room_there_is() {
        let p = WindowPlacement {
            position: (163, 153),
            content_size: (2160, 1350),
            scale: 1.5,
            work_area: Some(((0, 0), (1920, 1008))),
            ..Default::default()
        };
        let new = Place::default();
        assert_eq!(new.fit(&p), Some(((24, 24), (1248.0, 640.0))));
        let fits = WindowPlacement {
            content_size: (1440, 900),
            ..p
        };
        // It sticks out at the bottom. Where a person left it so, it stays.
        assert_eq!(new.fit(&fits), Some(((240, 54), (960.0, 600.0))));
        let mut left = Place::default();
        left.note(fits, Zoom::default());
        assert_eq!(left.fit(&fits), None);
        assert!(left.fit(&p).is_some());
        let max = WindowPlacement {
            maximized: true,
            ..p
        };
        assert_eq!(new.fit(&max), None);
    }
    #[test]
    fn a_window_comes_back_where_it_was() {
        let dir = dir();
        let mut p = Place::load(Some(dir.clone()));
        assert!(p.placement().is_none());
        p.note(at(100), Zoom(4));
        p.write();
        let back = Place::load(Some(dir.clone()));
        let was = back.placement().unwrap();
        assert_eq!((was.position, was.content_size), ((100, 40), (1200, 800)));
        assert_eq!(back.zoom().factor(), 1.25);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn full_screen_and_the_dock_are_not_places() {
        let mut p = Place::default();
        p.note(at(100), Zoom::default());
        for away in [
            WindowPlacement {
                full_screen: true,
                ..at(0)
            },
            WindowPlacement {
                minimized: true,
                ..at(0)
            },
        ] {
            p.note(away, Zoom::default());
        }
        assert_eq!(p.placement().unwrap().position, (100, 40));
        // Maximized remembers the frame below it.
        let big = WindowPlacement {
            maximized: true,
            restore: Some(((70, 80), (1000, 700))),
            ..at(0)
        };
        p.note(big, Zoom::default());
        let back = p.placement().unwrap();
        assert!(back.maximized && back.position == (70, 80));
    }
    #[test]
    fn a_broken_file_starts_fresh() {
        let dir = dir();
        std::fs::create_dir_all(&dir).unwrap();
        for text in [
            "{",
            r#"{"position":[0,0],"size":[3,3],"scale":1,"maximized":false}"#,
        ] {
            std::fs::write(dir.join("window.json"), text).unwrap();
            assert!(
                Place::load(Some(dir.clone())).placement().is_none(),
                "{text}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn zoom_stays_in_range() {
        let mut z = Zoom::default();
        for _ in 0..20 {
            z = z.step(1);
        }
        assert_eq!(z.factor(), 1.6);
        for _ in 0..20 {
            z = z.step(-1);
        }
        assert_eq!(z.factor(), 0.8);
        assert_eq!(z.step(0).factor(), 1.0);
    }
}
