//! Colours (dark and light) and fonts: egui's own, then a Japanese font from the system, else the small one carried
//! here (fonts/README.md: a subset of Noto Sans CJK JP, SIL Open Font License 1.1).

use eframe::egui::{self, Color32};
use wireskein_view::ann::Status;
use wireskein_view::layout::Rgba;
use wireskein_view::run::RunStatus;

/// The colours of a theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pal {
    pub dark: bool,
    pub bg: Color32,
    pub lane_alt: Color32,
    pub grid: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub analog: Color32,
    pub accent: Color32,
    pub cursor: [Color32; 2],
    pub marker: Color32,
    /// the compared recording's markers
    pub ref_marker: Color32,
    pub ok: Color32,
    pub note: Color32,
    pub warn: Color32,
    pub error: Color32,
    pub unread: Color32,
    pub sel: Color32,
    pub pass: Color32,
    pub fail: Color32,
}

pub fn pal(dark: bool) -> Pal {
    if dark {
        Pal {
            dark,
            bg: Color32::from_rgb(0x15, 0x17, 0x1c),
            lane_alt: Color32::from_rgb(0x1a, 0x1d, 0x23),
            grid: Color32::from_rgb(0x2a, 0x2e, 0x36),
            text: Color32::from_rgb(0xdd, 0xe1, 0xe8),
            dim: Color32::from_rgb(0x8a, 0x93, 0xa3),
            analog: Color32::from_rgb(0x6c, 0xb4, 0xff),
            accent: Color32::from_rgb(0xff, 0xd1, 0x4a),
            cursor: [Color32::from_rgb(0xff, 0x6b, 0xd6), Color32::from_rgb(0x5f, 0xe3, 0xff)],
            marker: Color32::from_rgb(0xf2, 0xa6, 0x3b),
            ref_marker: Color32::from_rgb(0xa4, 0x8c, 0xf5),
            ok: Color32::from_rgb(0x2f, 0x5d, 0x8c),
            note: Color32::from_rgb(0x8a, 0x6d, 0x1f),
            warn: Color32::from_rgb(0xa0, 0x56, 0x1a),
            error: Color32::from_rgb(0xb0, 0x30, 0x3a),
            unread: Color32::from_rgb(0x5a, 0x5a, 0x66),
            sel: Color32::from_rgb(0xff, 0xff, 0xff),
            pass: Color32::from_rgb(0x3f, 0xb9, 0x50),
            fail: Color32::from_rgb(0xf0, 0x4a, 0x4a),
        }
    } else {
        Pal {
            dark,
            bg: Color32::from_rgb(0xfb, 0xfb, 0xfc),
            lane_alt: Color32::from_rgb(0xf1, 0xf3, 0xf6),
            grid: Color32::from_rgb(0xdc, 0xe0, 0xe6),
            text: Color32::from_rgb(0x1d, 0x22, 0x2b),
            dim: Color32::from_rgb(0x6a, 0x72, 0x80),
            analog: Color32::from_rgb(0x1d, 0x6f, 0xd6),
            accent: Color32::from_rgb(0xc2, 0x7a, 0x00),
            cursor: [Color32::from_rgb(0xd0, 0x2f, 0xa8), Color32::from_rgb(0x00, 0x8e, 0xb0)],
            marker: Color32::from_rgb(0xc8, 0x6a, 0x00),
            ref_marker: Color32::from_rgb(0x6a, 0x4f, 0xd0),
            ok: Color32::from_rgb(0xc9, 0xdc, 0xf2),
            note: Color32::from_rgb(0xf3, 0xe1, 0xa6),
            warn: Color32::from_rgb(0xf6, 0xc6, 0x99),
            error: Color32::from_rgb(0xf2, 0xae, 0xb3),
            unread: Color32::from_rgb(0xc8, 0xc8, 0xd0),
            sel: Color32::from_rgb(0x10, 0x10, 0x10),
            pass: Color32::from_rgb(0x1e, 0x8e, 0x3e),
            fail: Color32::from_rgb(0xd0, 0x24, 0x24),
        }
    }
}

impl Pal {
    /// An item's status as a fill.
    pub fn status(&self, s: Status) -> Color32 {
        match s {
            Status::Ok => self.ok,
            Status::Note => self.note,
            Status::Warn => self.warn,
            Status::Error => self.error,
            Status::Unread => self.unread,
        }
    }
    /// A claim's confidence as a dot.
    pub fn verdict(&self, s: Status) -> Color32 {
        match s {
            Status::Ok => self.pass,
            Status::Note => Color32::from_rgb(0xe3, 0xb3, 0x41),
            _ => Color32::from_rgb(0xf0, 0x7a, 0x3a),
        }
    }
    /// A test result.
    pub fn run(&self, s: RunStatus) -> Color32 {
        match s {
            RunStatus::Ok => self.pass,
            RunStatus::Ng => self.fail,
            RunStatus::Unchecked => Color32::from_rgb(0xe3, 0x9a, 0x2a),
            RunStatus::Measured => self.analog,
            RunStatus::None => self.dim,
        }
    }
}

/// A layout colour as egui's.
pub fn rgba(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

pub fn to_rgba(c: Color32) -> Rgba {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Rgba([r, g, b, a])
}

/// The Japanese font carried here: the characters of the screen's own text (both languages' strings, kana and the
/// marks around them), a subset of Noto Sans CJK JP (fonts/README.md).
const CARRIED_JP: &[u8] = include_bytes!("../fonts/WireSkeinUI-JP.otf");

/// System fonts with Japanese, looked for in turn (the first found is used).
const SYSTEM_JP: [&str; 8] = [
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansJP-Regular.ttf",
    "C:\\Windows\\Fonts\\YuGothM.ttc",
    "C:\\Windows\\Fonts\\meiryo.ttc",
    "C:\\Windows\\Fonts\\msgothic.ttc",
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
];

/// Where the Japanese glyphs come from.
#[derive(Clone, Debug, PartialEq)]
pub enum JpFont {
    System(String),
    Carried,
}

/// The text's sizes (egui's own are small for a screen read for long: its small text 9 px, its body 12.5): body and
/// buttons 14, monospace 13.5, small text 12.5 (the least anything is written at), headings 19.
pub const TEXT_BODY: f32 = 14.0;
pub const TEXT_MONO: f32 = 13.5;
pub const TEXT_SMALL: f32 = 12.5;
pub const TEXT_HEADING: f32 = 19.0;
/// What a size written for egui's own text becomes (the waveform's labels and the tools' drawn text were sized
/// against egui's 12.5 body): times this, never below `TEXT_SMALL`.
pub fn px(size: f32) -> f32 {
    (size * TEXT_BODY / 12.5).max(TEXT_SMALL)
}

/// egui's fonts with a Japanese one after them (the system's when found, else the one carried here). `system`:
/// look for the system's (false in tests, for the same glyphs everywhere). The text at its sizes (`TEXT_*`), with
/// room between the rows (5 px) and widgets a little taller (22 px).
pub fn install_fonts(ctx: &egui::Context, system: bool) -> JpFont {
    let mut fonts = egui::FontDefinitions::default();
    let mut found = JpFont::Carried;
    let mut data = egui::FontData::from_static(CARRIED_JP);
    if system {
        for p in SYSTEM_JP {
            if let Ok(bytes) = std::fs::read(p) {
                data = egui::FontData::from_owned(bytes);
                found = JpFont::System(p.into());
                break;
            }
        }
    }
    fonts.font_data.insert("jp".into(), std::sync::Arc::new(data));
    for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(fam).or_default().push("jp".into());
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        use egui::{FontFamily, FontId, TextStyle};
        s.text_styles = [
            (TextStyle::Small, FontId::new(TEXT_SMALL, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(TEXT_BODY, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(TEXT_BODY, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(TEXT_MONO, FontFamily::Monospace)),
            (TextStyle::Heading, FontId::new(TEXT_HEADING, FontFamily::Proportional)),
        ]
        .into();
        s.spacing.item_spacing.y = 5.0;
        s.spacing.interact_size.y = 22.0;
    });
    found
}
