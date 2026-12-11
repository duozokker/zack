//! "Glut im Glas": smoked glass over coloured light on near-black. Tokens follow the web app's
//! `styles.css`; chrome is reserved for the primary action, completion and the logo.
//!
//! The plain looks ("Schlicht dunkel", "Schlicht hell") are the same app without the glass, as
//! the web's `looks.css`: flat surfaces, no lights, no chrome texture, the colours toned for the
//! ground. Every colour below reads the look, so a view never asks which one is on.

use crate::api::{Actor, Project, Snapshot, Status, Task};
use rune::{Color, Curve, El, Pixels, PixelsWrap, Shadow, TextStyle, Transition, el, text};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::sync::atomic::{AtomicU8, Ordering};

/// How the app looks on this device, as on the web (`apps/web/src/settings/look.ts`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// "Glut im Glas", the default.
    #[default]
    Glut,
    /// "Schlicht dunkel".
    Dark,
    /// "Schlicht hell".
    Light,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::Glut, Self::Dark, Self::Light];

    pub fn parse(value: &str) -> Self {
        match value {
            "dark" => Self::Dark,
            "light" => Self::Light,
            _ => Self::Glut,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Glut => "glut",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn color_scheme(self) -> rune::ColorScheme {
        if self == Self::Light { rune::ColorScheme::Light } else { rune::ColorScheme::Dark }
    }
}

static APPEARANCE: AtomicU8 = AtomicU8::new(0);

pub fn appearance() -> Appearance {
    match APPEARANCE.load(Ordering::Relaxed) {
        1 => Appearance::Dark,
        2 => Appearance::Light,
        _ => Appearance::Glut,
    }
}

pub fn set_appearance(look: Appearance) {
    APPEARANCE.store(look as u8, Ordering::Relaxed);
}

/// One of the plain looks: no glass, lights or chrome.
pub fn plain() -> bool {
    appearance() != Appearance::Glut
}

/// A value for each look.
pub fn pick<T>(glut: T, dark: T, light: T) -> T {
    match appearance() {
        Appearance::Glut => glut,
        Appearance::Dark => dark,
        Appearance::Light => light,
    }
}

pub const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/InstrumentSans.ttf"),
    include_bytes!("../assets/fonts/GeistMono.ttf"),
];
pub const FAMILIES: (&str, &str) = ("Instrument Sans", "Geist Mono"); // i18n-ignore: font family names

const CHROME_JPG: &[u8] = include_bytes!("../assets/images/chrome.jpg");
const BACKDROP_JPG: &[u8] = include_bytes!("../assets/images/backdrop-wide.jpg");
const WORDMARK_PNG: &[u8] = include_bytes!("../assets/images/wordmark-chrome.png");
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon/icon-512.png");

// Type. Sizes and leading follow the web scale; tracking is in points.
pub const PAGE: TextStyle = TextStyle::new(42.0, 650.0).lh(46.0).tracking(-1.4);
pub const PANEL: TextStyle = TextStyle::new(22.5, 650.0).lh(27.0).tracking(-0.5);
pub const CARD: TextStyle = TextStyle::new(24.0, 650.0).lh(29.0).tracking(-0.55);
pub const TITLE: TextStyle = TextStyle::new(16.0, 550.0).lh(21.0).tracking(-0.1);
pub const LEDE: TextStyle = TextStyle::new(16.0, 450.0).lh(24.0);
pub const BODY: TextStyle = TextStyle::new(15.0, 450.0).lh(22.0);
pub const STRONG: TextStyle = TextStyle::new(15.0, 550.0).lh(22.0);
pub const META: TextStyle = TextStyle::new(13.5, 450.0).lh(18.0);
pub const META_STRONG: TextStyle = TextStyle::new(13.5, 550.0).lh(18.0);
pub const EYEBROW: TextStyle = TextStyle::new(12.5, 550.0).lh(16.0);
pub const MONO: TextStyle = TextStyle::new(12.0, 450.0).lh(16.0).mono();
pub const KEY: TextStyle = TextStyle::new(11.0, 500.0).lh(14.0).mono();

pub fn hex(value: &str) -> Color {
    rune::color::hex(value).unwrap_or(Color::WHITE)
}

/// The window's ground.
pub fn ink() -> Color {
    hex(pick("#04050b", "#191919", "#ffffff"))
}
pub fn text_1() -> Color {
    hex(pick("#f6f8fc", "#ebebea", "#37352f"))
}
pub fn text_2() -> Color {
    pick(hex("#e6ecff").alpha(0.76), Color::WHITE.alpha(0.66), contrast().alpha(0.78))
}
pub fn text_3() -> Color {
    pick(hex("#e6ecff").alpha(0.62), Color::WHITE.alpha(0.5), contrast().alpha(0.62))
}
/// Text on the primary action: dark on chrome, white on the plain looks' flat Strom.
pub fn on_chrome() -> Color {
    hex(pick("#090b13", "#ffffff", "#ffffff"))
}
pub fn strom() -> Color {
    hex(pick("#6f9dff", "#529cca", "#2383e2"))
}
pub fn glut() -> Color {
    hex(pick("#ff6f4a", "#e5534b", "#d44c47"))
}
/// Glut as text: warnings and destructive captions.
pub fn glut_ink() -> Color {
    hex(pick("#ffb59e", "#f0877f", "#b8352f"))
}
pub fn bernstein() -> Color {
    hex(pick("#ffc45a", "#dfab45", "#c47e14"))
}
pub fn minze() -> Color {
    hex(pick("#62e6b4", "#4dab9a", "#2f8a68"))
}
pub fn silber() -> Color {
    hex(pick("#dfe6f5", "#c8c8c6", "#5f5e5b"))
}
/// What tints and hairlines are mixed from: white on the dark looks, ink on the light one.
pub fn contrast() -> Color {
    pick(Color::WHITE, Color::WHITE, hex("#37352f"))
}
pub fn fill_1() -> Color {
    contrast().alpha(pick(0.055, 0.045, 0.04))
}
pub fn fill_2() -> Color {
    contrast().alpha(pick(0.09, 0.075, 0.07))
}
pub fn line() -> Color {
    contrast().alpha(pick(0.08, 0.09, 0.1))
}
pub fn line_strong() -> Color {
    contrast().alpha(pick(0.15, 0.16, 0.18))
}
/// Shadows and dimming; lighter on the light look.
pub fn shade(alpha: f32) -> Color {
    pick(hex("#00000c").alpha(alpha), Color::BLACK.alpha(alpha), hex("#0f0f0f").alpha(alpha * 0.45))
}
/// The scrim under a drawer or a dialog.
pub fn scrim(alpha: f32) -> Color {
    pick(hex("#020309").alpha(alpha), Color::BLACK.alpha(alpha), hex("#0f0f0f").alpha(alpha * 0.6))
}
/// Dialogs, the detail panel and the palette.
pub fn sheet_fill() -> Color {
    hex(pick("#111422", "#202020", "#ffffff"))
}
/// Menus, toasts and things held while dragging.
pub fn popover() -> Color {
    hex(pick("#1a1e34", "#2a2a2a", "#ffffff"))
}
/// The rail's ground in the plain looks, a shade off the page, like a notebook.
pub fn deep() -> Color {
    hex(pick("#04050b", "#202020", "#f7f7f5"))
}
/// A quiet lane behind columns of cards.
pub fn lane() -> Color {
    pick(hex("#080a18").alpha(0.32), Color::WHITE.alpha(0.025), contrast().alpha(0.03))
}
/// A deep ember ground under something urgent.
pub fn glut_deep() -> Color {
    pick(hex("#3c1816").alpha(0.7), hex("#e5534b").alpha(0.16), hex("#d44c47").alpha(0.1))
}
/// Lets a chain hand its element to a look-aware helper (`.apply(|e| chrome_drop(e, …))`).
pub trait Apply {
    fn apply(self, f: impl FnOnce(El) -> El) -> El;
}

impl Apply for El {
    fn apply(self, f: impl FnOnce(El) -> El) -> El {
        f(self)
    }
}

/// A badge or a done mark: a drop of chrome, or flat Strom in the plain looks.
pub fn chrome_drop(e: El, bottom: &str, glow: f32, glow_alpha: f32) -> El {
    if plain() {
        return e.fill(strom());
    }
    e.gradient(hex("#ffffff"), hex(bottom)).shadow(0.0, glow, hex("#9fc0ff").alpha(glow_alpha))
}

/// A ticked checkbox's face.
pub fn checked_fill() -> Color {
    if plain() { strom() } else { hex("#d8e0f0") }
}

/// Mermaid diagrams in the wiki, in the web's colours (`apps/web/src/wiki/editor/mermaid.ts`).
pub fn diagram_style(max_width: f32) -> rune_mermaid::DiagramStyle {
    let mut style = rune_mermaid::DiagramStyle::neutral(appearance() != Appearance::Light);
    style.max_width = max_width;
    if plain() {
        style.text = text_1();
        style.muted = text_2();
        style.surface = fill_1();
        style.surface_border = line();
        return style;
    }
    style.text = hex("#f6f8fc");
    style.muted = text_2();
    style.surface = hex("#0a0d1e").alpha(0.42);
    style.surface_border = Color::WHITE.alpha(0.07);
    style.node_fill = hex("#1c2242");
    style.node_border = hex("#5f77c4");
    style.line = hex("#8ea5e8");
    style.cluster_fill = hex("#10142a");
    style.note_fill = hex("#231f45");
    style.note_border = hex("#6d5fc4");
    style
}

/// A chip's ground in its colour: the glass look's own dark tint, a wash of the colour otherwise.
pub fn wash(glass: Color, color: Color) -> Color {
    if plain() { color.alpha(if appearance() == Appearance::Light { 0.1 } else { 0.16 }) } else { glass }
}

pub const SCHIMMER: [&str; 5] = ["#7fe7ff", "#8f8bff", "#ff8fc4", "#ffb86b", "#b6f5c8"];
const BEADS: [&str; 6] = ["#a78bfa", "#6f9dff", "#ff8fb1", "#c8e870", "#5fd4f5", "#62e6b4"];

pub fn schimmer_stops() -> Vec<(f32, Color)> {
    let mut stops: Vec<_> = SCHIMMER
        .iter()
        .enumerate()
        .map(|(i, c)| (i as f32 / SCHIMMER.len() as f32, hex(c)))
        .collect();
    stops.push((1.0, hex(SCHIMMER[0])));
    stops
}

/// Bundled images, decoded once on Rune's image thread.
pub struct Art {
    _cache: rune::ImageCache,
    chrome: rune::Image,
    backdrop: rune::Image,
    wordmark: rune::Image,
}

impl Art {
    pub fn load(waker: rune::Waker) -> Self {
        let cache = rune::ImageCache::new(waker);
        Self {
            chrome: cache.load(CHROME_JPG),
            backdrop: cache.load(BACKDROP_JPG),
            wordmark: cache.load(WORDMARK_PNG),
            _cache: cache,
        }
    }
    /// How many images have decoded, so the view redraws as each one lands.
    pub fn loaded(&self) -> usize {
        [&self.chrome, &self.backdrop, &self.wordmark]
            .iter()
            .filter(|image| image.is_ready())
            .count()
    }
    fn ready(image: &rune::Image) -> Option<&Pixels> {
        image.is_ready().then(|| image.pixels())
    }
    pub fn chrome(&self) -> Option<&Pixels> {
        Self::ready(&self.chrome)
    }
    pub fn backdrop(&self) -> Option<&Pixels> {
        Self::ready(&self.backdrop)
    }
    pub fn wordmark(&self) -> Option<&Pixels> {
        Self::ready(&self.wordmark)
    }
}

pub fn label(value: impl AsRef<str>, font: TextStyle, color: Color) -> El {
    text(value.as_ref()).font(font).color(color)
}

/// A layer filling its parent, for stacking paint.
pub fn layer() -> El {
    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

fn inset_top(alpha: f32) -> Shadow {
    Shadow {
        y: 1.0,
        color: Color::WHITE.alpha(if plain() { 0.0 } else { alpha }),
        inset: true,
        ..Shadow::default()
    }
}

/// Solid surfaces for dialogs, the detail panel and the palette.
pub fn overlay_sheet(e: El) -> El {
    sheet_edges(e.fill(sheet_fill()))
}

pub fn sheet(e: El, blur: bool) -> El {
    if plain() {
        return sheet_edges(e.fill(sheet_fill()));
    }
    let e = sheet_edges(e.fill(hex("#111422").alpha(if blur { 0.82 } else { 0.95 })));
    if blur { e.backdrop_blur(30.0) } else { e }
}

fn sheet_edges(e: El) -> El {
    if plain() {
        return e.border(1.0, line()).box_shadow(Shadow {
            y: 24.0,
            blur: 60.0,
            spread: -16.0,
            color: shade(0.7),
            ..Shadow::default()
        });
    }
    e
        .border_gradient(1.0, Color::WHITE.alpha(0.2), Color::WHITE.alpha(0.05))
        .box_shadow(inset_top(0.14))
        .box_shadow(Shadow {
            y: 40.0,
            blur: 90.0,
            spread: -24.0,
            color: shade(0.8),
            ..Shadow::default()
        })
        .shadow(6.0, 18.0, shade(0.35))
}

/// The floating pill and in-page indicators.
pub fn float(e: El, blur: bool) -> El {
    if plain() {
        return float_edges(e.fill(popover()));
    }
    let e = float_edges(e.fill(hex("#1a1e34").alpha(if blur { 0.62 } else { 0.94 })));
    if blur { e.backdrop_blur(18.0) } else { e }
}

/// Menus and toasts have a short fade even when Rune mounts them without explicit travel.
pub fn floating_overlay(e: El) -> El {
    overlay_fade(float_edges(e.fill(popover())))
}

pub fn overlay_fade(e: El) -> El {
    let fade = Curve::linear(0.12);
    e.transition(Transition::opacity()).transition_motion(fade, fade)
}

fn float_edges(e: El) -> El {
    if plain() {
        return e.border(1.0, line()).shadow(8.0, 24.0, shade(0.6));
    }
    e
        .border(1.0, Color::WHITE.alpha(0.1))
        .box_shadow(inset_top(0.16))
        .shadow(18.0, 40.0, shade(0.55))
}

/// Cards on the work surface.
pub fn tile(e: El) -> El {
    if plain() {
        return e.fill(contrast().alpha(pick(0.0, 0.035, 0.025))).border(1.0, line());
    }
    e.fill(hex("#0a0d1e").alpha(0.42))
        .gradient(Color::WHITE.alpha(0.075), Color::WHITE.alpha(0.035))
        .border(1.0, Color::WHITE.alpha(0.07))
        .box_shadow(inset_top(0.13))
}

/// The selected row or tab.
pub fn lit(e: El) -> El {
    if plain() {
        return e.fill(fill_2());
    }
    e.gradient(Color::WHITE.alpha(0.13), Color::WHITE.alpha(0.07))
        .border(1.0, Color::WHITE.alpha(0.07))
        .box_shadow(inset_top(0.2))
        .shadow(10.0, 30.0, shade(0.45))
}

/// Inputs. The focus ring lies inside the field's edge, so a dialog or list that scrolls (and
/// clips) never cuts it.
pub fn well(e: El) -> El {
    if plain() {
        return e
            .fill(contrast().alpha(pick(0.0, 0.045, 0.035)))
            .border(1.0, line_strong())
            .focus_ring(2.0, -2.0, strom().alpha(0.7));
    }
    e.fill(shade(0.34))
        .border(1.0, line_strong())
        .box_shadow(Shadow {
            y: 2.0,
            blur: 6.0,
            color: shade(0.35),
            inset: true,
            ..Shadow::default()
        })
        .focus_ring(2.0, -2.0, strom().alpha(0.7))
}

/// Brushed chrome for the one primary action. `size` places the texture as the web does
/// (`background-size: 220%`, `background-position: 40% 55%`).
pub fn chrome(art: Option<&Art>, size: [f32; 2], radius: f32) -> Vec<El> {
    if plain() {
        // Chrome is what you press: in the plain looks a flat button in Strom.
        return vec![layer().radius(radius).fill(strom())];
    }
    let mut layers = vec![layer().radius(radius).fill(hex("#e4eaf7"))];
    if let Some(pixels) = art.and_then(Art::chrome) {
        let width = size[0] * 2.2;
        let height = width / 2.0;
        let x = (size[0] - width) * 0.4;
        let y = (size[1] - height) * 0.55;
        layers.push(
            layer()
                .radius(radius)
                .pixels_wrap(pixels, [x, y, width, height], PixelsWrap::Mirror),
        );
    }
    layers.push(layer().radius(radius).linear_gradient(
        PI,
        [
            (0.0, Color::WHITE.alpha(0.8)),
            (0.55, hex("#e8eefa").alpha(0.62)),
            (1.0, Color::WHITE.alpha(0.78)),
        ],
    ));
    layers.push(
        layer()
            .radius(radius)
            .border_gradient(1.0, Color::WHITE, hex("#8e99ad")),
    );
    layers
}

/// A chrome button face: the texture, its glow, and room for a label on top.
pub fn chrome_face(art: Option<&Art>, width: f32, height: f32) -> El {
    if plain() {
        return el().size(width, height).radius(height / 2.0).center().children(chrome(art, [width, height], height / 2.0));
    }
    el().size(width, height)
        .radius(height / 2.0)
        .center()
        .box_shadow(Shadow {
            y: 10.0,
            blur: 26.0,
            spread: -8.0,
            color: hex("#4678ff").alpha(0.6),
            ..Shadow::default()
        })
        .children(chrome(art, [width, height], height / 2.0))
}

/// The round chrome orb with a highlight, as in the "+" of the floating pill.
pub fn orb(art: Option<&Art>, size: f32) -> El {
    if plain() {
        return el().size(size, size).radius(size / 2.0).center().fill(strom());
    }
    let mut orb = el()
        .size(size, size)
        .radius(size / 2.0)
        .center()
        .shadow(4.0, 12.0, shade(0.5));
    orb = orb.children(chrome(art, [size * 2.4, size * 2.4], size / 2.0));
    orb.child(layer().radius(size / 2.0).radial_gradient(
        [0.32, 0.25],
        size * 0.7,
        [(0.0, Color::WHITE.alpha(0.9)), (1.0, Color::WHITE.alpha(0.0))],
    ))
}

pub fn wordmark(art: Option<&Art>, width: f32) -> El {
    if plain() {
        return block_wordmark(width, text_1());
    }
    let height = (width * 656.0 / 2808.0).round();
    match art.and_then(Art::wordmark) {
        Some(pixels) => el()
            .size(width, height)
            .pixels_fit(pixels, rune::SurfaceFit::Fit)
            .label("Zack")
            .role("img"),
        None => el()
            .size(width, height)
            .center()
            .child(label("ZACK", TextStyle::new(height, 700.0).mono(), silber())), // i18n-ignore: wordmark fallback
    }
}

/// The ZACK block letters as on the web (`apps/web/src/ui/Wordmark.tsx`), in one colour for
/// the plain looks: 7 × 7 blocks with a little gap, letters a kern apart.
const GLYPHS: [[&str; 7]; 4] = [
    ["#######", "#######", "....###", "..###..", "###....", "#######", "#######"],
    ["..###..", ".#####.", "##...##", "##...##", "#######", "##...##", "##...##"],
    [".######", "#######", "##.....", "##.....", "##.....", "#######", ".######"],
    ["##...##", "##..##.", "##.##..", "####...", "##.##..", "##..##.", "##...##"],
];

fn block_wordmark(width: f32, color: Color) -> El {
    // On whole pixels, so every block and gap is the same size; small blocks touch.
    let block = (width / (4.0 * 7.0 + 3.0 * 1.2)).floor().max(1.0);
    let pitch = if block < 6.0 { block } else { (block * 1.14).round() };
    let kern = (pitch * 1.2).round();
    let drawn = 4.0 * 7.0 * pitch + 3.0 * kern - (pitch - block);
    let height = 7.0 * pitch - (pitch - block);
    let left = ((width - drawn) / 2.0).floor().max(0.0);
    let mut mark = el().size(width, height).label("Zack").role("img"); // i18n-ignore: brand name
    let mut x0 = left;
    for glyph in GLYPHS {
        for (r, line) in glyph.iter().enumerate() {
            for (c, cell) in line.chars().enumerate() {
                if cell == '#' {
                    let x = x0 + c as f32 * pitch;
                    let y = r as f32 * pitch;
                    mark = mark.child(el().pin(Some(x), Some(y), None, None).size(block, block).radius(block * 0.16).fill(color));
                }
            }
        }
        x0 += 7.0 * pitch + kern;
    }
    mark
}

pub fn keycap(value: &str) -> El {
    el().px(5.0)
        .min_w(18.0)
        .h(18.0)
        .center()
        .radius(5.0)
        .fill(contrast().alpha(0.07))
        .border(1.0, contrast().alpha(0.1))
        .child(if value == "⌘" {
            rune::icon(&crate::icons::COMMAND, 11.0).color(text_2())
        } else {
            label(value, KEY, text_2())
        })
}

pub fn shortcut(key: &str, action: &str) -> El {
    rune::row()
        .center_y()
        .gap(6.0)
        .children(key.split(' ').map(keycap))
        .child(label(action, META, text_3()))
}

pub fn mod_key() -> &'static str {
    if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" } // i18n-ignore: key name
}

fn fnv(text: &str) -> u32 {
    let mut value: u32 = 2166136261;
    for unit in text.encode_utf16() {
        value = (value ^ u32::from(unit)).wrapping_mul(16777619);
    }
    value >> 11
}

pub fn project_hue(data: Option<&Snapshot>, project: &Project) -> Color {
    if let Some(color) = project.color.as_deref().and_then(rune::color::hex) {
        return color;
    }
    if let Some(parent) = project.parent_id.as_ref().and_then(|id| {
        data.and_then(|d| d.projects.iter().find(|p| &p.id == id))
    }) {
        return project_hue(data, parent);
    }
    if project.tier.as_deref() == Some("firma") {
        return silber();
    }
    hex(BEADS[fnv(&project.slug) as usize % BEADS.len()])
}

pub fn actor_hue(actor: &Actor) -> Color {
    actor
        .color
        .as_deref()
        .and_then(rune::color::hex)
        .unwrap_or_else(|| hex(BEADS[fnv(&actor.handle) as usize % BEADS.len()]))
}

pub fn bead(color: Color, size: f32) -> El {
    let bead = el().size(size, size).radius(size / 2.0).fill(color);
    if plain() { bead } else { bead.shadow(0.0, size * 1.2, color.alpha(0.55)) }
}

/// A person's initial on their hue, or the shimmering spark of an agent.
pub fn avatar(actor: Option<&Actor>, size: f32) -> El {
    let Some(actor) = actor else {
        return el()
            .size(size, size)
            .radius(size / 2.0)
            .border(1.0, line_strong())
            .border_dash(2.0, 3.0);
    };
    if actor.agent() {
        return el()
            .size(size, size)
            .radius(size * 0.3)
            .center()
            .conic_gradient([0.5, 0.5], 210f32.to_radians(), schimmer_stops())
            .label(actor.display().to_string())
            .child(
                el().size(size - 3.0, size - 3.0)
                    .radius(size * 0.3 - 1.0)
                    .fill(ink())
                    .center()
                    .child(rune::icon(&crate::icons::SPARK, size * 0.55).color(text_1())),
            );
    }
    let hue = actor_hue(actor);
    let initial: String = actor.name.chars().next().unwrap_or('?').to_uppercase().collect();
    if plain() {
        return el()
            .size(size, size)
            .radius(size / 2.0)
            .center()
            .fill(hue)
            .child(label(initial, TextStyle::new(size * 0.42, 650.0), Color::WHITE));
    }
    el().size(size, size)
        .radius(size / 2.0)
        .center()
        .fill(hue.alpha(0.85))
        .radial_gradient(
            [0.35, 0.25],
            size,
            [(0.0, Color::WHITE.alpha(0.35)), (1.0, Color::WHITE.alpha(0.0))],
        )
        .border(1.5, hue.mix(Color::WHITE, 0.45))
        .shadow(0.0, 10.0, hue.alpha(0.35))
        .child(label(initial, TextStyle::new(size * 0.42, 650.0), Color::WHITE))
}

/// The state ring before a task: its status at a glance.
pub fn ring(task: &Task, size: f32, finishing: bool) -> El {
    let base = el().size(size, size).radius(size / 2.0).center();
    if (finishing || task.status == Status::Done) && plain() {
        // Done is a filled check, not a drop of chrome.
        return base.fill(strom()).child(label("✓", TextStyle::new(size * 0.62, 700.0), on_chrome()));
    }
    if finishing || task.status == Status::Done {
        return base
            .gradient(hex("#ffffff"), hex("#aeb8cc"))
            .border_gradient(1.0, Color::WHITE, hex("#7d889c"))
            .shadow(0.0, 10.0, hex("#9fc0ff").alpha(0.7))
            .child(label("✓", TextStyle::new(size * 0.62, 700.0), on_chrome()));
    }
    if task.blocker.is_some() {
        let bar = || el().size(2.0, size * 0.36).radius(1.0).fill(bernstein());
        return base
            .border(1.6, bernstein())
            .child(rune::row().gap(2.5).center().child(bar()).child(bar()));
    }
    match task.status {
        Status::Draft => base.border(1.6, contrast().alpha(0.45)).border_dash(2.5, 2.5),
        Status::Review => base
            .border(1.6, glut())
            .child(el().size(size * 0.32, size * 0.32).radius(size).fill(glut())),
        Status::Doing if task.for_agent() => base
            .conic_gradient([0.5, 0.5], 210f32.to_radians(), schimmer_stops())
            .child(el().size(size - 3.2, size - 3.2).radius(size).fill(if plain() { ink() } else { hex("#0b0e1c") })),
        Status::Doing => base
            .border(1.6, strom())
            .shadow(0.0, 10.0, strom().alpha(if plain() { 0.0 } else { 0.55 }))
            .child(
                el().size(size - 6.0, size - 6.0).radius(size).conic_gradient(
                    [0.5, 0.5],
                    0.0,
                    [
                        (0.0, strom()),
                        (0.5, strom()),
                        (0.5, Color::TRANSPARENT),
                        (1.0, Color::TRANSPARENT),
                    ],
                ),
            ),
        _ => base.border(1.6, contrast().alpha(0.5)),
    }
}

/// One day block of the "Heute" progress strip.
pub fn day_block(task: Option<&Task>) -> El {
    let block = el().size(13.0, 13.0).radius(3.5);
    let Some(task) = task else {
        if plain() {
            return block.fill(strom());
        }
        return block
            .gradient(hex("#ffffff"), hex("#b7c1d4"))
            .shadow(0.0, 6.0, hex("#9fc0ff").alpha(0.5));
    };
    if task.blocker.is_some() {
        return block.fill(bernstein().alpha(0.45));
    }
    match task.status {
        Status::Doing => block.fill(if plain() { strom().alpha(0.7) } else { hex("#6289ea") }),
        Status::Review => block.fill(glut().alpha(0.4)),
        _ => block.fill(contrast().alpha(0.08)).border(1.0, contrast().alpha(0.06)),
    }
}

/// Three ascending bars for easy, hard and big.
pub fn weight_bars(weight: Option<&str>, color: Color) -> El {
    let lit = match weight {
        Some("big") => 3,
        Some("hard") => 2,
        _ => 1,
    };
    let mut bars = rune::row().h(10.0).gap(1.5).items_end();
    for index in 0..3 {
        let height = 4.0 + index as f32 * 3.0;
        bars = bars.child(el().size(2.0, height).radius(1.0).fill(if index < lit {
            color
        } else {
            color.alpha(0.3)
        }));
    }
    bars
}

/// The work surface: "glass-smoke", darker towards the bottom.
pub fn smoke(e: El, vibrancy: bool) -> El {
    if plain() {
        return e.fill(ink());
    }
    let alpha = if vibrancy { 0.72 } else { 0.62 };
    e.fill(hex("#070811").alpha(alpha)).linear_gradient(
        PI,
        [
            (0.0, Color::TRANSPARENT),
            (0.52, Color::TRANSPARENT),
            (1.0, hex("#04050e").alpha(0.5)),
        ],
    )
}

/// The rail: "glass-clear", the most transparent pane.
pub fn clear(e: El, vibrancy: bool) -> El {
    if plain() {
        return e.fill(deep()).border_sides([0.0, 1.0, 0.0, 0.0], line());
    }
    e.fill(hex("#090b18").alpha(if vibrancy { 0.58 } else { 0.42 }))
        .border_sides([0.0, 1.0, 0.0, 0.0], Color::WHITE.alpha(0.07))
}

/// The light under the glass: the backdrop photo with an ember glow at the bottom left and
/// cobalt from the top. Over native vibrancy only the lights remain, as tints.
pub fn backdrop(art: Option<&Art>, photo: bool) -> Vec<El> {
    let mut layers = Vec::new();
    if plain() {
        return layers;
    }
    if photo {
        if let Some(pixels) = art.and_then(Art::backdrop) {
            layers.push(layer().pixels_fit(pixels, rune::SurfaceFit::Fill).opacity(0.92));
        }
    }
    let strength = if photo { 1.0 } else { 0.55 };
    layers.push(layer().radial_gradient(
        [0.08, 1.05],
        [760.0, 520.0],
        [
            (0.0, glut().alpha(0.42 * strength)),
            (0.45, hex("#ff3d6e").alpha(0.14 * strength)),
            (1.0, Color::TRANSPARENT),
        ],
    ));
    layers.push(layer().radial_gradient(
        [0.62, -0.1],
        [980.0, 560.0],
        [
            (0.0, hex("#2f5bff").alpha(0.34 * strength)),
            (1.0, Color::TRANSPARENT),
        ],
    ));
    layers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bead_hues_match_the_web_hash() {
        // The web screenshots show these beads for the seed projects.
        let pick = |slug: &str| BEADS[fnv(slug) as usize % BEADS.len()];
        assert_eq!(pick("farnquadrat"), "#6f9dff");
        assert_eq!(pick("glutbogen"), "#c8e870");
        assert_eq!(pick("tonregal"), "#ff8fb1");
        assert_eq!(pick("flockentakt"), "#c8e870");
    }
}
