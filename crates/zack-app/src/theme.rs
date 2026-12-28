//! Design tokens of Zack v2, the only place in the app that knows a raw color.
//! Values are the measured table in `design/DESIGN_SYSTEM.md` §1 and `design/approved.html`.
use rune::{Color, Shadow};

fn c(rgb: u32) -> Color {
    Color::srgb(rgb)
}
fn a(rgb: u32, alpha: f32) -> Color {
    Color::srgb(rgb).alpha(alpha)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theme {
    Light,
    Dark,
    Black,
    Glass,
}
impl Theme {
    pub const ALL: [Theme; 4] = [Theme::Light, Theme::Dark, Theme::Black, Theme::Glass];
    pub fn name(self) -> &'static str {
        match self {
            Theme::Light => "Pure Light",
            Theme::Dark => "Obsidian Dark",
            Theme::Black => "True Black",
            Theme::Glass => "Subtle Glass",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
            Theme::Black => "black",
            Theme::Glass => "glass",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == s)
    }
    pub fn is_dark(self) -> bool {
        self != Theme::Light
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Accent {
    Steel,
    Ember,
    Cobalt,
    Emerald,
    Indigo,
}
impl Accent {
    pub const ALL: [Accent; 5] = [
        Accent::Steel,
        Accent::Ember,
        Accent::Cobalt,
        Accent::Emerald,
        Accent::Indigo,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Accent::Steel => "Steel",
            Accent::Ember => "Ember",
            Accent::Cobalt => "Cobalt",
            Accent::Emerald => "Emerald",
            Accent::Indigo => "Indigo",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|t| t.name().eq_ignore_ascii_case(s))
    }
    /// The reference hue, shown only in the picker swatch.
    pub fn reference(self) -> Color {
        match self {
            Accent::Steel => c(0x6B84A8),
            Accent::Ember => c(0xE05A2B),
            Accent::Cobalt => c(0x3B6FF5),
            Accent::Emerald => c(0x23A566),
            Accent::Indigo => c(0x6E6BF2),
        }
    }
}

/// The eight project colors. A bead is identity, it never tints text or surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bead {
    Tide,
    Clay,
    Moss,
    Plum,
    Ochre,
    Rose,
    Slate,
    Pine,
}
impl Bead {
    pub const ALL: [Bead; 8] = [
        Bead::Tide,
        Bead::Clay,
        Bead::Moss,
        Bead::Plum,
        Bead::Ochre,
        Bead::Rose,
        Bead::Slate,
        Bead::Pine,
    ];
}

/// One status meaning: glyph (3:1), text (4.5:1) and fill under white text.
#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub glyph: Color,
    pub ink: Color,
    pub solid: Color,
}

#[derive(Clone, Copy, Debug)]
pub struct AccentColors {
    pub solid: Color,
    pub hover: Color,
    pub mark: Color,
    pub ink: Color,
    pub tint: Color,
}

#[derive(Clone, Copy, Debug)]
pub struct Base {
    pub canvas: Color,
    pub panel: Color,
    pub recess: Color,
    pub elevated: Color,
    pub overlay: Color,
    pub hover: Color,
    pub pressed: Color,
    pub selected: Color,
    /// The list row the keyboard is on, a step above `selected`.
    pub cursor: Color,
    pub line: Color,
    pub line2: Color,
    /// Dashed edge of a draft, quieter than anything you can press.
    pub draft: Color,
    pub scrim: Color,
    pub ink: Color,
    pub ink2: Color,
    pub ink3: Color,
    pub idle: Color,
    /// The active part of a segmented control, on top of `track`.
    pub thumb: Color,
    pub track: Color,
    /// Finished share of a bar, readable against `plate`.
    pub progress: Color,
    pub field: Color,
    pub control: Color,
    pub plate: Color,
    pub group: Color,
    pub drawer: Color,
    pub av_side: Color,
    pub check: Color,
    pub elevated_solid: Color,
    pub panel_solid: Color,
    pub wm_top: Color,
    pub wm_bottom: Color,
    pub ground: Option<[Color; 2]>,
    pub needs: Status,
    pub working: Status,
    pub blocked: Status,
    pub done: Status,
    pub beads: [Color; 8],
}

/// Everything a view may paint with. Copy, so views take it by value.
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub theme: Theme,
    pub accent_name: Accent,
    pub base: Base,
    pub accent: AccentColors,
    /// Text and glyphs on a solid fill.
    pub on: Color,
    /// The quieter half of a solid button, still 4.5:1 on every accent.
    pub on2: Color,
    /// Key cap edge on a solid fill.
    pub on_line: Color,
    pub clear: Color,
}
impl std::ops::Deref for Tokens {
    type Target = Base;
    fn deref(&self) -> &Base {
        &self.base
    }
}

impl Tokens {
    pub fn new(theme: Theme, accent: Accent) -> Self {
        Self {
            theme,
            accent_name: accent,
            base: base(theme),
            accent: accent_colors(theme, accent),
            on: c(0xFFFFFF),
            // Ember is the lightest solid, so its second line needs more ink. Steel is the default.
            on2: a(
                0xFFFFFF,
                match accent {
                    Accent::Ember => 0.94,
                    Accent::Steel => 0.92,
                    _ => 0.88,
                },
            ),
            on_line: a(0xFFFFFF, 0.5),
            clear: a(0x000000, 0.0),
        }
    }
    pub fn bead(&self, b: Bead) -> Color {
        self.beads[b as usize]
    }
    pub fn glass(&self) -> bool {
        self.theme == Theme::Glass
    }
    /// Opaque paint for a sticky header whose top is at `y` of a `height` tall window. On glass it is
    /// exactly what the pane shows there, so rows never shine through and no band is visible.
    pub fn sticky(&self, y: f32, h: f32, height: f32) -> [Color; 2] {
        if !self.glass() {
            return [self.group; 2];
        }
        let at = |y: f32| {
            let k = (y / height.max(1.0)).clamp(0.0, 1.0);
            let ch = |shift: u32| {
                let v = |c: u32| ((c >> shift) & 255) as f32;
                let ground = v(GROUND[0]) + (v(GROUND[1]) - v(GROUND[0])) * k;
                ground + (v(PANE.0) - ground) * PANE.1
            };
            Color::srgb_u8(
                ch(16).round() as u8,
                ch(8).round() as u8,
                ch(0).round() as u8,
            )
        };
        [at(y), at(y + h)]
    }
    /// Blur behind overlays. Without it the 80 % overlay fill still hides what is below.
    pub fn overlay_blur(&self) -> f32 {
        if self.glass() { 22.0 } else { 0.0 }
    }
    /// Depth of overlays and drawers. True Black carries depth by `line2` alone.
    pub fn overlay_shadow(&self) -> Vec<Shadow> {
        let s = |y, blur, color| Shadow {
            y,
            blur,
            color,
            ..Shadow::default()
        };
        match self.theme {
            Theme::Light => vec![
                s(1.0, 2.0, a(0x111215, 0.06)),
                s(12.0, 32.0, a(0x111215, 0.12)),
            ],
            Theme::Dark => vec![
                s(1.0, 2.0, a(0x000000, 0.4)),
                s(16.0, 40.0, a(0x000000, 0.45)),
            ],
            Theme::Black => vec![],
            Theme::Glass => vec![
                s(1.0, 2.0, a(0x000000, 0.36)),
                s(24.0, 56.0, a(0x000000, 0.5)),
            ],
        }
    }
    pub fn card_shadow(&self) -> Option<Shadow> {
        let s = |y, blur, color| Shadow {
            y,
            blur,
            color,
            ..Shadow::default()
        };
        match self.theme {
            Theme::Light => Some(s(1.0, 2.0, a(0x111215, 0.05))),
            Theme::Glass => Some(s(12.0, 32.0, a(0x000000, 0.3))),
            _ => None,
        }
    }
    /// Light falls off down a glass card. Everywhere else a card is one flat fill.
    pub fn card(&self) -> [Color; 2] {
        if self.glass() {
            [a(0xC9D8F0, 0.11), a(0xC9D8F0, 0.05)]
        } else {
            [self.elevated; 2]
        }
    }
    /// The 1 pt specular line on the top edge of a glass pane.
    pub fn specular(&self) -> [(f32, Color); 6] {
        let w = |x| a(0xFFFFFF, x);
        [
            (0.0, w(0.0)),
            (0.1, w(0.44)),
            (0.36, w(0.34)),
            (0.62, w(0.52)),
            (0.88, w(0.38)),
            (1.0, w(0.0)),
        ]
    }
}

/// Glass ground, top and bottom, and the tint of the main pane over it.
const GROUND: [u32; 2] = [0x2E3746, 0x12161E];
const PANE: (u32, f32) = (0x0E1117, 0.54);

fn base(t: Theme) -> Base {
    match t {
        Theme::Light => Base {
            canvas: c(0xFAFAFB),
            panel: c(0xFFFFFF),
            recess: c(0xFAFAFB),
            elevated: c(0xFFFFFF),
            overlay: c(0xFFFFFF),
            hover: a(0x111215, 0.035),
            pressed: a(0x111215, 0.07),
            selected: a(0x111215, 0.055),
            cursor: a(0x111215, 0.085),
            line: a(0x111215, 0.08),
            line2: a(0x111215, 0.14),
            draft: a(0x111215, 0.11),
            scrim: a(0x111215, 0.22),
            ink: c(0x111215),
            ink2: c(0x4A4D55),
            ink3: c(0x5C606A),
            idle: c(0x80848A),
            thumb: c(0xFFFFFF),
            track: c(0xE9EAED),
            progress: c(0xB4B9C2),
            field: c(0xFFFFFF),
            control: c(0xFFFFFF),
            plate: c(0xF1F2F4),
            group: c(0xFFFFFF),
            drawer: c(0xFFFFFF),
            av_side: c(0xFAFAFB),
            check: c(0xFFFFFF),
            elevated_solid: c(0xFFFFFF),
            panel_solid: c(0xFFFFFF),
            wm_top: c(0x111215),
            wm_bottom: c(0x111215),
            ground: None,
            needs: Status {
                glyph: c(0xE05A2B),
                ink: c(0xC23E00),
                solid: c(0xCF4A17),
            },
            working: Status {
                glyph: c(0xBA7C05),
                ink: c(0x946101),
                solid: c(0xA36B00),
            },
            blocked: Status {
                glyph: c(0x97866A),
                ink: c(0x79694D),
                solid: c(0x857458),
            },
            done: Status {
                glyph: c(0x119C5E),
                ink: c(0x027C48),
                solid: c(0x078850),
            },
            beads: [
                c(0x4F8FA8),
                c(0xB87558),
                c(0x7C904F),
                c(0x9A76A8),
                c(0xA4843B),
                c(0xB96F86),
                c(0x7C8798),
                c(0x4C957C),
            ],
        },
        Theme::Dark => Base {
            canvas: c(0x0B0C0F),
            panel: c(0x0F1115),
            recess: c(0x0B0C0F),
            elevated: c(0x12141A),
            overlay: c(0x181B22),
            hover: a(0xFFFFFF, 0.04),
            pressed: a(0xFFFFFF, 0.08),
            selected: a(0xFFFFFF, 0.07),
            cursor: a(0xFFFFFF, 0.085),
            line: a(0xFFFFFF, 0.08),
            line2: a(0xFFFFFF, 0.14),
            draft: a(0xFFFFFF, 0.11),
            scrim: a(0x000000, 0.42),
            ink: c(0xF2F3F5),
            ink2: c(0xB4B8C0),
            ink3: c(0x9A9FA9),
            idle: c(0x747A85),
            thumb: c(0x3A404C),
            track: c(0x0B0C0F),
            progress: c(0x565E6C),
            field: a(0xFFFFFF, 0.03),
            control: a(0xFFFFFF, 0.04),
            plate: c(0x1E2229),
            group: c(0x0F1115),
            drawer: c(0x12141A),
            av_side: c(0x0B0C0F),
            check: c(0x0B0C0F),
            elevated_solid: c(0x12141A),
            panel_solid: c(0x0F1115),
            wm_top: c(0xFFFFFF),
            wm_bottom: c(0xB9C7EC),
            ground: None,
            needs: Status {
                glyph: c(0xE05A2B),
                ink: c(0xF0683A),
                solid: c(0xCF4A17),
            },
            working: Status {
                glyph: c(0xD9962B),
                ink: c(0xD9962B),
                solid: c(0xA36B00),
            },
            blocked: Status {
                glyph: c(0xA8977A),
                ink: c(0xA8977A),
                solid: c(0x857458),
            },
            done: Status {
                glyph: c(0x23A566),
                ink: c(0x25A667),
                solid: c(0x078850),
            },
            beads: [
                c(0x4F8FA8),
                c(0xB87558),
                c(0x7D9150),
                c(0x9A76A8),
                c(0xA8883F),
                c(0xB96F86),
                c(0x7C8798),
                c(0x4C957C),
            ],
        },
        Theme::Black => {
            let dark = base(Theme::Dark);
            Base {
                canvas: c(0x000000),
                panel: c(0x000000),
                recess: c(0x000000),
                elevated: c(0x0A0B0D),
                overlay: c(0x101215),
                hover: a(0xFFFFFF, 0.06),
                pressed: a(0xFFFFFF, 0.11),
                selected: a(0xFFFFFF, 0.1),
                cursor: a(0xFFFFFF, 0.12),
                line: a(0xFFFFFF, 0.12),
                line2: a(0xFFFFFF, 0.2),
                draft: a(0xFFFFFF, 0.16),
                scrim: a(0x000000, 0.6),
                ink: c(0xFFFFFF),
                ink2: c(0xB8BCC4),
                idle: c(0x767C87),
                thumb: c(0x363A42),
                track: c(0x000000),
                progress: c(0x565C67),
                field: a(0xFFFFFF, 0.04),
                control: a(0xFFFFFF, 0.05),
                plate: c(0x1A1C20),
                group: c(0x000000),
                drawer: c(0x0A0B0D),
                av_side: c(0x000000),
                check: c(0x000000),
                elevated_solid: c(0x0A0B0D),
                panel_solid: c(0x000000),
                needs: Status {
                    ink: c(0xED6638),
                    ..dark.needs
                },
                done: Status {
                    ink: c(0x23A566),
                    ..dark.done
                },
                ..dark
            }
        }
        Theme::Glass => Base {
            canvas: a(0xFFFFFF, 0.0),
            panel: a(PANE.0, PANE.1),
            recess: a(0x000000, 0.14),
            elevated: a(0xC9D8F0, 0.08),
            overlay: a(0x262D39, 0.80),
            hover: a(0xC9D8F0, 0.06),
            pressed: a(0xC9D8F0, 0.12),
            selected: a(0xC9D8F0, 0.12),
            cursor: a(0xC9D8F0, 0.15),
            line: a(0xFFFFFF, 0.12),
            line2: a(0xFFFFFF, 0.2),
            draft: a(0xFFFFFF, 0.16),
            scrim: a(0x0A0C0F, 0.42),
            ink: c(0xF4F5F7),
            ink2: c(0xC9CED6),
            ink3: c(0xBBC1CA),
            idle: c(0x9096A1),
            thumb: a(0xC9D8F0, 0.28),
            track: a(0x000000, 0.26),
            progress: c(0x7D8797),
            field: a(0x000000, 0.18),
            control: a(0xC9D8F0, 0.07),
            plate: c(0x3A424E),
            group: a(0x000000, 0.0),
            drawer: a(0x262D39, 0.88),
            av_side: c(0x141820),
            check: c(0x151920),
            elevated_solid: c(0x2F3540),
            panel_solid: c(0x1D222D),
            wm_top: c(0xFFFFFF),
            wm_bottom: c(0xB9C7EC),
            ground: Some([c(GROUND[0]), c(GROUND[1])]),
            needs: Status {
                glyph: c(0xED7046),
                ink: c(0xFFA182),
                solid: c(0xCF4A17),
            },
            working: Status {
                glyph: c(0xD9962B),
                ink: c(0xE9AD51),
                solid: c(0xA36B00),
            },
            blocked: Status {
                glyph: c(0xA8977A),
                ink: c(0xC9B99F),
                solid: c(0x857458),
            },
            done: Status {
                glyph: c(0x2CA96C),
                ink: c(0x62CC93),
                solid: c(0x078850),
            },
            beads: [
                c(0x629DB6),
                c(0xC6876A),
                c(0x8A9C5F),
                c(0xAA89B8),
                c(0xB0914D),
                c(0xC78096),
                c(0x8B96A7),
                c(0x5EA28A),
            ],
        },
    }
}

fn accent_colors(t: Theme, n: Accent) -> AccentColors {
    match (t, n) {
        (Theme::Light, Accent::Steel) => AccentColors {
            solid: c(0x4C658C),
            hover: c(0x435A7E),
            mark: c(0x6B84A8),
            ink: c(0x546C8F),
            tint: a(0x6B84A8, 0.1),
        },
        (Theme::Light, Accent::Ember) => AccentColors {
            solid: c(0xC54111),
            hover: c(0xB53A0D),
            mark: c(0xE05A2B),
            ink: c(0xC23E00),
            tint: a(0xE05A2B, 0.1),
        },
        (Theme::Light, Accent::Cobalt) => AccentColors {
            solid: c(0x2F5FE0),
            hover: c(0x2754CC),
            mark: c(0x3B6FF5),
            ink: c(0x2F61E6),
            tint: a(0x3B6FF5, 0.1),
        },
        (Theme::Light, Accent::Emerald) => AccentColors {
            solid: c(0x067A47),
            hover: c(0x056B3E),
            mark: c(0x119C5E),
            ink: c(0x027C48),
            tint: a(0x23A566, 0.1),
        },
        (Theme::Light, Accent::Indigo) => AccentColors {
            solid: c(0x5C57DB),
            hover: c(0x504BC8),
            mark: c(0x6E6BF2),
            ink: c(0x5F59DF),
            tint: a(0x6E6BF2, 0.1),
        },
        (Theme::Dark, Accent::Steel) => AccentColors {
            solid: c(0x486085),
            hover: c(0x3F5577),
            mark: c(0x6B84A8),
            ink: c(0x7993B7),
            tint: a(0x6B84A8, 0.18),
        },
        (Theme::Dark, Accent::Ember) => AccentColors {
            solid: c(0xC54111),
            hover: c(0xB53A0D),
            mark: c(0xE05A2B),
            ink: c(0xF0683A),
            tint: a(0xE05A2B, 0.18),
        },
        (Theme::Dark, Accent::Cobalt) => AccentColors {
            solid: c(0x2F5FE0),
            hover: c(0x2754CC),
            mark: c(0x3B6FF5),
            ink: c(0x5C8DFF),
            tint: a(0x3B6FF5, 0.18),
        },
        (Theme::Dark, Accent::Emerald) => AccentColors {
            solid: c(0x067A47),
            hover: c(0x056B3E),
            mark: c(0x23A566),
            ink: c(0x25A667),
            tint: a(0x23A566, 0.18),
        },
        (Theme::Dark, Accent::Indigo) => AccentColors {
            solid: c(0x5C57DB),
            hover: c(0x504BC8),
            mark: c(0x6E6BF2),
            ink: c(0x8284FF),
            tint: a(0x6E6BF2, 0.18),
        },
        // On black and on glass only what is read or marked changes.
        (Theme::Black, n) => {
            let dark = accent_colors(Theme::Dark, n);
            let ink = match n {
                Accent::Steel => dark.ink,
                Accent::Ember => c(0xED6638),
                Accent::Cobalt => c(0x5A8BFF),
                Accent::Emerald => c(0x23A566),
                Accent::Indigo => c(0x8183FF),
            };
            AccentColors { ink, ..dark }
        }
        (Theme::Glass, n) => {
            let (mark, ink) = match n {
                Accent::Steel => (0x7E96B9, 0xA1BADC),
                Accent::Ember => (0xED7046, 0xFFA182),
                Accent::Cobalt => (0x6391FD, 0x97B7FE),
                Accent::Emerald => (0x2CA96C, 0x62CC93),
                Accent::Indigo => (0x8688FE, 0xABB2FF),
            };
            AccentColors {
                mark: c(mark),
                ink: c(ink),
                ..accent_colors(Theme::Dark, n)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color) -> f32 {
        // `Color` holds linear light.
        0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
    }
    fn contrast(x: Color, y: Color) -> f32 {
        let (x, y) = (lum(x) + 0.05, lum(y) + 0.05);
        x.max(y) / x.min(y)
    }

    /// Blended the way the renderer does it, in sRGB.
    fn over(top: Color, below: Color) -> Color {
        let enc = |x: f32| {
            if x <= 0.0031308 {
                x * 12.92
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            }
        };
        let ch = |x: f32, y: f32| ((enc(x) * top.a + enc(y) * (1.0 - top.a)) * 255.0).round() as u8;
        Color::srgb_u8(ch(top.r, below.r), ch(top.g, below.g), ch(top.b, below.b))
    }

    #[test]
    fn text_tokens_pass_wcag_on_solid_surfaces() {
        for theme in Theme::ALL {
            for accent in Accent::ALL {
                let t = Tokens::new(theme, accent);
                for bg in [t.panel_solid, t.elevated_solid] {
                    for ink in [
                        t.ink,
                        t.ink2,
                        t.ink3,
                        t.needs.ink,
                        t.working.ink,
                        t.blocked.ink,
                        t.done.ink,
                        t.accent.ink,
                    ] {
                        assert!(
                            contrast(ink, bg) >= 4.5,
                            "{theme:?} {accent:?}: {}",
                            contrast(ink, bg)
                        );
                    }
                    for glyph in [
                        t.idle,
                        t.needs.glyph,
                        t.working.glyph,
                        t.blocked.glyph,
                        t.done.glyph,
                        t.accent.mark,
                    ] {
                        assert!(
                            contrast(glyph, bg) >= 2.95,
                            "{theme:?} {accent:?}: {}",
                            contrast(glyph, bg)
                        );
                    }
                }
                for solid in [t.accent.solid, t.accent.hover] {
                    for ink in [t.on, over(t.on2, solid)] {
                        let c = contrast(ink, solid);
                        assert!(c >= 4.5, "{theme:?} {accent:?}: {c}");
                    }
                }
                // Muted words also sit on selected rows, on popovers and in the bare sidebar.
                let sidebar = t.ground.map_or(t.canvas, |g| g[0]);
                for bg in [
                    t.panel_solid,
                    t.elevated_solid,
                    over(t.overlay, t.panel_solid),
                    sidebar,
                ] {
                    for bg in [bg, over(t.selected, bg), over(t.cursor, bg)] {
                        let c = contrast(t.ink3, bg);
                        assert!(c >= 4.5, "{theme:?} muted: {c}");
                    }
                }
                // The checkbox and rings on the row the keyboard is on.
                let row = over(t.cursor, t.panel_solid);
                assert!(contrast(t.idle, row) >= 3.0, "{theme:?} idle");
                // Health words in the sidebar, also on the open project.
                for bg in [sidebar, over(t.selected, sidebar)] {
                    for ink in [t.blocked.ink, t.needs.ink] {
                        let c = contrast(ink, bg);
                        assert!(c >= 4.5, "{theme:?} health: {c}");
                    }
                }
            }
        }
    }

    #[test]
    fn steel_button_has_a_margin_on_dark_themes() {
        for theme in [Theme::Dark, Theme::Black, Theme::Glass] {
            let t = Tokens::new(theme, Accent::Steel);
            for ink in [t.on, over(t.on2, t.accent.solid)] {
                let c = contrast(ink, t.accent.solid);
                assert!(c >= 5.5, "{theme:?}: {c}");
            }
        }
    }

    #[test]
    fn exact_reference_values() {
        assert_eq!(
            Tokens::new(Theme::Light, Accent::Steel).accent.solid,
            c(0x4C658C)
        );
        assert_eq!(
            Tokens::new(Theme::Dark, Accent::Cobalt).accent.solid,
            c(0x2F5FE0)
        );
        assert_eq!(
            Tokens::new(Theme::Glass, Accent::Steel).ground.unwrap()[0],
            c(0x2E3746)
        );
        assert_eq!(Tokens::new(Theme::Black, Accent::Steel).canvas, c(0x000000));
    }
}
