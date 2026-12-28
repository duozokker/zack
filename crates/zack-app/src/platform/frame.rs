//! Where the window's own buttons sit, and how the sidebar and the panel keep clear of them.
//!
//! Three kinds of window exist. macOS puts the traffic lights over our content at the leading edge.
//! Windows and GNOME on Wayland put caption buttons over it at the trailing edge (or the leading one,
//! if the desktop says so). X11, KDE and full screen take nothing. Everything below follows from the
//! insets Rune reports, so no platform is named here.
use crate::state::State;
use crate::theme::Theme;
use rune::{ChromeInsets, ColorScheme, Titlebar, Tx};

/// The strip above the sidebar header. DESIGN_SYSTEM.md, layout.
const STRIP: f32 = 28.0;
/// Caption buttons need room for a pointer.
const CAPTION: f32 = 32.0;
/// The close button starts on the same line as the wordmark and the icons below it.
const LEFT: f32 = 16.0;
/// Where the lights end, in points of the window.
const LIGHTS: f32 = LEFT + 14.0;
/// From the top of the sidebar header to its highest button.
const HEAD: f32 = 10.0;
/// Space around the panel where nothing else needs it.
const MARGIN: f32 = 8.0;
/// The collapsed sidebar.
const RAIL: f32 = 52.0;

/// The titlebar we draw ourselves. The lights keep the same distance to the top as to the left.
pub fn titlebar() -> Titlebar {
    let height = if cfg!(target_os = "macos") {
        STRIP
    } else {
        CAPTION
    };
    Titlebar::new(height).traffic_lights(LEFT, LEFT)
}

/// What the system draws on our window follows our theme, not the system's: caption buttons, menus,
/// the edge of the window.
pub fn scheme(theme: Theme) -> ColorScheme {
    if theme.is_dark() {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

pub fn dress(s: &mut State, tx: &mut Tx) {
    let now = scheme(s.t.theme);
    if s.shell.scheme.replace(now).is_some_and(|old| old != now) {
        tx.set_color_scheme(now);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Free space above everything: the menu bar macOS shows over a full screen window.
    pub down: f32,
    /// Free space above the sidebar header, for buttons at the leading edge.
    pub strip: f32,
    /// Width of the collapsed sidebar.
    pub rail: f32,
    /// Free space above the panel, for buttons at the trailing edge.
    pub top: f32,
}
impl Frame {
    /// `zoom` is the size of one of our points in points of the window.
    pub fn new(i: ChromeInsets, zoom: f32) -> Self {
        let (lead, trail) = (i.leading > 0.0, i.trailing > 0.0);
        Self {
            down: i.top,
            // The buttons keep their size when we get smaller. The first button of the collapsed
            // sidebar starts `HEAD` below the strip, and stays `MARGIN` away from the lights.
            strip: if lead {
                i.height.max((LIGHTS + MARGIN) / zoom - HEAD)
            } else {
                0.0
            },
            // As much space right of the buttons as left of them.
            rail: if lead {
                RAIL.max(i.leading + LEFT)
            } else {
                RAIL
            },
            top: if trail { i.height.max(MARGIN) } else { MARGIN },
        }
    }
}

/// Insets as another platform would report them, for snapshots and tests on this one.
/// `ZACK_FRAME=macos zack-app --mock --chrome --snap out.png`
pub fn pretend(name: &str) -> Option<ChromeInsets> {
    let mut i = ChromeInsets::default();
    match name {
        // Three 14 point lights, 23 apart.
        "macos" => (i.leading, i.height) = (LEFT + 60.0, STRIP),
        "windows" => (i.trailing, i.height) = (138.0, CAPTION),
        "gnome" => (i.trailing, i.height) = (44.0, CAPTION),
        "native" => {}
        _ => return None,
    }
    Some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(name: &str) -> Frame {
        Frame::new(pretend(name).unwrap(), 1.0)
    }

    #[test]
    fn a_native_frame_and_full_screen_change_nothing() {
        let plain = Frame {
            down: 0.0,
            strip: 0.0,
            rail: RAIL,
            top: MARGIN,
        };
        assert_eq!(frame("native"), plain);
        // Full screen keeps the height but has no buttons, and shows the menu bar on demand.
        let mut full = ChromeInsets::default();
        (full.height, full.top) = (STRIP, 38.0);
        assert_eq!(
            Frame::new(full, 1.0),
            Frame {
                down: 38.0,
                ..plain
            }
        );
    }
    #[test]
    fn lights_move_the_sidebar_and_captions_move_the_panel() {
        let mac = frame("macos");
        assert_eq!((mac.strip, mac.top), (STRIP, MARGIN));
        // The collapsed rail holds the lights with equal space on both sides.
        assert_eq!(mac.rail, LEFT + 60.0 + LEFT);
        for name in ["windows", "gnome"] {
            let f = frame(name);
            assert_eq!((f.strip, f.top, f.rail), (0.0, CAPTION, RAIL), "{name}");
        }
    }
}
