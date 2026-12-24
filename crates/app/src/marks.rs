//! An index's own logo: an icon or an emoji on a softly tinted tile, picked
//! in the index's dialog. Until one is picked, the index's name chooses
//! ("Private Banks" gets a bank), so a new index never starts faceless.
//!
//! The tint and its ink are shared with the discs of symbols that have no
//! logo (`logos::letter_disc`).

use crate::i18n::tr;
use crate::icons::ph;
use crate::motion::{self, lerp_color};
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets as w;
use egui::{Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, Ui, pos2, vec2};
use opentern_series::Rgba;
use serde::{Deserialize, Serialize};

/// The colours offered, and those a name gets on its own.
pub const COLORS: [u32; 10] = [
    0x5B6CF0, 0x2F86EB, 0x14A3C7, 0x12A594, 0x46A758, 0xD9981A, 0xF0762B, 0xE5484D, 0xE0529C, 0x9B5DE5,
];

/// What an index wears, as saved with it: what isn't picked follows its name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    /// An icon's name (`ICONS`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// An emoji; it wins over the icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgba>,
}

/// A mark ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub glyph: String,
    pub emoji: bool,
    pub color: Color32,
}

impl Mark {
    /// How it looks on an index called `name`. (Anything unknown, as from
    /// a newer version's export, falls back to the name's own.)
    pub fn look(&self, name: &str) -> Look {
        let color = match self.color {
            Some(c) => Color32::from_rgb(c.r(), c.g(), c.b()),
            None => color_of(name),
        };
        if let Some(e) = self.emoji.as_deref().filter(|e| crate::emoji::is_one(e)) {
            return Look {
                glyph: e.to_string(),
                emoji: true,
                color,
            };
        }
        let icon = self.icon.as_deref().and_then(glyph);
        Look {
            glyph: icon
                .unwrap_or_else(|| glyph(icon_for(name)).unwrap_or(ph::STACK))
                .to_string(),
            emoji: false,
            color,
        }
    }
}

/// A colour that stays with a name.
pub fn color_of(name: &str) -> Color32 {
    let h = name
        .bytes()
        .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    // (Mixed once more: names that end alike landed on the same few.)
    let h = (h ^ (h >> 15)).wrapping_mul(0x9E37_79B1) >> 16;
    let c = COLORS[h as usize % COLORS.len()];
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// The soft wash behind a mark of this colour, and the colour drawn on it.
pub fn tint(t: &Theme, c: Color32) -> (Color32, Color32) {
    if t.dark {
        (lerp_color(t.bg, c, 0.26), lerp_color(c, Color32::WHITE, 0.38))
    } else {
        (lerp_color(Color32::WHITE, c, 0.2), lerp_color(c, Color32::BLACK, 0.22))
    }
}

/// Draws a mark as a tile in `r` (a square).
pub fn paint(p: &egui::Painter, t: &Theme, look: &Look, r: Rect) {
    let (wash, ink) = tint(t, look.color);
    let side = r.width();
    p.rect_filled(r, CornerRadius::same((side * 0.29).round() as u8), wash);
    let size = side * if look.emoji { 0.56 } else { 0.64 };
    p.text(
        r.center(),
        Align2::CENTER_CENTER,
        &look.glyph,
        theme::regular(size),
        ink,
    );
}

macro_rules! icons {
    ($($name:literal $glyph:ident $words:literal,)*) => {
        /// Every icon offered: its saved name, its glyph, and more words
        /// it's found by. Related ones sit together.
        pub const ICONS: &[(&str, &str, &str)] = &[$(($name, ph::$glyph, $words),)*];
    };
}

icons! {
    "stack" STACK "layers index basket",
    "bank" BANK "finance",
    "piggy bank" PIGGY_BANK "savings dividend",
    "credit card" CREDIT_CARD "payment",
    "wallet" WALLET "money",
    "coins" COINS "money gold",
    "hand with coins" HAND_COINS "loan lending nbfc finance",
    "money" MONEY "cash notes",
    "vault" VAULT "safe depository",
    "chart" CHART_LINE_UP "growth stocks broker",
    "bars" CHART_BAR "exchange stocks",
    "pie" CHART_PIE_SLICE "asset management funds",
    "trend" TREND_UP "momentum growth",
    "scales" SCALES "value balance law",
    "percent" PERCENT "yield rate",
    "rupee" CURRENCY_INR "india money",
    "dollar" CURRENCY_DOLLAR "usd money",
    "bitcoin" CURRENCY_BTC "crypto coin",
    "briefcase" BRIEFCASE "business investment",
    "handshake" HANDSHAKE "services deal",
    "umbrella" UMBRELLA "insurance",
    "shield" SHIELD_CHECK "security insurance",
    "house" HOUSE_LINE "home housing",
    "apartments" BUILDING_APARTMENT "residential real estate",
    "buildings" BUILDINGS "real estate office",
    "crane" CRANE_TOWER "construction infrastructure",
    "hard hat" HARD_HAT "construction",
    "wall" WALL "cement bricks",
    "paint roller" PAINT_ROLLER "paints",
    "factory" FACTORY "industry manufacturing",
    "gear" GEAR "machinery engineering",
    "wrench" WRENCH "tools",
    "hammer" HAMMER "metal tools",
    "nut" NUT "steel iron metal",
    "cube" CUBE "aluminium material",
    "hexagon" HEXAGON "metal",
    "shovel" SHOVEL "coal mining",
    "mountains" MOUNTAINS "mining outdoor",
    "car" CAR "auto passenger vehicles",
    "engine" ENGINE "auto components parts",
    "tyre" TIRE "tire rubber",
    "motorcycle" MOTORCYCLE "two wheeler bike",
    "bicycle" BICYCLE "bike",
    "truck" TRUCK "commercial vehicles",
    "bus" BUS "transport",
    "tractor" TRACTOR "farm agriculture",
    "train" TRAIN "railway wagons",
    "plane" AIRPLANE_TILT "aviation airlines travel",
    "boat" BOAT "shipping shipbuilding",
    "anchor" ANCHOR "port marine",
    "container" SHIPPING_CONTAINER "port shipping cargo",
    "package" PACKAGE "logistics delivery",
    "rocket" ROCKET_LAUNCH "space startup",
    "star shield" SHIELD_STAR "defence defense aerospace",
    "lightning" LIGHTNING "power electricity energy",
    "plugs" PLUGS_CONNECTED "cables wires transmission",
    "plug" PLUG "electrical",
    "battery" BATTERY_CHARGING "ev storage",
    "light bulb" LIGHTBULB "electrical ideas",
    "solar" SOLAR_PANEL "renewable sun",
    "windmill" WINDMILL "wind renewable",
    "sun" SUN "solar",
    "flame" FLAME "gas lng cng lpg",
    "gas pump" GAS_PUMP "oil petrol fuel refinery",
    "drop" DROP "water oil",
    "atom" ATOM "nuclear science",
    "chip" CPU "semiconductor technology",
    "code" CODE "software it",
    "cloud" CLOUD "software saas",
    "database" DATABASE "data",
    "headset" HEADSET "it services support",
    "robot" ROBOT "ai automation",
    "phone" DEVICE_MOBILE "fintech mobile",
    "tap to pay" CONTACTLESS_PAYMENT "fintech payment",
    "desktop" DESKTOP "computer",
    "cell tower" CELL_TOWER "telecom network",
    "television" TELEVISION "media",
    "film" FILM_SLATE "entertainment media movies",
    "music" MUSIC_NOTES "entertainment",
    "game controller" GAME_CONTROLLER "gaming",
    "newspaper" NEWSPAPER "media news",
    "pill" PILL "pharma drugs medicine",
    "hospital" HOSPITAL "healthcare",
    "stethoscope" STETHOSCOPE "doctor healthcare",
    "heartbeat" HEARTBEAT "life insurance health",
    "test tube" TEST_TUBE "diagnostics labs",
    "dna" DNA "biotech",
    "flask" FLASK "chemicals",
    "plant" PLANT "fertilizer agriculture",
    "leaf" LEAF "green esg agrochemicals",
    "grain" GRAINS "wheat animal feed agriculture",
    "tree" TREE "forest paper",
    "cow" COW "dairy milk cattle",
    "paw" PAW_PRINT "animal pets",
    "fish" FISH "seafood",
    "cart" SHOPPING_CART "retail ecommerce",
    "shop" STOREFRONT "retail store",
    "basket" BASKET "fmcg consumer staples",
    "cookie" COOKIE "packaged foods snacks",
    "fork and knife" FORK_KNIFE "restaurant food",
    "cup" COFFEE "tea coffee",
    "beer" BEER_STEIN "brewery drinks",
    "wine" WINE "distillery drinks",
    "cigarette" CIGARETTE "tobacco",
    "washing machine" WASHING_MACHINE "household appliances durables",
    "fan" FAN "appliances cooling",
    "soap" HAND_SOAP "personal care",
    "jar" JAR "plastic packaging",
    "recycle" RECYCLE "plastic waste",
    "t-shirt" T_SHIRT "textile clothing apparel",
    "handbag" HANDBAG "luxury fashion",
    "diamond" DIAMOND "gems jewellery",
    "watch" WATCH "luxury time",
    "crown" CROWN "leaders best luxury",
    "bed" BED "hotels resorts hospitality",
    "suitcase" SUITCASE_ROLLING "travel tourism",
    "island" ISLAND "resort travel holiday",
    "graduation cap" GRADUATION_CAP "education",
    "book" BOOK_OPEN "education publishing",
    "globe" GLOBE "world international",
    "flag" FLAG "country",
    "trophy" TROPHY "winners best",
    "medal" MEDAL "quality best",
    "target" TARGET "focus",
    "star" STAR "favorite favourite",
    "heart" HEART "favorite favourite",
    "sparkle" SPARKLE "new ai",
    "fire" FIRE "hot",
    "gift" GIFT "present",
    "lifebuoy" LIFEBUOY "defensive safety",
    "barbell" BARBELL "fitness sport",
    "football" SOCCER_BALL "sport",
}

/// An icon by its saved name.
pub fn glyph(name: &str) -> Option<&'static str> {
    ICONS.iter().find(|i| i.0 == name).map(|i| i.1)
}

/// The words in an index's name that choose its icon, the more telling
/// ones first. A word matches from its start; one ending in `$`, whole.
const BY_NAME: &[(&str, &str)] = &[
    ("cable wire", "plugs"),
    ("wheeler motorcycle scooter bike$ bikes$", "motorcycle"),
    ("tyre tire$ tires$ rubber", "tyre"),
    ("defence defense military", "star shield"),
    ("aerospace space$ rocket", "rocket"),
    ("airline aviation airport", "plane"),
    ("railway rail$ rails$ train wagon", "train"),
    ("port$ ports$ marine", "anchor"),
    ("ship$ ships$ shipping shipbuilding", "boat"),
    ("logistic courier freight cargo", "package"),
    ("residential apartment", "apartments"),
    ("commercial truck", "truck"),
    ("tractor", "tractor"),
    ("component ancillar", "engine"),
    ("passenger auto$ autos$ automobile automotive vehicle car$ cars$", "car"),
    ("housing home$ homes$", "house"),
    ("real$ realty reit$ reits$ propert", "buildings"),
    ("cement brick", "wall"),
    ("construction infra infrastructure", "crane"),
    ("paint", "paint roller"),
    ("life$", "heartbeat"),
    ("insurance insurer", "umbrella"),
    ("asset$ mutual$ wealth", "pie"),
    ("depositor custod", "vault"),
    ("broker stockbroking", "chart"),
    ("fintech payment", "phone"),
    ("dividend saving", "piggy bank"),
    ("bank banks", "bank"),
    ("nbfc lend loan microfinance credit", "hand with coins"),
    ("invest holding", "briefcase"),
    ("crypto bitcoin blockchain", "bitcoin"),
    ("gold$ silver$ precious", "coins"),
    ("washing appliance durable", "washing machine"),
    ("transmission grid$", "plugs"),
    ("solar renewable clean$", "solar"),
    ("wind$", "windmill"),
    ("batter ev$ evs$", "battery"),
    ("nuclear uranium", "atom"),
    ("electrical", "plug"),
    ("power electric utilit energy", "lightning"),
    ("refiner petrol oil$ fuel", "gas pump"),
    ("lpg cng lng gas$ gases$", "flame"),
    ("coal mining miner", "shovel"),
    ("steel iron$", "nut"),
    ("alumin copper zinc", "cube"),
    ("metal", "hammer"),
    ("hotel resort hospitality", "bed"),
    ("travel touris leisure", "suitcase"),
    ("restaurant dining", "fork and knife"),
    ("hospit health", "hospital"),
    ("diagnostic lab$ labs$", "test tube"),
    ("biotech gene$ genom", "dna"),
    ("pharma drug medicine", "pill"),
    ("dairy milk", "cow"),
    ("animal poultry", "grain"),
    ("fertili", "plant"),
    ("pesticide agro agri farm crop", "leaf"),
    ("chemical", "flask"),
    ("brew beer$", "beer"),
    ("distill wine spirit alcohol liquor", "wine"),
    ("tobacco cigar", "cigarette"),
    ("tea$ coffee", "cup"),
    ("food snack sugar", "cookie"),
    ("fmcg staple consumer$", "basket"),
    ("commerce", "cart"),
    ("retail store$ stores$", "shop"),
    ("textile apparel cloth fashion garment", "t-shirt"),
    ("gem$ gems$ jewel diamond", "diamond"),
    ("watches luxury", "watch"),
    ("personal beauty cosmetic hygiene", "soap"),
    ("plastic packaging", "jar"),
    ("paper$ wood", "tree"),
    ("telecom network", "cell tower"),
    ("media$ entertainment film movie", "film"),
    ("gaming game$ games$", "game controller"),
    ("education school", "graduation cap"),
    ("semiconductor chip$ chips$ hardware", "chip"),
    ("ai$ robot automation", "robot"),
    ("cyber security", "shield"),
    ("cloud saas", "cloud"),
    ("software", "code"),
    ("enabled bpo$ outsourc", "headset"),
    ("data$", "database"),
    ("exchange", "bars"),
    ("tech technology it$", "chip"),
    ("financ", "hand with coins"),
    ("momentum growth", "trend"),
    ("value$", "scales"),
    ("quality", "medal"),
    ("magnificent leader best$ top$", "crown"),
    ("global world international", "globe"),
    ("machine engineering capital$ equipment", "gear"),
    ("industr manufactur", "factory"),
    ("service", "handshake"),
];

/// The icon an index's name asks for.
pub fn icon_for(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let hit = |want: &&str| match want.strip_suffix('$') {
        Some(whole) => words.contains(&whole),
        None => words.iter().any(|w| w.starts_with(*want)),
    };
    BY_NAME
        .iter()
        .find(|(wants, _)| wants.split(' ').any(|x| hit(&x)))
        .map_or("stack", |x| x.1)
}

/// The emoji offered, and words they're found by; any other can be typed or
/// pasted into the search.
#[rustfmt::skip]
const EMOJI: &[(&str, &str)] = &[
    ("🏦", "bank finance"), ("💰", "money bag"), ("🪙", "coin gold"), ("💵", "dollar cash money"),
    ("💳", "credit card payment"), ("📈", "chart growth up stocks"), ("📉", "chart down"), ("📊", "bar chart"),
    ("💹", "chart yen market"), ("🐂", "bull ox"), ("🐻", "bear"), ("🚀", "rocket moon momentum"),
    ("🌙", "moon"), ("⭐", "star"), ("🔥", "fire hot"), ("💎", "gem diamond jewellery"),
    ("👑", "crown king leader"), ("🏆", "trophy winner"), ("🥇", "medal gold first"), ("🎯", "target"),
    ("🚗", "car auto vehicle"), ("🏎️", "racing car"), ("🏍️", "motorcycle two wheeler bike"), ("🛵", "scooter two wheeler"),
    ("🚚", "truck commercial delivery"), ("🚜", "tractor farm"), ("🚌", "bus"), ("🚲", "bicycle bike"),
    ("🚆", "train railway"), ("✈️", "plane aviation airline"), ("🚁", "helicopter"), ("🚢", "ship shipping"),
    ("⚓", "anchor port"), ("📦", "package logistics"), ("🛞", "wheel tyre tire"), ("⛽", "fuel petrol gas oil"),
    ("🛢️", "oil barrel"), ("⚡", "lightning power electricity"), ("🔌", "plug electrical cable"), ("🔋", "battery ev"),
    ("💡", "bulb light idea"), ("☀️", "sun solar"), ("🌬️", "wind"), ("☢️", "nuclear uranium"),
    ("🏭", "factory industry"), ("🏗️", "crane construction"), ("🧱", "brick cement"), ("🏠", "house home housing"),
    ("🏢", "office building real estate"), ("🏙️", "city real estate"), ("⚙️", "gear machinery"), ("🔩", "nut bolt steel metal"),
    ("🔨", "hammer tools"), ("⛏️", "pick mining coal"), ("🪨", "rock coal mining"), ("🎨", "paint art"),
    ("💻", "laptop software it"), ("🖥️", "computer desktop"), ("📱", "phone mobile fintech"), ("🤖", "robot ai"),
    ("🧠", "brain ai"), ("☁️", "cloud"), ("🛰️", "satellite space"), ("📡", "antenna telecom"),
    ("🎮", "game gaming"), ("🎬", "film movies media"), ("📺", "television media"), ("🎵", "music"),
    ("💊", "pill pharma medicine"), ("🏥", "hospital healthcare"), ("🩺", "stethoscope doctor"), ("🧬", "dna biotech"),
    ("🧪", "test tube chemical"), ("🔬", "microscope lab"), ("🌱", "plant seedling fertilizer"), ("🌾", "grain wheat agriculture"),
    ("🌿", "leaf herb green"), ("🌳", "tree forest"), ("🐄", "cow dairy"), ("🥛", "milk dairy"),
    ("🐾", "paw animal"), ("🐟", "fish"), ("🛒", "cart shopping retail"), ("🛍️", "shopping bags retail"),
    ("🏪", "store shop"), ("🍪", "cookie food snack"), ("🍔", "burger food restaurant"), ("🍕", "pizza food restaurant"),
    ("🍽️", "plate restaurant dining"), ("☕", "coffee tea"), ("🍺", "beer brewery"), ("🍷", "wine"),
    ("🥃", "whisky spirits distillery"), ("🍬", "candy sugar"), ("👕", "shirt textile clothes"), ("👗", "dress fashion"),
    ("👟", "shoe sneaker"), ("👜", "handbag luxury"), ("💍", "ring jewellery"), ("⌚", "watch"),
    ("💄", "lipstick beauty personal care"), ("🧴", "lotion personal care"), ("🧼", "soap"), ("♻️", "recycle"),
    ("🏨", "hotel"), ("🏖️", "beach resort travel"), ("🧳", "suitcase travel"), ("🎓", "graduation education"),
    ("☂️", "umbrella insurance"), ("🛡️", "shield defence security"), ("❤️", "heart"), ("🎁", "gift"),
    ("🌍", "globe world"), ("🌏", "globe asia world"), ("🇮🇳", "india flag"), ("🇺🇸", "usa united states flag"),
    ("🇬🇧", "uk britain flag"), ("🇪🇺", "europe flag"), ("🇯🇵", "japan flag"), ("🇧🇷", "brazil flag"),
    ("🦄", "unicorn startup"), ("🐳", "whale"), ("🦈", "shark"), ("🍀", "clover luck"),
];

/// A button wearing the mark, which opens the picker. `name`: the index's,
/// for what isn't picked.
pub fn button(ui: &mut Ui, t: &Theme, mark: &mut Mark, name: &str, side: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    paint(ui.painter(), t, &mark.look(name), r);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let lit = if open { 1.0 } else { motion::hover(&resp) };
    if lit > 0.0 {
        ui.painter().rect_stroke(
            r,
            CornerRadius::same((side * 0.29).round() as u8),
            Stroke::new(1.5, motion::with_alpha(t.accent, lit)),
            egui::StrokeKind::Inside,
        );
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let resp = if open { resp } else { resp.tip(tr("Icon")) };
    egui::Popup::from_toggle_button_response(&resp)
        .gap(6.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| picker(ui, t, mark, name));
    resp
}

const CELL: f32 = 36.0;
const COLUMNS: usize = 10;

/// The picker's own state, kept while the app runs.
#[derive(Clone, Default)]
struct State {
    /// The emoji side; None: whichever the mark is.
    emoji: Option<bool>,
    query: String,
    custom: bool,
}

pub(crate) fn picker(ui: &mut Ui, t: &Theme, mark: &mut Mark, name: &str) {
    let id = Id::new("mark-picker");
    let mut s: State = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let width = CELL * COLUMNS as f32;
    ui.set_width(width);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let look = mark.look(name);
    let mut emoji = s.emoji.unwrap_or(look.emoji);
    ui.horizontal(|ui| {
        if w::segmented(ui, t, &mut emoji, &[(false, tr("Icon")), (true, tr("Emoji"))]) {
            s.emoji = Some(emoji);
            s.query.clear();
        }
        ui.add_space(8.0);
        let room = ui.available_width();
        w::search_field(ui, t, &mut s.query, tr("Search"), room);
    });
    ui.add_space(10.0);
    colors(ui, t, mark, &look, &mut s.custom);
    ui.add_space(10.0);
    let q = s.query.trim().to_lowercase();
    let found = |name: &str, words: &str| {
        q.is_empty()
            || q.split_whitespace()
                .all(|x| name.split(' ').chain(words.split(' ')).any(|w| w.starts_with(x)))
    };
    // (Name to show, glyph.)
    let mut cells: Vec<(&str, &str)> = Vec::new();
    let typed = s.query.trim().to_string();
    if emoji {
        if crate::emoji::is_one(&typed) {
            cells.push(("", &typed));
        }
        cells.extend(EMOJI.iter().filter(|e| found("", e.1)).map(|e| ("", e.0)));
    } else {
        cells.extend(ICONS.iter().filter(|i| found(i.0, i.2)).map(|i| (i.0, i.1)));
    }
    let rows = cells.len().div_ceil(COLUMNS);
    let (_, ink) = tint(t, look.color);
    egui::ScrollArea::vertical()
        .id_salt(("mark-grid", emoji))
        .auto_shrink([false, false])
        .max_height(CELL * 6.0)
        .show_rows(ui, CELL, rows, |ui, shown| {
            for row in shown {
                ui.horizontal(|ui| {
                    for (label, glyph) in cells.iter().skip(row * COLUMNS).take(COLUMNS) {
                        let (r, resp) = ui.allocate_exact_size(vec2(CELL, CELL), Sense::click());
                        let on = look.emoji == emoji && look.glyph == *glyph;
                        let tile = r.shrink(1.0);
                        let hover = motion::hover(&resp);
                        if on {
                            paint(ui.painter(), t, &look, tile);
                        } else {
                            let p = ui.painter();
                            p.rect_filled(tile, 10, motion::with_alpha(t.hover_wash(), hover));
                            let c = lerp_color(t.text2, ink, hover);
                            p.text(
                                r.center(),
                                Align2::CENTER_CENTER,
                                glyph,
                                theme::regular(if emoji { 19.0 } else { 20.0 }),
                                c,
                            );
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            (mark.icon, mark.emoji) = if emoji {
                                (None, Some(glyph.to_string()))
                            } else {
                                (Some(label.to_string()), None)
                            };
                        }
                    }
                });
            }
        });
    ui.data_mut(|d| d.insert_temp(id, s));
}

/// The colours in a row, the last one your own.
fn colors(ui: &mut Ui, t: &Theme, mark: &mut Mark, look: &Look, custom: &mut bool) {
    let mut own = true;
    ui.horizontal(|ui| {
        let gap = (ui.available_width() - 24.0 * (COLORS.len() + 1) as f32) / COLORS.len() as f32;
        ui.spacing_mut().item_spacing.x = gap;
        let ring = |ui: &Ui, r: Rect, c: Color32, k: f32| {
            let s = Stroke::new(1.5, motion::with_alpha(c, k));
            ui.painter().circle_stroke(r.center(), 11.25, s);
        };
        for hex in COLORS {
            let c = Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
            let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let on = look.color == c;
            own &= !on;
            ui.painter().circle_filled(r.center(), 8.0, c);
            ring(ui, r, c, if on { 1.0 } else { motion::hover(&resp) * 0.5 });
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                mark.color = Some(Rgba::hex(hex));
                *custom = false;
            }
        }
        let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
        if own {
            ui.painter().circle_filled(r.center(), 8.0, look.color);
            ring(ui, r, look.color, 1.0);
        } else {
            let c = lerp_color(t.text2, t.text, motion::hover(&resp));
            let font = theme::regular(17.0);
            ui.painter()
                .text(r.center(), Align2::CENTER_CENTER, ph::PALETTE, font, c);
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.tip(tr("Custom")).clicked() {
            *custom = !*custom;
        }
    });
    if *custom {
        ui.add_space(10.0);
        let mut c = mark
            .color
            .unwrap_or_else(|| Rgba::hex(u32::from_be_bytes([0, look.color.r(), look.color.g(), look.color.b()])));
        if crate::dialogs::color::custom_picker(ui, t, &mut c) {
            mark.color = Some(c);
        }
    }
}

/// Where a mark sits when a logo of radius `r` would be drawn at `c`.
pub fn tile(c: egui::Pos2, r: f32) -> Rect {
    Rect::from_center_size(pos2(c.x, c.y), vec2(r * 2.0, r * 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_choose_a_fitting_icon() {
        for (name, icon) in [
            ("Private Banks", "bank"),
            ("Auto - Two Wheeler", "motorcycle"),
            ("Passenger Vehicles", "car"),
            ("Auto Components", "engine"),
            ("Commercial Vehicles", "truck"),
            ("Housing Finance Company", "house"),
            ("Pharma", "pill"),
            ("Hotels & Resorts", "bed"),
            ("Life Insurance", "heartbeat"),
            ("General Insurance", "umbrella"),
            ("Port & Port services", "anchor"),
            ("My portfolio", "stack"),
            ("Software & Consulting", "code"),
            ("IT Enabled Services", "headset"),
            ("Power Transmission & Distribution", "plugs"),
            ("Asset Management", "pie"),
            ("Iron & Steel", "nut"),
            ("Magnificent 7", "crown"),
            ("Eigene Auswahl", "stack"),
            ("", "stack"),
        ] {
            assert_eq!(icon_for(name), icon, "{name}");
        }
        for (_, icon) in BY_NAME {
            assert!(glyph(icon).is_some(), "{icon} isn't in ICONS");
        }
    }

    #[test]
    fn every_icon_and_emoji_is_its_own_and_can_be_drawn() {
        let mut names: Vec<_> = ICONS.iter().map(|i| i.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ICONS.len());
        for (e, _) in EMOJI {
            assert!(crate::emoji::is_one(e), "{e} has no picture");
        }
        assert!(!crate::emoji::is_one("abc") && !crate::emoji::is_one("") && !crate::emoji::is_one("🚗🚗"));
    }

    /// An import can hold anything: what isn't known falls back to the
    /// name's own icon.
    #[test]
    fn an_unknown_mark_falls_back() {
        let m = Mark {
            icon: Some("no such icon".into()),
            emoji: Some("<script>".into()),
            color: None,
        };
        assert_eq!(m.look("Metal"), Mark::default().look("Metal"));
        let saved = serde_json::to_string(&Mark::default()).unwrap();
        assert_eq!(saved, "{}");
        let picked = Mark {
            emoji: Some("🚗".into()),
            color: Some(Rgba::hex(0x112233)),
            ..Mark::default()
        };
        let look = picked.look("Metal");
        assert!(look.emoji && look.color == Color32::from_rgb(0x11, 0x22, 0x33));
        let back: Mark = serde_json::from_str(&serde_json::to_string(&picked).unwrap()).unwrap();
        assert_eq!(back, picked);
    }
}
