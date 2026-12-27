//! The agent's `appearance` (candle and chart colours, themes), `templates`
//! (chart, indicator and screener templates) and `layouts` (saved layouts)
//! tools.

use super::control::{Wait, Waiting, flag, iso, norm, num, st};
use super::more::hex;
use super::tools::{error, pretty, text};
use crate::app::App;
use crate::chart::style::{ChartStyle, ThemeColors};
use crate::desk::NotDeleted;
use crate::dialogs::{Modal, TemplateKind};
use crate::screener::ScreenTemplate;
use crate::shell::{TEMPLATE_FAVS, Tab};
use crate::theme::THEMES;
use opentern_series::Rgba;
use serde_json::{Value, json};
use std::time::Instant;

/// Which charts a look goes to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Scope {
    Chart,
    Workspace,
    All,
}

impl Scope {
    pub fn of(a: &Value) -> Result<Scope, String> {
        Ok(match norm(st(a, "scope")).as_str() {
            "chart" | "active" | "thischart" => Scope::Chart,
            "" | "workspace" | "thisworkspace" => Scope::Workspace,
            "all" | "app" | "everywhere" | "allcharts" => Scope::All,
            o => return Err(format!("scope is chart, workspace or all, not \"{o}\".")),
        })
    }

    pub(super) fn on(self) -> &'static str {
        match self {
            Scope::Chart => "the active chart",
            Scope::Workspace => "every chart in this workspace",
            Scope::All => "every chart, and new ones",
        }
    }
}

/// A colour as the agent writes it: #RRGGBB, #RRGGBBAA or a name.
pub(super) fn parse_colour(s: &str) -> Option<Rgba> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix('#') {
        let v = u32::from_str_radix(h, 16).ok()?;
        return match h.len() {
            6 => Some(Rgba::hex(v)),
            8 => Some(Rgba(v)),
            _ => None,
        };
    }
    Some(Rgba::hex(match norm(s).as_str() {
        "red" => 0xF23645,
        "green" => 0x089981,
        "blue" => 0x2962FF,
        "lightblue" | "skyblue" => 0x5B9CF6,
        "navy" | "darkblue" => 0x1A237E,
        "orange" => 0xFF9800,
        "yellow" => 0xFFEB3B,
        "gold" => 0xFFC107,
        "purple" => 0x9C27B0,
        "pink" => 0xE91E63,
        "teal" => 0x009688,
        "cyan" => 0x00BCD4,
        "lime" => 0x8BC34A,
        "brown" => 0x795548,
        "gray" | "grey" => 0x787B86,
        "lightgray" | "lightgrey" => 0xB2B5BE,
        "darkgray" | "darkgrey" => 0x363A45,
        "white" => 0xFFFFFF,
        "black" => 0x000000,
        _ => return None,
    }))
}

/// Everything a look can say.
const LOOK: [&str; 24] = [
    "up",
    "down",
    "up_body",
    "down_body",
    "up_border",
    "down_border",
    "up_wick",
    "down_wick",
    "line",
    "baseline_up",
    "baseline_down",
    "background",
    "background_bottom",
    "grid",
    "grid_vertical",
    "grid_horizontal",
    "crosshair",
    "scale_text",
    "bodies",
    "borders",
    "wicks",
    "watermark",
    "countdown",
    "color_on_prev_close",
];

/// Changes a chart's look by what `look` says. "theme" (or null) gives a
/// canvas colour back to the app theme.
pub(super) fn patch(s: &mut ChartStyle, look: &Value) -> Result<(), String> {
    let Some(o) = look.as_object() else {
        return Err("look is an object, e.g. {\"up\": \"#2962FF\", \"down\": \"orange\"}.".into());
    };
    if let Some(k) = o.keys().find(|k| !LOOK.contains(&k.as_str())) {
        return Err(format!("look has no \"{k}\". It takes: {}.", LOOK.join(", ")));
    }
    let colour = |k: &str| -> Result<Option<Rgba>, String> {
        match o.get(k) {
            None => Ok(None),
            Some(v) => v.as_str().and_then(parse_colour).map(Some).ok_or(format!(
                "\"{k}\" needs a colour: #RRGGBB (or #RRGGBBAA), or a name like blue."
            )),
        }
    };
    // `Some(None)`: the theme's.
    let canvas = |k: &str| -> Result<Option<Option<Rgba>>, String> {
        match o.get(k) {
            Some(Value::Null) => Ok(Some(None)),
            Some(Value::String(t)) if matches!(norm(t).as_str(), "theme" | "default" | "none") => Ok(Some(None)),
            _ => Ok(colour(k)?.map(Some)),
        }
    };
    if let Some(c) = colour("up")? {
        (s.up_body, s.up_border, s.up_wick) = (c, c, c);
    }
    if let Some(c) = colour("down")? {
        (s.down_body, s.down_border, s.down_wick) = (c, c, c);
    }
    for (k, to) in [
        ("up_body", &mut s.up_body),
        ("down_body", &mut s.down_body),
        ("up_border", &mut s.up_border),
        ("down_border", &mut s.down_border),
        ("up_wick", &mut s.up_wick),
        ("down_wick", &mut s.down_wick),
        ("baseline_up", &mut s.baseline_up),
        ("baseline_down", &mut s.baseline_down),
    ] {
        if let Some(c) = colour(k)? {
            *to = c;
        }
    }
    if let Some(c) = colour("line")? {
        (s.line_color, s.area_top, s.area_bottom) = (c, c.transp(72), c.transp(100));
    }
    if let Some(c) = canvas("background")? {
        s.background = c;
        (s.gradient, s.background2) = (false, None);
    }
    if let Some(c) = canvas("background_bottom")? {
        (s.gradient, s.background2) = (c.is_some(), c);
    }
    // The grid: a colour, the theme's, or on and off.
    for (k, vert, horz) in [
        ("grid", true, true),
        ("grid_vertical", true, false),
        ("grid_horizontal", false, true),
    ] {
        let (c, on) = match o.get(k) {
            None => continue,
            Some(Value::Bool(b)) => (None, *b),
            Some(_) => (canvas(k)?, true),
        };
        if vert {
            s.show_grid_vert = on;
            s.grid_vert = c.unwrap_or(s.grid_vert);
        }
        if horz {
            s.show_grid_horz = on;
            s.grid_horz = c.unwrap_or(s.grid_horz);
        }
    }
    if let Some(c) = canvas("crosshair")? {
        s.crosshair = c;
    }
    if let Some(c) = canvas("scale_text")? {
        s.scale_text = c;
    }
    for (k, to) in [
        ("bodies", &mut s.show_body),
        ("borders", &mut s.show_borders),
        ("wicks", &mut s.show_wick),
        ("watermark", &mut s.watermark),
        ("countdown", &mut s.countdown),
        ("color_on_prev_close", &mut s.color_on_prev_close),
    ] {
        match o.get(k) {
            None => {}
            Some(Value::Bool(b)) => *to = *b,
            Some(_) => return Err(format!("\"{k}\" is true or false.")),
        }
    }
    Ok(())
}

/// A look as the agent reads it.
fn look_json(s: &ChartStyle) -> Value {
    let canvas = |c: Option<Rgba>| c.map_or(json!("theme"), |c| json!(hex(c)));
    let grid = |on: bool, c: Option<Rgba>| if on { canvas(c) } else { json!(false) };
    let mut v = json!({
        "up_body": hex(s.up_body), "down_body": hex(s.down_body),
        "up_border": hex(s.up_border), "down_border": hex(s.down_border),
        "up_wick": hex(s.up_wick), "down_wick": hex(s.down_wick),
        "bodies": s.show_body, "borders": s.show_borders, "wicks": s.show_wick,
        "line": hex(s.line_color),
        "baseline_up": hex(s.baseline_up), "baseline_down": hex(s.baseline_down),
        "background": canvas(s.background),
        "grid_vertical": grid(s.show_grid_vert, s.grid_vert),
        "grid_horizontal": grid(s.show_grid_horz, s.grid_horz),
        "crosshair": canvas(s.crosshair), "scale_text": canvas(s.scale_text),
        "watermark": s.watermark, "countdown": s.countdown,
        "color_on_prev_close": s.color_on_prev_close,
    });
    if s.gradient {
        v["background_bottom"] = canvas(s.background2);
    }
    v
}

fn kind_of(a: &Value) -> Result<TemplateKind, String> {
    Ok(match norm(st(a, "kind")).as_str() {
        "chart" | "candle" | "candles" | "look" | "style" => TemplateKind::Chart,
        "indicator" | "indicators" | "study" | "studies" => TemplateKind::Indicators,
        "screener" | "screen" | "scan" => TemplateKind::Screener,
        "drawing" | "drawings" => {
            return Err(
                "Drawing templates are saved from a drawing: use the drawings tool's templates and template actions."
                    .into(),
            );
        }
        "" => return Err("templates needs \"kind\": chart, indicators or screener.".into()),
        o => return Err(format!("No template kind \"{o}\": chart, indicators or screener.")),
    })
}

fn kind_name(k: TemplateKind) -> &'static str {
    match k {
        TemplateKind::Chart => "chart",
        TemplateKind::Indicators => "indicator",
        TemplateKind::Screener => "screener",
        TemplateKind::Drawing(_) => "drawing",
    }
}

impl App {
    // ------------------------------------------------------- appearance

    /// The active chart's look in the theme's colours, changed by `f`.
    fn look_with(&self, f: impl FnOnce(&mut ChartStyle)) -> ChartStyle {
        let mut s = self.chart.style.clone();
        s.follow_theme(&self.theme_now());
        f(&mut s);
        s
    }

    /// Changes the looks in `scope`, each its own (what `f` leaves alone
    /// stays as that chart has it).
    pub(super) fn restyle(&mut self, scope: Scope, f: &dyn Fn(&mut ChartStyle)) {
        let t = self.theme_now();
        let one = |s: &mut ChartStyle| {
            s.follow_theme(&t);
            f(s);
        };
        let active = |a: &mut App| {
            let mut s = a.chart.style.clone();
            one(&mut s);
            a.set_chart_style(s);
        };
        if scope == Scope::Chart {
            return active(self);
        }
        self.each_chart(|a| {
            active(a);
            if scope == Scope::All
                && let Some(g) = &mut a.chart.style_given
            {
                one(g);
            }
        });
        for c in self.multi.hidden() {
            one(&mut c.style);
        }
        if scope == Scope::Workspace {
            return;
        }
        let current = self.ws.current;
        for (i, w) in self.ws.list.iter_mut().enumerate() {
            if i != current {
                for c in w.saved.iter_mut().flat_map(|s| s.charts.iter_mut()) {
                    one(&mut c.style);
                }
            }
        }
        let mut app = self.app_chart_look().unwrap_or_default();
        one(&mut app);
        self.set_app_chart_look(&app);
        self.ws.changed += 1;
        if self.layout_autosave {
            self.save_other_workspaces();
        }
    }

    /// The theme a `theme` call asks for: by name, light, dark or the other
    /// one of the pair (toggle).
    pub(super) fn theme_named(&self, name: &str) -> Result<&'static str, String> {
        let now = self.theme_now();
        let want = norm(name);
        match want.as_str() {
            "toggle" | "other" | "switch" => return Ok(now.pair),
            "dark" | "light" => {
                return Ok(if now.dark == (want == "dark") {
                    now.name
                } else {
                    now.pair
                });
            }
            _ => {}
        }
        THEMES
            .iter()
            .find(|t| norm(t.name) == want)
            .map(|t| t.name)
            .ok_or_else(|| {
                let all: Vec<&str> = THEMES.iter().map(|t| t.name).collect();
                format!(
                    "No theme \"{name}\". Themes: {}; or light, dark, toggle.",
                    all.join(", ")
                )
            })
    }

    pub(crate) fn tool_appearance(&mut self, a: &Value) -> Value {
        let scope = match Scope::of(a) {
            Ok(s) => s,
            Err(e) => return error(e),
        };
        match st(a, "action") {
            "set" => {
                let Some(look) = a.get("look") else {
                    return error("set needs \"look\", e.g. {\"up\": \"blue\", \"down\": \"orange\"}.");
                };
                if let Err(e) = patch(&mut self.chart.style.clone(), look) {
                    return error(e);
                }
                self.restyle(scope, &|s| {
                    let _ = patch(s, look);
                });
                text(format!("Changed {}.", scope.on()))
            }
            "reset" => {
                let own = ThemeColors::of(&self.theme_now());
                self.restyle(scope, &|s| {
                    s.set_colors(own.clone());
                    (s.show_body, s.show_borders, s.show_wick) = (true, true, true);
                    (s.show_grid_vert, s.show_grid_horz) = (true, true);
                });
                text(format!("The theme's own colours are back on {}.", scope.on()))
            }
            "theme" => {
                let (name, up) = (st(a, "name"), norm(st(a, "up_colour")));
                if name.is_empty() && up.is_empty() {
                    return error("theme needs \"name\" (see get), light, dark or toggle; or \"up_colour\".");
                }
                let red_up = match up.as_str() {
                    "" => None,
                    "red" => Some(true),
                    "green" => Some(false),
                    _ => return error("up_colour is green or red."),
                };
                if !name.is_empty() {
                    let name = match self.theme_named(name) {
                        Ok(n) => n,
                        Err(e) => return error(e),
                    };
                    let ctx = self.egui_ctx.clone();
                    self.set_theme(&ctx, name);
                }
                if let Some(on) = red_up {
                    // The colours a look has are the way it's leaving.
                    let left = self.theme_now();
                    self.each_chart(|a| {
                        a.chart.style.follow_theme(&left);
                    });
                    self.set_red_up(on);
                }
                let t = self.theme_now();
                text(format!(
                    "The theme is {}{}. Colours picked by hand are kept per theme.",
                    t.name,
                    if t.red_up { ", red up and green down" } else { "" }
                ))
            }
            "font" => {
                let want = norm(st(a, "name"));
                let Some(f) = crate::theme::FONTS.iter().find(|f| norm(f.name) == want) else {
                    let all: Vec<&str> = crate::theme::FONTS.iter().map(|f| f.name).collect();
                    return error(format!("No font \"{}\". Fonts: {}.", st(a, "name"), all.join(", ")));
                };
                crate::theme::install_fonts(&self.egui_ctx, f.name);
                let s = opentern_core::Settings {
                    font: f.name.into(),
                    ..self.store.settings().clone()
                };
                if let Err(e) = self.store.set_settings(s) {
                    return error(format!("Couldn't save the font: {e}"));
                }
                text(format!("The app's font is {}.", f.name))
            }
            "get" | "" => {
                let t = self.theme_now();
                let of = |dark: bool| {
                    THEMES
                        .iter()
                        .filter(|t| t.dark == dark)
                        .map(|t| t.name)
                        .collect::<Vec<_>>()
                };
                pretty(&json!({
                    "theme": t.name,
                    "up_colour": if t.red_up { "red" } else { "green" },
                    "dark_themes": of(true),
                    "light_themes": of(false),
                    "font": crate::theme::font_by_name(&self.store.settings().font).name,
                    "fonts": crate::theme::FONTS.iter().map(|f| f.name).collect::<Vec<_>>(),
                    "chart_look": look_json(&self.look_with(|_| {})),
                }))
            }
            o => error(format!(
                "appearance has no action \"{o}\". Use get, set, reset, theme or font."
            )),
        }
    }

    // -------------------------------------------------------- templates

    /// A saved template's name as it's written.
    fn template_named(&self, kind: TemplateKind, name: &str) -> Option<String> {
        let list = self.store.templates(&kind.key());
        list.iter()
            .find(|t| t.name == name)
            .or_else(|| list.iter().find(|t| norm(&t.name) == norm(name)))
            .map(|t| t.name.clone())
    }

    fn chart_template(&self, name: &str) -> Option<ChartStyle> {
        let name = self.template_named(TemplateKind::Chart, name)?;
        let list = self.store.templates(&TemplateKind::Chart.key());
        let json = &list.iter().find(|t| t.name == name)?.json;
        let mut s: ChartStyle = serde_json::from_str(json).ok()?;
        s.follow_theme(&self.theme_now());
        Some(s)
    }

    fn templates_json(&self) -> Value {
        let of = |k: TemplateKind| self.store.templates(&k.key()).to_vec();
        let now = self.screener.setup.template();
        let starred = self.store.favorites(TEMPLATE_FAVS);
        json!({
            "chart": of(TemplateKind::Chart).iter().map(|t| {
                let look = serde_json::from_str::<ChartStyle>(&t.json).ok();
                json!({"name": t.name, "up": look.as_ref().map(|s| hex(s.up_body)), "down": look.map(|s| hex(s.down_body))})
            }).collect::<Vec<_>>(),
            "indicators": of(TemplateKind::Indicators).iter().map(|t| {
                let set = serde_json::from_str::<crate::chart::StudyTemplate>(&t.json).ok();
                let ids: Vec<String> = set.iter().flat_map(|s| s.studies.iter().map(|x| x.id.clone())).collect();
                json!({"name": t.name, "indicators": ids, "in_top_bar": starred.contains(&t.name)})
            }).collect::<Vec<_>>(),
            "screener": of(TemplateKind::Screener).iter().map(|t| {
                let s = serde_json::from_str::<ScreenTemplate>(&t.json).unwrap_or_default();
                json!({"name": t.name, "indicators": s.scripts.len(), "filters": s.filters.len(), "in_use": s == now})
            }).collect::<Vec<_>>(),
        })
    }

    pub(crate) fn tool_templates(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        let action = st(a, "action");
        if matches!(action, "list" | "") {
            return Some(pretty(&self.templates_json()));
        }
        let kind = match kind_of(a) {
            Ok(k) => k,
            Err(e) => return Some(error(e)),
        };
        let (name, what) = (st(a, "name"), kind_name(kind));
        if name.is_empty() {
            return Some(error(format!("{action} needs the template's \"name\".")));
        }
        let there = self.template_named(kind, name);
        if action == "save" {
            return Some(self.template_save(kind, name, there, a));
        }
        let Some(name) = there else {
            let list = self.store.templates(&kind.key());
            let all: Vec<&str> = list.iter().map(|t| t.name.as_str()).collect();
            return Some(error(if all.is_empty() {
                format!("There are no {what} templates yet.")
            } else {
                format!("No {what} template \"{name}\". There are: {}.", all.join(", "))
            }));
        };
        Some(match action {
            "delete" => {
                self.delete_template(kind, &name);
                if kind == TemplateKind::Indicators && self.store.favorites(TEMPLATE_FAVS).contains(&name) {
                    self.toggle_favorite(TEMPLATE_FAVS, &name);
                }
                text(format!("Deleted the {what} template {name}."))
            }
            "star" if kind == TemplateKind::Indicators => {
                let on = flag(a, "on").unwrap_or(true);
                if self.store.favorites(TEMPLATE_FAVS).contains(&name) != on {
                    self.toggle_favorite(TEMPLATE_FAVS, &name);
                }
                text(if on {
                    format!("{name} has a button in the top bar.")
                } else {
                    format!("{name} isn't in the top bar.")
                })
            }
            "star" => error("Only indicator templates go in the top bar."),
            "apply" => match kind {
                TemplateKind::Chart => {
                    let scope = match Scope::of(a) {
                        Ok(s) => s,
                        Err(e) => return Some(error(e)),
                    };
                    let Some(mut style) = self.chart_template(&name) else {
                        return Some(error(format!("{name} can't be read.")));
                    };
                    style.timezone = self.timezone.clone();
                    match scope {
                        Scope::Chart => self.set_chart_style(style),
                        Scope::Workspace => self.style_in_workspace(&style),
                        Scope::All => {
                            self.set_app_chart_look(&style);
                            self.each_desk(|a| a.style_everywhere(&style));
                        }
                    }
                    text(format!("{name} is on {}.", scope.on()))
                }
                TemplateKind::Screener => {
                    // Runs, as picking it in the menu does.
                    self.apply_screen_template(&name);
                    self.agent_opens(chat, crate::desk::Piece::Tab(Tab::Screener));
                    if !self.screener.busy() {
                        return Some(self.screener_results(50));
                    }
                    self.claude.waiting.push(Waiting {
                        chat,
                        request: request.to_string(),
                        id: id.clone(),
                        wait: Wait::Screener,
                        since: Instant::now(),
                    });
                    return None;
                }
                _ => {
                    self.agent_adds_study();
                    self.apply_indicator_template(&name);
                    text(format!(
                        "{name} is on the active chart, in place of the indicators that were there."
                    ))
                }
            },
            o => error(format!(
                "templates has no action \"{o}\". Use list, save, apply, delete or star."
            )),
        })
    }

    fn template_save(&mut self, kind: TemplateKind, name: &str, there: Option<String>, a: &Value) -> Value {
        let what = kind_name(kind);
        // One that's there isn't replaced by accident.
        if let Some(n) = &there
            && flag(a, "replace") != Some(true)
        {
            return error(format!(
                "There's already a {what} template called {n}. Pick another name, or pass \"replace\": true if the user wants it replaced."
            ));
        }
        let name = there.unwrap_or_else(|| name.to_string());
        let mut look = None;
        let holds = match kind {
            TemplateKind::Chart => {
                let mut s = self.look_with(|_| {});
                if let Some(l) = a.get("look")
                    && let Err(e) = patch(&mut s, l)
                {
                    return error(e);
                }
                look = Some(s);
                "the chart type, colours, scales and status line".to_string()
            }
            TemplateKind::Indicators => {
                let n = self.chart.saved_studies().len();
                if n == 0 {
                    return error("There are no indicators on the active chart to save. Add them first.");
                }
                format!(
                    "the {n} indicator{} on the active chart, with inputs, looks and panes",
                    if n == 1 { "" } else { "s" }
                )
            }
            _ => {
                let t = self.screener.setup.template();
                if t.is_empty() {
                    return error(
                        "The screener has no indicators or filters to save. Set it up first (screener set or run).",
                    );
                }
                "its indicators, filters and hidden columns (not the list or the interval)".to_string()
            }
        };
        self.save_template(kind, &name, false, look.as_ref());
        if self.template_named(kind, &name).is_none() {
            return error(format!("{name} couldn't be saved."));
        }
        if kind == TemplateKind::Indicators
            && flag(a, "star") == Some(true)
            && !self.store.favorites(TEMPLATE_FAVS).contains(&name)
        {
            self.toggle_favorite(TEMPLATE_FAVS, &name);
        }
        text(format!("Saved the {what} template {name}: {holds}."))
    }

    // ---------------------------------------------------------- layouts

    /// The saved layouts a call can mean: this desk's, and any its
    /// workspaces have open. Another desk's can share a name with one.
    fn layouts_in_reach(&self) -> Vec<opentern_core::LayoutInfo> {
        let mut all = self.layouts_here();
        let open = self
            .store
            .layouts()
            .iter()
            .filter(|l| !self.workspaces_with(l.id).is_empty());
        let more: Vec<_> = open.filter(|l| all.iter().all(|x| x.id != l.id)).cloned().collect();
        all.extend(more);
        all
    }

    fn layouts_called(&self, name: &str) -> Vec<opentern_core::LayoutInfo> {
        let all = self.layouts_in_reach();
        let by = |f: &dyn Fn(&str) -> bool| all.iter().filter(|l| f(&l.name)).cloned().collect::<Vec<_>>();
        match by(&|n| n == name) {
            same if !same.is_empty() => same,
            _ => by(&|n| norm(n) == norm(name)),
        }
    }

    /// The one layout a call names.
    fn layout_named(&self, name: &str) -> Result<(i64, String), String> {
        if name.is_empty() {
            return Err("Say which layout: name (see list).".into());
        }
        let found = self.layouts_called(name);
        match &found[..] {
            [l] => Ok((l.id, l.name.clone())),
            [] => {
                let away = self.store.layouts().iter().find(|l| norm(&l.name) == norm(name));
                Err(match away.map(|l| self.desk_of_layout(l.id)) {
                    Some(desk) => format!(
                        "{name} is saved on the desk \"{desk}\": layouts work on the desk the user is on (desk switch goes there)."
                    ),
                    None => format!("No saved layout called \"{name}\" (see list)."),
                })
            }
            _ => Err(format!(
                "{} layouts here are called {name}, so it isn't clear which one is meant. The user can rename one in the layout menu.",
                found.len()
            )),
        }
    }

    pub(crate) fn tool_layouts(&mut self, a: &Value) -> Value {
        let name = st(a, "name");
        let action = st(a, "action");
        // Opening another one with unsaved changes (Autosave off) asks the
        // user, as the menu does.
        let asks = |app: &App| matches!(app.modal, Some(Modal::SaveChanges(_)));
        const ASKING: &str = "The open layout has unsaved changes: Opentern is asking the user whether to save them.";
        match action {
            "list" | "" => {
                let mine = self.layouts_in_reach();
                let others: Vec<Value> = (self.store.layouts().iter())
                    .filter(|l| mine.iter().all(|m| m.id != l.id))
                    .map(|l| json!({"name": l.name, "desk": self.desk_of_layout(l.id)}))
                    .collect();
                let list: Vec<Value> = mine
                    .iter()
                    .map(|l| {
                        json!({
                            "name": l.name,
                            "saved": iso(l.updated),
                            "open_here": l.id == self.layout_id,
                            "open_in_workspaces": self.workspaces_with(l.id),
                        })
                    })
                    .collect();
                let mut o = json!({
                    "open": if self.untitled() { json!("Untitled (not saved yet)") } else { json!(self.layout_name) },
                    "autosave": self.layout_autosave,
                    "unsaved_changes": self.untitled() || self.layout_unsaved(),
                    "layouts": list,
                });
                if !others.is_empty() {
                    o["on_other_desks"] = json!(others);
                }
                pretty(&o)
            }
            "save" if !self.untitled() && (name.is_empty() || name == self.layout_name) => {
                if self.save_layout_now() {
                    text(format!("Saved {}.", self.layout_name))
                } else {
                    error("The layout couldn't be saved.")
                }
            }
            "save" | "save_as" => {
                if name.is_empty() {
                    return error("This layout has no name yet: save needs \"name\".");
                }
                if let Some(n) = self.layouts_called(name).first().map(|l| &l.name) {
                    return error(format!(
                        "There's already a layout called {n}. Pick another name, or open it and save."
                    ));
                }
                if !self.save_if_auto() {
                    return error("The open layout couldn't be saved.");
                }
                let was = self.layout_id;
                self.save_as_layout(Some(name));
                if self.layout_id == was {
                    return error("The layout couldn't be saved.");
                }
                text(format!(
                    "Saved this workspace as the layout {name}; it's the one open now."
                ))
            }
            "open" => {
                let (id, n) = match self.layout_named(name) {
                    Ok(l) => l,
                    Err(e) => return error(e),
                };
                self.load_layout(id);
                if asks(self) {
                    text(ASKING)
                } else if self.layout_id == id {
                    text(format!(
                        "{n} is open here, in workspace {}; the tools act on its charts.",
                        self.ws.current + 1
                    ))
                } else {
                    error(format!("{n} couldn't be opened."))
                }
            }
            "new" => {
                self.new_layout();
                if asks(self) {
                    return text(ASKING);
                }
                // The agent picks the symbol itself (open_symbol).
                self.modal = None;
                text("A new, untitled layout is open with a blank chart: use open_symbol, then save it with a name.")
            }
            "copy" => {
                let was = self.layout_id;
                self.copy_layout();
                if self.layout_id == was {
                    return error("The layout couldn't be copied.");
                }
                text(format!("{} is open; the one it's a copy of stays.", self.layout_name))
            }
            "rename" => {
                let new = st(a, "new_name");
                if new.is_empty() {
                    return error("rename needs \"new_name\".");
                }
                let (id, n) = match self.layout_named(name) {
                    _ if name.is_empty() => (self.layout_id, self.layout_name.clone()),
                    Ok(l) => l,
                    Err(e) => return error(e),
                };
                if self.layouts_called(new).iter().any(|l| l.id != id) {
                    return error(format!("There's already a layout called {new}."));
                }
                if id == self.layout_id {
                    self.rename_layout(new);
                    if self.layout_name != new {
                        return error("The layout couldn't be renamed.");
                    }
                    self.ws.changed += 1;
                } else {
                    // Unread, it would be saved empty: its charts gone.
                    let json = match self.store.layout_json(id) {
                        Ok(Some(j)) => j,
                        Ok(None) => return error(format!("No saved layout called \"{name}\" (see list).")),
                        Err(e) => {
                            self.couldnt_save(e);
                            return error("The layout couldn't be renamed.");
                        }
                    };
                    if let Err(e) = self.store.save_layout(id, new, &json) {
                        self.couldnt_save(e);
                        return error("The layout couldn't be renamed.");
                    }
                    self.layout_renamed(id, new);
                }
                text(format!("{n} is called {new} now."))
            }
            "delete" => {
                let (id, n) = match self.layout_named(name) {
                    Ok(l) => l,
                    Err(e) => return error(e),
                };
                if let Some(k) = self.workspaces_with(id).first() {
                    return error(format!("{n} is open in workspace {k}, so it can't be deleted."));
                }
                if flag(a, "confirm") != Some(true) {
                    return error(format!(
                        "This deletes {n} with its charts and drawings, and can't be undone. Ask the user first, then call again with \"confirm\": true."
                    ));
                }
                match self.delete_layout(id) {
                    Ok(()) => text(format!("Deleted the layout {n}.")),
                    Err(NotDeleted::OpenOn(desk)) => {
                        error(format!("{n} is open on the desk \"{desk}\", so it can't be deleted."))
                    }
                    Err(NotDeleted::Failed) => error("The layout couldn't be deleted."),
                }
            }
            "autosave" => {
                if let Some(on) = flag(a, "on") {
                    self.set_layout_autosave(on);
                }
                text(if self.layout_autosave {
                    "Layouts save by themselves."
                } else {
                    "Layouts are saved only when the user saves them."
                })
            }
            o => error(format!(
                "layouts has no action \"{o}\". Use list, save, save_as, open, new, copy, rename, delete or autosave."
            )),
        }
    }

    /// The screener's matches as a watchlist (`screener` action
    /// `to_watchlist`).
    pub(super) fn tool_screen_list(&mut self, chat: u64, a: &Value) -> Value {
        use super::cursor::{Spot, Step};
        use crate::watchlists::{Item, Watchlist};
        let name = st(a, "name");
        if name.is_empty() {
            return error("to_watchlist needs the list's \"name\".");
        }
        if self.screener.busy() {
            return error("The screener is still loading. Try again when its results are in.");
        }
        let mut found = self.screener.matches();
        if let Some(n) = num(a, "top") {
            found.truncate(n.max(1.0) as usize);
        }
        if found.is_empty() {
            return error("Nothing matches right now (or the screener hasn't run): there's nothing to put in a list.");
        }
        let at = self.watchlists.iter().position(|w| norm(&w.name) == norm(name));
        let n = found.len();
        let ids: Vec<String> = found.iter().map(|s| s.id.clone()).collect();
        let items = found.into_iter().map(Item::Symbol).collect();
        let k = match at {
            Some(k) if flag(a, "replace") == Some(true) => {
                // An import still coming into it ends there.
                let id = self.watchlists[k].id;
                self.list_import.take_if(|i| i.list() == id);
                self.watchlists[k].items = items;
                k
            }
            Some(k) => {
                return error(format!(
                    "There's already a watchlist called {}. Pick another name, or pass \"replace\": true to put these in it instead of what it has.",
                    self.watchlists[k].name
                ));
            }
            None => {
                let id = self.watchlists.iter().map(|w| w.id).max().unwrap_or(0) + 1;
                self.watchlists.push(Watchlist {
                    id,
                    name: name.to_string(),
                    items,
                });
                self.watchlists.len() - 1
            }
        };
        self.show_flagged(None);
        self.active_list = k;
        self.save_watchlists();
        if self.agent_anim && self.agent_sees_list(k) {
            let rows = ids.iter().take(super::control::WATCH_SHOWN);
            let steps = rows.map(|id| Step::add(Spot::watch(id))).collect();
            self.agent_steps(chat, steps);
        }
        text(format!(
            "{} has {n} symbol{}, and is the open watchlist.",
            self.watchlists[k].name,
            if n == 1 { "" } else { "s" }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_by_name_or_number() {
        assert_eq!(parse_colour("#2962FF"), Some(Rgba::hex(0x2962FF)));
        assert_eq!(parse_colour("#2962FF80"), Some(Rgba(0x2962FF80)));
        assert_eq!(parse_colour("Light blue"), Some(Rgba::hex(0x5B9CF6)));
        assert_eq!(parse_colour("#29"), None);
        assert_eq!(parse_colour("sparkly"), None);
    }

    #[test]
    fn a_look_changes_only_what_it_says() {
        let was = ChartStyle::default();
        let mut s = was.clone();
        patch(&mut s, &json!({"up": "blue", "down_wick": "#000000", "grid": false})).unwrap();
        let blue = Rgba::hex(0x2962FF);
        assert_eq!((s.up_body, s.up_border, s.up_wick), (blue, blue, blue));
        assert_eq!((s.down_body, s.down_wick), (was.down_body, Rgba::hex(0)));
        assert!(!s.show_grid_vert && !s.show_grid_horz);

        patch(&mut s, &json!({"background": "#101010", "background_bottom": "navy"})).unwrap();
        assert!(s.gradient && s.background2.is_some());
        patch(&mut s, &json!({"background": "theme", "grid": "gray"})).unwrap();
        assert!(!s.gradient && s.background.is_none());
        assert!(s.show_grid_vert && s.grid_horz.is_some());

        assert!(patch(&mut s, &json!({"upp": "blue"})).unwrap_err().contains("up_body"));
        assert!(patch(&mut s, &json!({"up": "sparkly"})).is_err());
        assert!(patch(&mut s, &json!({"wicks": "red"})).is_err());
    }
}
