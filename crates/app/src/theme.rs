//! Design tokens, the built-in themes, fonts, and the animated crossfade
//! between themes.

// Shared toolkit copied from Magpie; some helpers wait for the features that use them.
#![allow(dead_code)]

use crate::motion;
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, Style, Visuals,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub name: &'static str,
    /// Its partner: the light one of a dark theme, the dark one of a light.
    pub pair: &'static str,
    pub dark: bool,
    pub bg: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub hover: Color32,
    pub elevated: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub red_up: bool,
    pub pos: Color32,
    pub neg: Color32,
    pub warn: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const fn rgb(v: u32) -> Color32 {
    hex(v)
}

/// Marks a `Theme::look` with up/down colours flipped.
const RED_UP: &str = " (red up)";

pub const THEMES: &[Theme] = &[
    // In pairs, dark then light: the moon and sun button switches to the
    // other one of the pair (`Theme::pair`).
    // Opentern's own dark theme: deep slate like a night sea, with the
    // logo's green for accents and selection.
    Theme {
        name: "Tern Dark",
        pair: "Tern Light",
        dark: true,
        // Deeper water, cleaner layers: each surface one clear step up,
        // hairline borders, and a brighter, fresher tern green.
        bg: hex(0x0D1016),
        sidebar: hex(0x0A0D12),
        card: hex(0x13171E),
        hover: hex(0x1C222B),
        elevated: hex(0x181D25),
        border: hex(0x232A34),
        text: hex(0xE9ECF1),
        text2: hex(0xA2AAB6),
        text3: hex(0x69717D),
        accent: hex(0x2FD48A),
        on_accent: hex(0x04150D),
        red_up: false,
        pos: hex(0x22AB94),
        neg: hex(0xF7525F),
        warn: hex(0xE8B65A),
    },
    // Opentern's own light theme: white and pale sage, the logo's deep green
    // as the accent.
    Theme {
        name: "Tern Light",
        pair: "Tern Dark",
        dark: false,
        // Paper white on a cool mist: neutral greys so charts and tiles
        // keep their own colours, green only where it means something.
        bg: hex(0xF3F5F7),
        sidebar: hex(0xEBEEF1),
        card: hex(0xFFFFFF),
        hover: hex(0xEEF1F4),
        elevated: hex(0xFFFFFF),
        border: hex(0xE1E5EA),
        text: hex(0x111820),
        text2: hex(0x4A5562),
        text3: hex(0x8A94A0),
        accent: hex(0x0A9A5C),
        on_accent: hex(0xFFFFFF),
        red_up: false,
        pos: hex(0x089981),
        neg: hex(0xF23645),
        warn: hex(0xB7791F),
    },
    Theme {
        name: "Midnight",
        pair: "Daylight",
        dark: true,
        bg: hex(0x0E1016),
        sidebar: hex(0x0A0C11),
        card: hex(0x151821),
        hover: hex(0x1B1F2A),
        elevated: hex(0x1C202B),
        border: hex(0x242938),
        text: hex(0xE9EBF1),
        text2: hex(0xA0A6B6),
        text3: hex(0x686F82),
        accent: hex(0x8AA4FF),
        on_accent: hex(0x0B0E1A),
        red_up: false,
        pos: hex(0x3DD68C),
        neg: hex(0xFF6B81),
        warn: hex(0xFFB547),
    },
    Theme {
        name: "Daylight",
        pair: "Midnight",
        dark: false,
        bg: hex(0xF5F6FA),
        sidebar: hex(0xECEEF5),
        card: hex(0xFFFFFF),
        hover: hex(0xF4F6FB),
        elevated: hex(0xFFFFFF),
        border: hex(0xE3E6EE),
        text: hex(0x141722),
        text2: hex(0x5A6174),
        text3: hex(0x949AAB),
        accent: hex(0x4C66EE),
        on_accent: hex(0xFFFFFF),
        red_up: false,
        pos: hex(0x12A367),
        neg: hex(0xE0434C),
        warn: hex(0xD08600),
    },
    Theme {
        name: "Tokyo Night",
        pair: "Tokyo Day",
        dark: true,
        bg: hex(0x1A1B26),
        sidebar: hex(0x16161E),
        card: hex(0x1F2233),
        hover: hex(0x252A3E),
        elevated: hex(0x262B40),
        border: hex(0x2C3148),
        text: hex(0xC8D1F7),
        text2: hex(0x9AA3CC),
        text3: hex(0x5E6690),
        accent: hex(0x7AA2F7),
        on_accent: hex(0x11131C),
        red_up: false,
        pos: hex(0x9ECE6A),
        neg: hex(0xF7768E),
        warn: hex(0xE0AF68),
    },
    // Tokyo Night's day: cool white, its blue, livelier greens and reds.
    Theme {
        name: "Tokyo Day",
        pair: "Tokyo Night",
        dark: false,
        bg: hex(0xF2F3F7),
        sidebar: hex(0xE9EAF0),
        card: hex(0xFFFFFF),
        hover: hex(0xECEDF3),
        elevated: hex(0xFFFFFF),
        border: hex(0xDCDEE7),
        text: hex(0x2B3150),
        text2: hex(0x5A6285),
        text3: hex(0x9097B5),
        accent: hex(0x2E7DE9),
        on_accent: hex(0xFFFFFF),
        red_up: false,
        pos: hex(0x1F9D74),
        neg: hex(0xE0436A),
        warn: hex(0xC98A1B),
    },
    Theme {
        name: "Mocha",
        pair: "Latte",
        dark: true,
        bg: hex(0x1E1E2E),
        sidebar: hex(0x181825),
        card: hex(0x252536),
        hover: hex(0x2D2D41),
        elevated: hex(0x313244),
        border: hex(0x35364A),
        text: hex(0xCDD6F4),
        text2: hex(0xA6ADC8),
        text3: hex(0x6C7086),
        accent: hex(0xCBA6F7),
        on_accent: hex(0x1E1E2E),
        red_up: false,
        pos: hex(0xA6E3A1),
        neg: hex(0xF38BA8),
        warn: hex(0xF9E2AF),
    },
    Theme {
        name: "Latte",
        pair: "Mocha",
        dark: false,
        bg: hex(0xEFF1F5),
        sidebar: hex(0xE6E9EF),
        card: hex(0xFBFCFE),
        hover: hex(0xE9ECF2),
        elevated: hex(0xFFFFFF),
        border: hex(0xD8DCE5),
        text: hex(0x4C4F69),
        text2: hex(0x6C6F85),
        text3: hex(0x9CA0B0),
        accent: hex(0x8839EF),
        on_accent: hex(0xFFFFFF),
        red_up: false,
        pos: hex(0x40A02B),
        neg: hex(0xD20F39),
        warn: hex(0xDF8E1D),
    },
    // Neutral greys with nothing tinted, so only the chart has colour.
    Theme {
        name: "Graphite",
        pair: "Snow",
        dark: true,
        bg: hex(0x0F0F11),
        sidebar: hex(0x0B0B0D),
        card: hex(0x17171A),
        hover: hex(0x1F1F23),
        elevated: hex(0x1C1C20),
        border: hex(0x27272A),
        text: hex(0xF4F4F5),
        text2: hex(0xA1A1AA),
        text3: hex(0x6B6B73),
        accent: hex(0xF4F4F5),
        on_accent: hex(0x09090B),
        red_up: false,
        pos: hex(0x26A69A),
        neg: hex(0xEF5350),
        warn: hex(0xEAB308),
    },
    Theme {
        name: "Snow",
        pair: "Graphite",
        dark: false,
        bg: hex(0xFAFAFA),
        sidebar: hex(0xF4F4F5),
        card: hex(0xFFFFFF),
        hover: hex(0xF4F4F5),
        elevated: hex(0xFFFFFF),
        border: hex(0xE4E4E7),
        text: hex(0x09090B),
        text2: hex(0x52525B),
        text3: hex(0xA1A1AA),
        accent: hex(0x18181B),
        on_accent: hex(0xFFFFFF),
        red_up: false,
        pos: hex(0x16A34A),
        neg: hex(0xDC2626),
        warn: hex(0xCA8A04),
    },
    // Warm charcoal with an ember-orange accent; Paper is its day.
    Theme {
        name: "Ember",
        pair: "Paper",
        dark: true,
        bg: hex(0x131110),
        sidebar: hex(0x0F0D0C),
        card: hex(0x1A1715),
        hover: hex(0x23201D),
        elevated: hex(0x201C1A),
        border: hex(0x2C2724),
        text: hex(0xF2EDE8),
        text2: hex(0xB3A9A0),
        text3: hex(0x7A706A),
        accent: hex(0xF08A4B),
        on_accent: hex(0x1A0E06),
        red_up: false,
        pos: hex(0x4CB782),
        neg: hex(0xF0605D),
        warn: hex(0xE8B65A),
    },
    Theme {
        name: "Paper",
        pair: "Ember",
        dark: false,
        bg: hex(0xF8F5EF),
        sidebar: hex(0xF0EBE1),
        card: hex(0xFFFEFB),
        hover: hex(0xF7F3EC),
        elevated: hex(0xFFFEFB),
        border: hex(0xE6DFD2),
        text: hex(0x2A2521),
        text2: hex(0x6B6158),
        text3: hex(0xA2988C),
        accent: hex(0xD2602A),
        on_accent: hex(0xFFFFFF),
        red_up: false,
        pos: hex(0x2E8B57),
        neg: hex(0xC4423A),
        warn: hex(0xC0850F),
    },
];

impl Theme {
    pub fn by_name(name: &str) -> Theme {
        // Themes that were renamed or retired.
        let name = match name {
            "Opentern Dark" | "Everforest" => "Tern Dark",
            "Opentern Light" => "Tern Light",
            "Nord" => "Midnight",
            "Lupine" => "Daylight",
            "Kanagawa" => "Tokyo Night",
            "Rosé Pine" | "Rosé Pine Dawn" => "Latte",
            "Gruvbox" => "Ember",
            "Flexoki" => "Paper",
            other => other,
        };
        THEMES.iter().copied().find(|t| t.name == name).unwrap_or(THEMES[0])
    }

    /// Rising, buying and gains (Settings → Chart → Up/down colours):
    /// `pos`, or `neg` with red up. `pos`/`neg` themselves stay status
    /// colours (live, errors, delete).
    pub fn up(&self) -> Color32 {
        if self.red_up { self.neg } else { self.pos }
    }

    /// Falling, selling and losses: the other of `up`.
    pub fn down(&self) -> Color32 {
        if self.red_up { self.pos } else { self.neg }
    }

    /// The order book's buy marks: the accent, or `up` with red up (the
    /// accent is green in several themes, so it would read as selling).
    pub fn buy(&self) -> Color32 {
        if self.red_up { self.up() } else { self.accent }
    }

    /// What a chart's colours are kept under (`ChartStyle::follow_theme`):
    /// the theme's name, marked when up/down colours are flipped, so each
    /// way keeps its own.
    pub fn look(&self) -> String {
        if self.red_up {
            format!("{}{RED_UP}", self.name)
        } else {
            self.name.to_string()
        }
    }

    /// The theme a `look` key names.
    pub fn by_look(key: &str) -> Theme {
        match key.strip_suffix(RED_UP) {
            Some(name) => Theme {
                red_up: true,
                ..Theme::by_name(name)
            },
            None => Theme::by_name(key),
        }
    }

    pub fn lerp(&self, other: &Theme, t: f32) -> Theme {
        let l = |a: Color32, b: Color32| motion::lerp_color(a, b, t);
        Theme {
            name: other.name,
            pair: other.pair,
            dark: if t < 0.5 { self.dark } else { other.dark },
            bg: l(self.bg, other.bg),
            sidebar: l(self.sidebar, other.sidebar),
            card: l(self.card, other.card),
            hover: l(self.hover, other.hover),
            elevated: l(self.elevated, other.elevated),
            border: l(self.border, other.border),
            text: l(self.text, other.text),
            text2: l(self.text2, other.text2),
            text3: l(self.text3, other.text3),
            accent: l(self.accent, other.accent),
            on_accent: l(self.on_accent, other.on_accent),
            red_up: other.red_up,
            pos: l(self.pos, other.pos),
            neg: l(self.neg, other.neg),
            warn: l(self.warn, other.warn),
        }
    }

    /// A translucent tint of `c` over the card colour.
    pub fn tint(&self, c: Color32, amount: f32) -> Color32 {
        motion::lerp_color(self.card, c, amount)
    }

    /// The wash under a hovered row or button: a touch of the text colour,
    /// so it shows on every surface (`hover` alone nearly matches cards and
    /// popups in some themes).
    pub fn hover_wash(&self) -> Color32 {
        motion::with_alpha(self.text, if self.dark { 0.075 } else { 0.06 })
    }

    /// `base` with the hover wash on top, as a solid colour.
    pub fn hovered(&self, base: Color32) -> Color32 {
        motion::lerp_color(base, self.text, if self.dark { 0.075 } else { 0.06 })
    }

    /// The fill under something selected or switched on: the accent
    /// steeped into near-black (dark themes) or white (light), so it's a
    /// deep, saturated green, not a grey wash. Text and icons on it use
    /// `accent_ink`.
    pub fn accent_soft(&self) -> Color32 {
        if self.dark {
            let base = self.bg.lerp_to_gamma(Color32::BLACK, 0.3);
            base.lerp_to_gamma(self.accent, 0.19)
        } else {
            Color32::WHITE.lerp_to_gamma(self.accent, 0.13)
        }
    }

    /// Text and icons on `accent_soft`: the accent, a little brighter in
    /// dark themes and deeper in light ones.
    pub fn accent_ink(&self) -> Color32 {
        if self.dark {
            self.accent.lerp_to_gamma(Color32::WHITE, 0.12)
        } else {
            self.accent.lerp_to_gamma(Color32::BLACK, 0.12)
        }
    }

    /// The edge of something on `accent_soft`.
    pub fn accent_edge(&self) -> Color32 {
        motion::with_alpha(self.accent, if self.dark { 0.32 } else { 0.40 })
    }

    /// Dialogs, menus and popups: a deep surface between the page and the
    /// cards (a lighter grey slab read dull), lit by a sheen from the top
    /// in dialogs (`dialogs::sheen`).
    pub fn popup(&self) -> Color32 {
        // The page's own colour (the side panel's), as the maintainer
        // asked: dialogs read as part of the app, set apart by their
        // border, shadow and glow.
        if self.dark { self.bg } else { Color32::WHITE }
    }

    /// The hairline around popups, dialogs and fields: the border, lifted
    /// a touch towards the text so it reads on elevated surfaces too.
    pub fn edge(&self) -> Color32 {
        self.border
            .lerp_to_gamma(self.text, if self.dark { 0.06 } else { 0.03 })
    }

    /// A text field's fill: a shade under the surface in dark themes, a
    /// faint grey on white in light ones.
    pub fn field(&self) -> Color32 {
        if self.dark {
            self.bg.lerp_to_gamma(self.card, 0.35)
        } else {
            self.bg.lerp_to_gamma(self.card, 0.55)
        }
    }

    pub fn shadow(&self) -> Color32 {
        if self.dark {
            Color32::from_black_alpha(150)
        } else {
            Color32::from_rgba_premultiplied(16, 24, 32, 26)
        }
    }
}

// ----------------------------------------------------------------- spacing

pub const RADIUS: u8 = 14;
pub const RADIUS_SM: u8 = 9;
pub const GAP: f32 = 16.0;
pub const PAD: i8 = 20;

// ------------------------------------------------------------------- fonts

/// An interface font bundled with Opentern (all SIL OFL licensed). Each is
/// subset (in Magpie, where these files come from) to Latin text and has tabular digits baked in
/// where the font provides them, so amounts line up in columns.
pub struct UiFont {
    pub name: &'static str,
    pub mono: bool,
    regular: &'static [u8],
    medium: &'static [u8],
    semibold: &'static [u8],
    display: &'static [u8],
}

pub const FONTS: &[UiFont] = &[
    UiFont {
        name: "Inter",
        mono: false,
        regular: include_bytes!("../assets/fonts/Inter-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/Inter-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/InterDisplay-SemiBold.ttf"),
    },
    UiFont {
        name: "Geist",
        mono: false,
        regular: include_bytes!("../assets/fonts/Geist-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/Geist-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
    },
    UiFont {
        name: "Onest",
        mono: false,
        regular: include_bytes!("../assets/fonts/Onest-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/Onest-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/Onest-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/Onest-SemiBold.ttf"),
    },
    UiFont {
        name: "Plus Jakarta Sans",
        mono: false,
        regular: include_bytes!("../assets/fonts/PlusJakartaSans-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/PlusJakartaSans-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/PlusJakartaSans-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/PlusJakartaSans-SemiBold.ttf"),
    },
    UiFont {
        name: "DM Sans",
        mono: false,
        regular: include_bytes!("../assets/fonts/DMSans-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/DMSans-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/DMSans-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/DMSans-SemiBold.ttf"),
    },
    UiFont {
        name: "Figtree",
        mono: false,
        regular: include_bytes!("../assets/fonts/Figtree-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/Figtree-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/Figtree-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/Figtree-SemiBold.ttf"),
    },
    UiFont {
        name: "Outfit",
        mono: false,
        regular: include_bytes!("../assets/fonts/Outfit-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/Outfit-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/Outfit-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/Outfit-SemiBold.ttf"),
    },
    UiFont {
        name: "IBM Plex Sans",
        mono: false,
        regular: include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    },
    UiFont {
        name: "JetBrains Mono",
        mono: true,
        regular: include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
        medium: include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
        semibold: include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
        display: include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
    },
];

pub fn font_by_name(name: &str) -> &'static UiFont {
    FONTS.iter().find(|f| f.name == name).unwrap_or(&FONTS[0])
}

/// The egui family used to preview a font by name (e.g. in the picker).
pub fn preview_family(name: &str) -> FontFamily {
    FontFamily::Name(format!("preview:{name}").into())
}

/// How far, in em, glyphs of face `index` of `font` move down to sit on the
/// baseline of `main` when the two share a line. egui centres each font's
/// own line box (ascent, descent, line gap) on the line and draws from that
/// box's top, so two fonts meet on one baseline only when their
/// `ascent - line height / 2` agree. The metrics are skrifa's, as egui reads
/// them. 0 for a font that can't be read.
pub(crate) fn baseline_shift(font: &[u8], index: u32, main: &[u8]) -> f32 {
    use skrifa::MetadataProvider;
    let centred = |bytes: &[u8], index: u32| {
        let m = skrifa::FontRef::from_index(bytes, index).ok()?.metrics(
            skrifa::instance::Size::unscaled(),
            skrifa::instance::LocationRef::default(),
        );
        let height = m.ascent - m.descent + m.leading;
        Some((m.ascent - height / 2.0) / f32::from(m.units_per_em))
    };
    match (centred(main, 0), centred(font, index)) {
        (Some(main), Some(font)) => main - font,
        _ => 0.0,
    }
}

/// Loads `font_name` as the interface font (plus small previews of every
/// font for the Settings picker). Safe to call again to switch fonts live.
pub fn install_fonts(ctx: &egui::Context, font_name: &str) {
    let f = font_by_name(font_name);
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.into(), FontData::from_static(bytes).into());
    };
    add(&mut fonts, "ui", f.regular);
    add(&mut fonts, "ui-medium", f.medium);
    add(&mut fonts, "ui-semibold", f.semibold);
    add(&mut fonts, "ui-display", f.display);

    // Cyrillic, Devanagari, Japanese and Chinese, subset to the catalogs
    // (scripts/i18n-fonts.py). The Japanese and Chinese share characters
    // drawn differently, so the language's own comes first.
    let mut scripts = [
        (
            "cyrillic",
            include_bytes!("../assets/fonts/i18n/cyrillic-Regular.ttf").as_slice(),
            include_bytes!("../assets/fonts/i18n/cyrillic-Medium.ttf").as_slice(),
        ),
        (
            "devanagari",
            include_bytes!("../assets/fonts/i18n/devanagari-Regular.ttf"),
            include_bytes!("../assets/fonts/i18n/devanagari-Medium.ttf"),
        ),
        (
            "japanese",
            include_bytes!("../assets/fonts/i18n/japanese-Regular.ttf"),
            include_bytes!("../assets/fonts/i18n/japanese-Medium.ttf"),
        ),
        (
            "chinese",
            include_bytes!("../assets/fonts/i18n/chinese-Regular.ttf"),
            include_bytes!("../assets/fonts/i18n/chinese-Medium.ttf"),
        ),
    ];
    if crate::i18n::current() == crate::i18n::Lang::Chinese {
        scripts.swap(2, 3);
    }
    // Each on the interface font's baseline (`baseline_shift`): Noto Sans
    // SC and JP sat 0.07 em low beside Inter, Devanagari 0.12 em high.
    for (name, regular, medium) in scripts {
        let mut add = |key: String, bytes: &'static [u8], main: &[u8]| {
            let tweak = egui::FontTweak {
                y_offset_factor: baseline_shift(bytes, 0, main),
                ..Default::default()
            };
            fonts
                .font_data
                .insert(key, FontData::from_static(bytes).tweak(tweak).into());
        };
        add(name.to_string(), regular, f.regular);
        add(format!("{name}-medium"), medium, f.medium);
    }

    // The styled letters Pine scripts write their tables and labels in
    // (𝐁𝐨𝐥𝐝, 𝘐𝘵𝘢𝘭𝘪𝘤, 𝒮𝒸𝓇𝒾𝓅𝓉: U+1D400 to U+1D7FF; Noto Sans Math, subset by
    // scripts/i18n-fonts.py). Few computers have a font with them.
    let math = include_bytes!("../assets/fonts/i18n/math-Regular.ttf");
    fonts.font_data.insert(
        "math".into(),
        FontData::from_static(math)
            .tweak(egui::FontTweak {
                y_offset_factor: baseline_shift(math, 0, f.regular),
                ..Default::default()
            })
            .into(),
    );

    // Every emoji, in one colour (Noto Emoji, scripts/i18n-fonts.py). Ahead
    // of egui's own older cut, which lacks hundreds (🤣 🙂 🤔 🟢) and can't
    // join flags, skin tones and families; sized as egui sizes that one.
    fonts.font_data.insert(
        "emoji".into(),
        FontData::from_static(EMOJI)
            .tweak(egui::FontTweak {
                scale: 0.81,
                ..Default::default()
            })
            .into(),
    );
    for v in fonts.families.values_mut() {
        let at = v.iter().position(|n| n == "NotoEmoji-Regular").unwrap_or(v.len());
        v.insert(at, "emoji".into());
    }

    // The computer's own fonts, last, for what nothing bundled draws
    // (sysfonts.rs; none until they've been found).
    let system: Vec<String> = crate::sysfonts::faces().iter().map(|f| f.key.clone()).collect();
    let main = f.regular;
    for f in crate::sysfonts::faces() {
        fonts.font_data.insert(
            f.key.clone(),
            std::sync::Arc::new(FontData {
                font: std::borrow::Cow::Borrowed(f.bytes),
                index: f.index,
                tweak: egui::FontTweak {
                    y_offset_factor: baseline_shift(f.bytes, f.index, main),
                    ..Default::default()
                },
            }),
        );
    }
    let fallbacks: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let family = |main: &str| {
        let mut v = vec![main.to_string()];
        let heavy = if main == "ui" || main.starts_with("preview:") {
            ""
        } else {
            "-medium"
        };
        v.extend(scripts.map(|(n, ..)| format!("{n}{heavy}")));
        v.push("math".into());
        v.extend(fallbacks.iter().cloned());
        v.extend(system.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Proportional, family("ui"));
    fonts
        .families
        .insert(FontFamily::Name("medium".into()), family("ui-medium"));
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), family("ui-semibold"));
    fonts
        .families
        .insert(FontFamily::Name("display".into()), family("ui-display"));
    for pf in FONTS {
        let key = format!("preview:{}", pf.name);
        add(&mut fonts, &key, pf.medium);
        fonts.families.insert(preview_family(pf.name), family(&key));
    }

    // Code (the Script Editor, consoles) is in JetBrains Mono, with the
    // default monospace font behind it for anything it lacks.
    add(&mut fonts, "code", font_by_name("JetBrains Mono").regular);
    if let Some(v) = fonts.families.get_mut(&FontFamily::Monospace) {
        v.insert(0, "code".into());
        for (i, (n, ..)) in scripts.iter().enumerate() {
            v.insert(i + 1, (*n).into());
        }
        v.insert(scripts.len() + 1, "math".into());
        v.extend(system.iter().cloned());
    }
    // Phosphor icons as a fallback in every family so icons mix into text.
    // Drawn unhinted: the font has no hinting of its own, and the automatic
    // one snapped icons about a pixel above the text beside them.
    let unhinted = |bytes: &'static [u8]| {
        let tweak = egui::FontTweak {
            hinting: Some(false),
            ..Default::default()
        };
        std::sync::Arc::new(FontData::from_static(bytes).tweak(tweak))
    };
    fonts.font_data.insert(
        "phosphor".into(),
        unhinted(egui_phosphor::Variant::Regular.font_bytes()),
    );
    for fam in ["medium", "semibold", "display"] {
        if let Some(v) = fonts.families.get_mut(&FontFamily::Name(fam.into())) {
            v.insert(1, "phosphor".into());
        }
    }
    if let Some(v) = fonts.families.get_mut(&FontFamily::Proportional) {
        v.insert(1, "phosphor".into());
    }
    // Filled icons (a set favourite's star), picked by family: the
    // variants share codepoints, so they can't both be fallbacks.
    let fill = egui_phosphor::Variant::Fill.font_bytes();
    egui_phosphor::add_font_bytes_as_family(&mut fonts, FILLED, fill);
    fonts.font_data.insert(FILLED.into(), unhinted(fill));
    ctx.set_fonts(fonts);
}

const EMOJI: &[u8] = include_bytes!("../assets/fonts/i18n/emoji-Regular.ttf");

const FILLED: &str = "phosphor-fill";

/// Phosphor's filled icons (same glyph names as `ph`).
pub fn filled(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FILLED.into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

// ------------------------------------------------------------------- apply

pub fn apply(ctx: &egui::Context, t: &Theme) {
    ctx.all_styles_mut(|s| style(s, t));
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("opentern-theme"), *t));
}

/// The theme last applied, for what isn't handed one (`tip`).
pub fn now(ctx: &egui::Context) -> Theme {
    let t = ctx.data(|d| d.get_temp(egui::Id::new("opentern-theme")));
    t.unwrap_or(THEMES[0])
}

/// Scrollbars stay hidden while the pointer merely rests on a scroll
/// area: they show while the wheel or trackpad scrolls and fade
/// out shortly after. Pointing right at a bar still shows it, so it can be
/// grabbed. Call once a frame, after the theme is applied.
pub fn tick_scrollbars(ctx: &egui::Context) {
    let id = egui::Id::new("opentern-scrollbars");
    let (now, moved) = ctx.input(|i| (i.time, i.smooth_scroll_delta() != egui::Vec2::ZERO));
    // (last scroll time, shown factor applied last frame)
    let (mut last, applied) = ctx
        .data(|d| d.get_temp::<(f64, f32)>(id))
        .unwrap_or((f64::NEG_INFINITY, 0.0));
    if moved {
        last = now;
    }
    let shown = scroll_shown_at(now - last);
    if shown > 0.0 {
        ctx.request_repaint();
    }
    // The theme's crossfade rewrites the style, so a showing bar is set
    // again every frame; a hidden one only once.
    if shown > 0.0 || applied > 0.0 {
        ctx.all_styles_mut(|s| quieten(&mut s.spacing.scroll, shown));
    }
    ctx.data_mut(|d| d.insert_temp(id, (last, shown)));
}

/// How visible scrollbars are now (0 hidden … 1 shown), for areas that set
/// their own scroll style: pass it to [`quieten`].
pub fn scroll_shown(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp::<(f64, f32)>(egui::Id::new("opentern-scrollbars")))
        .map_or(0.0, |(_, v)| v)
}

/// Scales a style's "pointer over the area" opacities by `shown`.
pub fn quieten(s: &mut egui::style::ScrollStyle, shown: f32) {
    let base = egui::style::ScrollStyle::floating();
    s.active_handle_opacity = base.active_handle_opacity * shown;
    s.active_background_opacity = base.active_background_opacity * shown;
}

/// Shown for a moment after the last scroll, then a short fade.
fn scroll_shown_at(since: f64) -> f32 {
    const HOLD: f64 = 0.8;
    const FADE: f64 = 0.3;
    (1.0 - ((since - HOLD) / FADE).clamp(0.0, 1.0)) as f32
}

fn style(s: &mut Style, t: &Theme) {
    use egui::TextStyle::*;
    s.text_styles = [
        (Small, regular(11.5)),
        (Body, regular(13.5)),
        (Button, medium(13.5)),
        (Heading, semibold(22.0)),
        (Monospace, FontId::monospace(13.0)),
    ]
    .into();
    s.spacing.item_spacing = egui::vec2(8.0, 8.0);
    s.spacing.button_padding = egui::vec2(12.0, 6.0);
    s.spacing.interact_size = egui::vec2(24.0, 32.0);
    s.spacing.menu_margin = Margin::same(6);
    s.spacing.window_margin = Margin::same(PAD);
    s.spacing.scroll = egui::style::ScrollStyle::floating();
    s.spacing.scroll.floating_width = 6.0;
    s.spacing.scroll.bar_width = 6.0;
    // Keep a gutter for the bar so it never sits on top of content (only
    // taken when there is something to scroll).
    s.spacing.scroll.floating_allocated_width = 12.0;
    s.spacing.scroll.bar_outer_margin = 2.0;
    quieten(&mut s.spacing.scroll, 0.0);
    // Sliders: a round handle on a slim rail, wide enough to aim.
    s.spacing.slider_width = 170.0;
    s.spacing.slider_rail_height = 5.0;
    s.animation_time = 0.18;
    s.interaction.selectable_labels = false;
    s.visuals = visuals(t);
}

fn visuals(t: &Theme) -> Visuals {
    let mut v = if t.dark { Visuals::dark() } else { Visuals::light() };
    let r = CornerRadius::same(RADIUS_SM);
    v.override_text_color = Some(t.text);
    v.weak_text_color = Some(t.text3);
    v.hyperlink_color = t.accent;
    v.faint_bg_color = t.hover;
    v.extreme_bg_color = t.bg;
    // Fields sit a shade under the surface they're on, not in a black hole.
    v.text_edit_bg_color = Some(t.field());
    v.code_bg_color = t.hover;
    v.warn_fg_color = t.warn;
    v.error_fg_color = t.neg;
    v.window_fill = t.popup();
    v.panel_fill = t.bg;
    // Popups and dialogs: a crisp hairline a shade lighter than the
    // surface (so the edge reads on any background) and a soft, wide shadow.
    v.window_stroke = Stroke::new(1.0, t.edge());
    v.window_corner_radius = CornerRadius::same(RADIUS);
    v.menu_corner_radius = CornerRadius::same(12);
    let shadow = Shadow {
        offset: [0, 16],
        blur: 48,
        spread: 0,
        color: t.shadow(),
    };
    v.window_shadow = shadow;
    v.popup_shadow = Shadow {
        offset: [0, 10],
        blur: 30,
        spread: 0,
        color: t.shadow(),
    };
    // A text selection, not a highlighter: a see-through wash behind the
    // text, which keeps (nearly) its own colour. egui paints selected text
    // and a focused field's ring with the same stroke, so it's the text
    // colour with a touch of the accent: readable inside a selection, a
    // soft mint ring around a field.
    v.selection.bg_fill = motion::with_alpha(t.accent, if t.dark { 0.26 } else { 0.20 });
    v.selection.stroke = Stroke::new(1.0, t.text.lerp_to_gamma(t.accent, if t.dark { 0.38 } else { 0.55 }));
    v.text_cursor.stroke = Stroke::new(2.0, t.accent);
    v.button_frame = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.slider_trailing_fill = true;
    v.striped = false;
    v.indent_has_left_vline = false;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = t.card;
    w.noninteractive.weak_bg_fill = t.card;
    w.noninteractive.bg_stroke = Stroke::new(1.0, t.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, t.text2);
    w.noninteractive.corner_radius = r;

    // Dropdowns and other framed controls look like fields: the same
    // fill and hairline, so a form reads as one set of controls.
    w.inactive.bg_fill = t.field();
    w.inactive.weak_bg_fill = t.field();
    w.inactive.bg_stroke = Stroke::new(1.0, t.edge());
    w.inactive.fg_stroke = Stroke::new(1.0, t.text);
    w.inactive.corner_radius = r;
    w.inactive.expansion = 0.0;

    // Hover is a quiet lift, not a coloured outline.
    w.hovered.bg_fill = t.field().lerp_to_gamma(t.text, if t.dark { 0.05 } else { 0.035 });
    w.hovered.weak_bg_fill = w.hovered.bg_fill;
    w.hovered.bg_stroke = Stroke::new(1.0, t.border.lerp_to_gamma(t.text3, 0.45));
    w.hovered.fg_stroke = Stroke::new(1.5, t.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = t.accent_soft();
    w.active.weak_bg_fill = t.accent_soft();
    w.active.bg_stroke = Stroke::new(1.0, motion::with_alpha(t.accent, 0.6));
    w.active.fg_stroke = Stroke::new(1.5, t.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;

    // An open dropdown keeps its field look, with the focus edge.
    w.open = w.hovered;
    w.open.bg_stroke = Stroke::new(1.0, t.accent_edge());
    v
}

/// How often egui has made its fonts anew: text laid out before then points
/// into pictures that are gone, so whoever keeps some lays it out again.
/// (egui itself keeps what every frame asks for: one word tells.) Asked for
/// at the start of every frame, so it knows of each time.
pub fn fonts_made(ctx: &egui::Context) -> u64 {
    type Word = (std::sync::Arc<egui::Galley>, u64);
    // (Windows can be on screens of their own sharpness.)
    let id = egui::Id::new(("fonts-made", ctx.pixels_per_point().to_bits()));
    let word = egui::text::LayoutJob::simple_singleline("Ag".to_string(), regular(13.0), Color32::WHITE);
    let word = ctx.fonts_mut(|f| f.layout_job(word));
    let last: Option<Word> = ctx.data(|d| d.get_temp(id));
    let n = match last {
        Some((w, n)) if std::sync::Arc::ptr_eq(&w, &word) => return n,
        Some((_, n)) => n + 1,
        None => 1,
    };
    ctx.data_mut(|d| d.insert_temp(id, (word, n)));
    n
}

/// Owns the current theme and fades switches between themes.
pub struct ThemeState {
    pub current: Theme,
    from: Theme,
    to: Theme,
    step: Step,
    /// Each window's last frame in the old theme (`crossfade.rs`).
    pictures: crate::crossfade::Pictures,
    /// Whether pictures can be taken (OpenGL).
    can_picture: bool,
    /// The windows are drawn with OpenGL, whose pixels can be read back.
    pub(crate) gl: bool,
    /// How strongly the pictures cover their windows.
    cover: f32,
    /// Screenshots: stop halfway (`theme-fade:<name>`).
    pub(crate) hold: bool,
}

/// Where a switch is.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Still,
    /// The old theme's last frame: every window keeps a picture of it.
    Asked(std::time::Instant),
    /// The new theme is on, under the pictures, fading since then (`None`:
    /// its first frame, which can take longer).
    Fading(Option<f64>),
    /// The pictures are gone; their memory goes this frame.
    Done,
    /// No pictures: the two themes' colours mix, since then.
    Mixing(f64),
}

const FADE: f64 = 0.36;

impl ThemeState {
    pub fn new(ctx: &egui::Context, name: &str) -> ThemeState {
        let t = Theme::by_name(name);
        ctx.set_theme(if t.dark { egui::Theme::Dark } else { egui::Theme::Light });
        apply(ctx, &t);
        ThemeState {
            current: t,
            from: t,
            to: t,
            step: Step::Still,
            pictures: Default::default(),
            can_picture: false,
            gl: false,
            cover: 0.0,
            hold: false,
        }
    }

    pub fn switch(&mut self, ctx: &egui::Context, name: &str) {
        let target = Theme::by_name(name);
        if target.name == self.to.name && matches!(self.step, Step::Still | Step::Done) {
            return;
        }
        self.from = self.current;
        self.to = target;
        self.step = if self.can_picture {
            self.pictures.ask(self.cover > 0.0);
            Step::Asked(std::time::Instant::now())
        } else {
            Step::Mixing(ctx.input(|i| i.time))
        };
        ctx.request_repaint();
    }

    pub fn target_name(&self) -> &'static str {
        self.to.name
    }

    /// Before the app's frame, with the window's renderer.
    pub(crate) fn renderer(&mut self, frame: &mut eframe::Frame) {
        self.gl = frame.gl().is_some();
        self.can_picture = self.pictures.register(frame);
    }

    fn set(&mut self, ctx: &egui::Context, t: Theme) {
        self.current = t;
        ctx.set_theme(if t.dark { egui::Theme::Dark } else { egui::Theme::Light });
        apply(ctx, &t);
    }

    /// Call once per frame before drawing.
    pub fn tick(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let done = |since: f64| ((now - since) / FADE).clamp(0.0, 1.0) as f32;
        match self.step {
            Step::Still => return,
            Step::Done => {
                self.step = Step::Still;
                return;
            }
            Step::Asked(at) => {
                if self.pictures.ready() {
                    self.step = Step::Fading(None);
                    self.cover = 1.0;
                    self.set(ctx, self.to);
                } else if at.elapsed().as_secs_f32() > 0.3 {
                    self.can_picture = false;
                    self.cover = 0.0;
                    self.step = Step::Mixing(now);
                }
            }
            Step::Fading(None) => self.step = Step::Fading(Some(now)),
            Step::Fading(Some(since)) => {
                let p = if self.hold { 0.5 } else { done(since) };
                self.cover = 1.0 - motion::ease_in_out(p);
                if p >= 1.0 {
                    self.step = Step::Done;
                }
            }
            Step::Mixing(since) => {
                let p = done(since);
                if p >= 1.0 {
                    self.set(ctx, self.to);
                    self.step = Step::Still;
                } else {
                    self.current = self.from.lerp(&self.to, motion::ease_in_out(p));
                    apply(ctx, &self.current);
                }
            }
        }
        ctx.request_repaint();
    }

    /// The end of each window's frame: the old look over the new one, and
    /// the picture of it, when a switch was asked for.
    pub(crate) fn finish(&self, ctx: &egui::Context) {
        if self.cover > 0.0 {
            self.pictures.draw(ctx, self.cover);
        }
        match self.step {
            Step::Asked(_) => self.pictures.take(ctx, true),
            Step::Done => self.pictures.take(ctx, false),
            _ => {}
        }
    }
}

/// Opentern Dev's logo is the same in blue, to tell it from the real app:
/// the logo's greens with their green and blue channels swapped (#07834A →
/// #074A83), as `scripts/dev-install.sh` does to the launcher's icon. Only
/// the logo and its colours (the window icon, Settings → About,
/// onboarding); the Tern themes stay green. A release never takes it.
pub(crate) fn dev_blue(rgba: &mut [u8]) {
    if opentern_core::dev_copy() {
        for px in rgba.as_chunks_mut::<4>().0 {
            px.swap(1, 2);
        }
    }
}

/// One of the logo's colours, blue in Opentern Dev ([`dev_blue`]).
pub(crate) fn brand(c: Color32) -> Color32 {
    if opentern_core::dev_copy() {
        Color32::from_rgba_premultiplied(c.r(), c.b(), c.g(), c.a())
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::baseline_shift;

    const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");

    /// Each bundled script's font moves onto Inter's baseline by its own
    /// metrics: Noto Sans SC and JP (ascent 1160, descent -288 over 1000)
    /// sat 0.072 em below Inter (1984, -494 over 2048); Noto Sans
    /// Devanagari (896, -408) 0.12 em above; the Cyrillic is Inter's own.
    #[test]
    fn fallback_fonts_sit_on_the_interface_fonts_baseline() {
        let shift = |bytes: &[u8]| baseline_shift(bytes, 0, INTER);
        let near = |got: f32, want: f32| assert!((got - want).abs() < 1e-3, "{got} not {want}");
        assert_eq!(shift(INTER), 0.0);
        near(
            shift(include_bytes!("../assets/fonts/i18n/chinese-Regular.ttf")),
            -0.0722,
        );
        near(
            shift(include_bytes!("../assets/fonts/i18n/japanese-Medium.ttf")),
            -0.0722,
        );
        near(
            shift(include_bytes!("../assets/fonts/i18n/devanagari-Regular.ttf")),
            0.1198,
        );
        near(shift(include_bytes!("../assets/fonts/i18n/cyrillic-Regular.ttf")), 0.0);
        // A font that can't be read stays where it is.
        assert_eq!(baseline_shift(b"not a font", 0, INTER), 0.0);
    }

    /// The styled letters scripts' tables use (some write
    /// their labels in them) have a font: they drew as boxes.
    #[test]
    fn emoji_have_a_font_and_join_up() {
        let ctx = egui::Context::default();
        super::install_fonts(&ctx, "Inter");
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            for id in [super::regular(14.0), super::medium(14.0), egui::FontId::monospace(14.0)] {
                ui.fonts_mut(|f| {
                    for c in "🤣🙂🤔🥳🟢🚀🔥🫡🫨🪙".chars() {
                        assert!(f.has_glyph(&id, c), "{c} in {id:?}");
                    }
                    let mut width = |s: &str| f.layout_no_wrap(s.into(), id.clone(), egui::Color32::WHITE).size().x;
                    let one = width("🙂");
                    for s in ["🇮🇳", "👍🏽", "👨‍👩‍👧"] {
                        assert!(width(s) < one * 1.5, "{s} is one picture");
                    }
                });
            }
        });
        out.textures_delta.clear();
    }

    #[test]
    fn styled_letters_have_a_font() {
        use skrifa::MetadataProvider;
        let font = skrifa::FontRef::new(include_bytes!("../assets/fonts/i18n/math-Regular.ttf")).unwrap();
        let map = font.charmap();
        for c in "𝐄𝐪𝐮𝐢𝐭𝐲 𝙎𝙤𝙧𝙩𝙞𝙣𝙤 𝘽𝙖𝙘𝙠𝙩𝙚𝙨𝙩𝙞𝙣𝙜 𝓝𝓮𝓽 𝓟𝓻𝓸𝓯𝓲𝓽 𝟏𝟐𝟑"
            .chars()
            .filter(|c| *c != ' ')
        {
            assert!(map.map(c).is_some(), "no glyph for {c} (U+{:X})", c as u32);
        }
    }
}
