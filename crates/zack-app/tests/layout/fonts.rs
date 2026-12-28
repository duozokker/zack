//! The app's own fonts and no others, so every machine measures the same text.
use rune::text::{FontConfig, TextSystem};
use std::sync::{Arc, OnceLock};

const FILES: [&[u8]; 4] = [
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/GeistMono.ttf"),
];
/// How much longer words get in another language.
const STRETCH: f32 = 1.3;

/// Every letter takes 30 % more room. The words stay the same, the widths are those of a longer
/// language, and no view needs a hook for it.
fn stretch(font: &[u8]) -> Vec<u8> {
    let mut out = font.to_vec();
    let u16_at = |b: &[u8], at: usize| u16::from_be_bytes([b[at], b[at + 1]]);
    let u32_at = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    let table = |tag: &[u8; 4]| {
        (0..u16_at(font, 4) as usize)
            .map(|n| 12 + 16 * n)
            .find(|&at| &font[at..at + 4] == tag)
            .map(|at| u32_at(font, at + 8) as usize)
            .expect("a TrueType font has this table")
    };
    let widths = u16_at(font, table(b"hhea") + 34) as usize;
    let start = table(b"hmtx");
    for at in (0..widths).map(|n| start + 4 * n) {
        let wide = (f32::from(u16_at(font, at)) * STRETCH).round() as u16;
        out[at..at + 2].copy_from_slice(&wide.to_be_bytes());
    }
    out
}

pub fn system(stretched: bool) -> TextSystem {
    static PLAIN: OnceLock<Vec<Arc<[u8]>>> = OnceLock::new();
    static WIDE: OnceLock<Vec<Arc<[u8]>>> = OnceLock::new();
    let fonts = if stretched {
        WIDE.get_or_init(|| FILES.iter().map(|f| stretch(f).into()).collect())
    } else {
        PLAIN.get_or_init(|| FILES.iter().map(|f| (*f).into()).collect())
    };
    let config = fonts
        .iter()
        .fold(FontConfig::new(), |c, f| c.with_font(f.clone()))
        .families("Inter", "Geist Mono")
        .system_fonts(false);
    TextSystem::with_config(config)
}
