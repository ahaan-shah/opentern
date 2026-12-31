//! The `indicator` tool: everything in an indicator's settings dialog
//! (inputs, style, visibility, the Defaults menu) for one indicator or
//! script on the active chart. Every change is covered by `undo`.

use super::control::{norm, st};
use super::more::hex;
use super::tools::{error, pretty, text};
use crate::app::App;
use crate::chart::style::{PlotLook, StudyLook, UNIT_NAMES};
use crate::presets::Preset;
use opentern_series::color::Rgba;
use opentern_series::study::{Display, InputKind, LineStyle, PlotStyle, Value as In, within};
use serde_json::{Map, Value, json};

/// The interval kinds of the Visibility tab, as the agent names them.
const UNITS: [&str; 6] = ["seconds", "minutes", "hours", "days", "weeks", "months"];
const _: () = assert!(UNITS.len() == UNIT_NAMES.len());

/// A colour the agent gave: #RRGGBB, #RRGGBBAA or a few names. Unlike the
/// scripts' parser, anything else is refused, not turned blue.
pub(super) fn strict_colour(v: &Value) -> Option<Rgba> {
    let s = v.as_str()?.trim();
    let h = s.strip_prefix('#').unwrap_or(s);
    if h.chars().all(|c| c.is_ascii_hexdigit()) {
        return match h.len() {
            6 => u32::from_str_radix(h, 16).ok().map(Rgba::hex),
            8 => u32::from_str_radix(h, 16).ok().map(Rgba),
            _ => None,
        };
    }
    let rgb = match s.to_ascii_lowercase().as_str() {
        "red" => 0xF23645,
        "green" => 0x089981,
        "blue" => 0x2962FF,
        "orange" => 0xFF9800,
        "purple" => 0x9C27B0,
        "yellow" => 0xFFEB3B,
        "teal" => 0x00BCD4,
        "gray" | "grey" => 0x787B86,
        "white" => 0xFFFFFF,
        "black" => 0x000000,
        _ => return None,
    };
    Some(Rgba::hex(rgb))
}

/// #RRGGBB, or #RRGGBBAA when it's see-through.
fn colour_text(c: Rgba) -> String {
    if c.a() == 0xFF { hex(c) } else { format!("#{:08X}", c.0) }
}

fn line_style_text(s: LineStyle) -> &'static str {
    match s {
        LineStyle::Solid => "solid",
        LineStyle::Dashed => "dashed",
        LineStyle::Dotted => "dotted",
    }
}

fn line_style_of(s: &str) -> Option<LineStyle> {
    match s.trim().to_ascii_lowercase().as_str() {
        "solid" => Some(LineStyle::Solid),
        "dashed" => Some(LineStyle::Dashed),
        "dotted" => Some(LineStyle::Dotted),
        _ => None,
    }
}

/// A plot style by its name in the Style tab ("Line with breaks") or a
/// short form ("line_with_breaks", "histogram").
fn plot_style_of(s: &str) -> Option<PlotStyle> {
    let want = norm(s);
    PlotStyle::ALL.into_iter().find(|p| norm(p.name()) == want)
}

fn plot_style_text(p: PlotStyle) -> String {
    p.name().to_ascii_lowercase().replace(' ', "_")
}

/// Finds item `key` (a number, its index, or its title) among `titles`.
fn pick(key: &Value, titles: &[&str]) -> Option<usize> {
    if let Some(i) = key.as_u64() {
        return (i < titles.len() as u64).then_some(i as usize);
    }
    let k = key.as_str()?.trim();
    if let Ok(i) = k.parse::<usize>() {
        return (i < titles.len()).then_some(i);
    }
    titles
        .iter()
        .position(|t| t.eq_ignore_ascii_case(k))
        .or_else(|| titles.iter().position(|t| norm(t) == norm(k)))
}

/// One input's value from the agent, checked against its kind.
fn input_value(kind: &InputKind, v: &Value) -> Option<In> {
    let as_text = v
        .as_str()
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| v.to_string());
    let number = || {
        v.as_f64()
            .or_else(|| as_text.parse().ok())
            .filter(|x: &f64| x.is_finite())
    };
    let one_of = |opts: &[&str]| {
        opts.iter()
            .find(|o| o.eq_ignore_ascii_case(&as_text))
            .map(|o| In::Text(o.to_string()))
    };
    match kind {
        InputKind::Int { min, max, .. } => number().map(|x| In::Int(within(x.round() as i64, *min, *max))),
        InputKind::Float { min, max, .. } | InputKind::Price { min, max, .. } => {
            number().map(|x| In::Float(within(x, *min, *max)))
        }
        InputKind::Bool => v.as_bool().or_else(|| as_text.parse().ok()).map(In::Bool),
        // Another indicator's plot is matched by the caller.
        InputKind::Source => opentern_series::study::Source::ALL
            .iter()
            .find(|s| s.name().eq_ignore_ascii_case(&as_text))
            .map(|s| In::Text(s.name().to_string())),
        InputKind::Choice(o) | InputKind::NumericChoice { options: o, .. } => one_of(o),
        InputKind::Session { options: Some(o) } | InputKind::Timeframe { options: Some(o), .. } => one_of(o),
        InputKind::Color => strict_colour(v).map(|c| In::Text(format!("#{:08X}", c.0))),
        InputKind::Time => {
            // Milliseconds, or a date and time in UTC.
            let ms = v.as_i64().or_else(|| as_text.parse().ok()).or_else(|| {
                as_text
                    .parse::<jiff::Timestamp>()
                    .ok()
                    .or_else(|| {
                        as_text
                            .parse::<jiff::civil::DateTime>()
                            .ok()
                            .and_then(|d| d.to_zoned(jiff::tz::TimeZone::UTC).ok())
                            .map(|z| z.timestamp())
                    })
                    .or_else(|| {
                        as_text
                            .parse::<jiff::civil::Date>()
                            .ok()
                            .and_then(|d| d.to_zoned(jiff::tz::TimeZone::UTC).ok())
                            .map(|z| z.timestamp())
                    })
                    .map(|t| t.as_millisecond())
            })?;
            Some(In::Text(ms.to_string()))
        }
        _ => Some(In::Text(as_text)),
    }
}

fn input_kind_text(kind: &InputKind) -> Value {
    match kind {
        InputKind::Int { min, max, .. } => json!({"int": [min, max]}),
        InputKind::Float { .. } => json!("float"),
        InputKind::Price { .. } => json!("price"),
        InputKind::Bool => json!("bool"),
        InputKind::Source => json!("source: open, high, low, close, hl2, hlc3, ohlc4, hlcc4, or one of other_plots"),
        InputKind::Choice(o)
        | InputKind::NumericChoice { options: o, .. }
        | InputKind::Session { options: Some(o) }
        | InputKind::Timeframe { options: Some(o), .. } => json!({ "one_of": o }),
        InputKind::Color => json!("colour"),
        InputKind::Symbol => json!("symbol, e.g. NASDAQ:AAPL or BINANCE:BTCUSDT"),
        InputKind::Time => json!("time: UTC date/time or ms"),
        InputKind::Timeframe { .. } => json!("interval, e.g. 60 or 1D"),
        InputKind::Session { .. } => json!("session, e.g. 0930-1600"),
        _ => json!("text"),
    }
}

impl App {
    pub(crate) fn tool_indicator(&mut self, a: &Value) -> Value {
        // Named as add names it (`id`), or by its title.
        let name = ["name", "title", "study", "id", "file"]
            .iter()
            .map(|k| st(a, k))
            .find(|v| !v.is_empty())
            .unwrap_or("");
        if name.is_empty() {
            return error("Which indicator? Give \"name\": its title as get_chart lists it, e.g. \"EMA 50\".");
        }
        let Some(uid) = self.find_study(name) else {
            return error(format!(
                "Nothing called \"{name}\" is on the chart. get_chart lists what is."
            ));
        };
        let Some(sv) = self.chart.studies.iter().find(|s| s.uid == uid) else {
            return error("That study just went away.");
        };
        let meta = sv.meta();
        match st(a, "action") {
            "show" | "hide" => {
                let on = st(a, "action") == "show";
                if let Some(s) = self.chart.study_mut(uid) {
                    s.visible = on;
                }
                self.chart.touch();
                text(format!("{} {}.", meta.short, if on { "shown" } else { "hidden" }))
            }
            "set" => self.indicator_inputs(uid, a),
            "style" => self.indicator_style(uid, a),
            "visibility" => self.indicator_visibility(uid, a),
            "defaults" => self.indicator_defaults(uid, a),
            "get" | "" => self.indicator_get(uid),
            // Its values on the chart's bars.
            "values" => match self.indicator_csv(uid, a, 1000) {
                Ok((csv, _)) => text(csv),
                Err(e) => error(e),
            },
            other => error(format!(
                "No action \"{other}\": get, values, set, style, visibility, defaults, show or hide."
            )),
        }
    }

    fn indicator_title(&self, uid: u64) -> String {
        self.chart
            .studies
            .iter()
            .find(|s| s.uid == uid)
            .map(|s| s.title(true))
            .unwrap_or_default()
    }

    /// What an `add` call wants of the study it just put on the chart: its
    /// inputs and style in the same call. `said`: how the adding went.
    pub(super) fn dress_added(&mut self, uid: Option<u64>, said: String, a: &Value) -> Value {
        let wants = |k: &str| a.get(k).is_some_and(|v| v.as_object().is_some_and(|o| !o.is_empty()));
        let mut said = vec![said];
        for (k, set) in [
            ("inputs", Self::indicator_inputs as fn(&mut Self, u64, &Value) -> Value),
            ("style", Self::indicator_style),
        ] {
            if !wants(k) {
                continue;
            }
            let Some(uid) = uid else {
                said.push(format!(
                    "Its {k} aren't set yet: once get_chart shows it, use indicator {}.",
                    if k == "inputs" { "set" } else { "style" }
                ));
                continue;
            };
            let r = set(self, uid, a);
            let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
            if r["isError"].as_bool().unwrap_or(false) {
                return error(format!("{} But: {t}", said.join(" ")));
            }
            said.push(t);
        }
        text(said.join(" "))
    }

    pub(super) fn indicator_inputs(&mut self, uid: u64, a: &Value) -> Value {
        let Some(vals) = a.get("inputs").and_then(Value::as_object) else {
            return error("set needs \"inputs\": an object of input id or title → value.");
        };
        let Some(sv) = self.chart.studies.iter().find(|s| s.uid == uid) else {
            return error("That study just went away.");
        };
        let meta = sv.meta();
        let links = crate::dialogs::study::link_choices(&self.chart, uid);
        let mut ins = sv.inst.inputs.clone();
        let mut bad = Vec::new();
        for (k, v) in vals {
            let Some(spec) = meta
                .inputs
                .iter()
                .find(|s| s.id == k || s.title.eq_ignore_ascii_case(k) || norm(s.title) == norm(k))
            else {
                bad.push(format!("no input \"{k}\""));
                continue;
            };
            // A source may be another indicator's plot, by its name in the
            // dialog's list ("RSI 14 close: RSI") or its key.
            let linked = matches!(spec.kind, InputKind::Source)
                .then(|| {
                    let want = v.as_str().unwrap_or("").trim();
                    links
                        .iter()
                        .find(|(key, name)| key == want || name.eq_ignore_ascii_case(want) || norm(name) == norm(want))
                        .map(|(key, _)| In::Text(key.clone()))
                })
                .flatten();
            match linked.or_else(|| input_value(&spec.kind, v)) {
                Some(x) => ins.set(spec.id, x),
                None => bad.push(format!(
                    "{}: can't use {v} ({})",
                    spec.title,
                    input_kind_text(&spec.kind)
                )),
            }
        }
        self.chart.set_inputs(uid, &ins);
        let title = self.indicator_title(uid);
        if bad.is_empty() {
            text(format!("Now {title}."))
        } else {
            error(format!("Now {title}. Skipped: {}.", bad.join("; ")))
        }
    }

    fn indicator_get(&self, uid: u64) -> Value {
        let Some(sv) = self.chart.studies.iter().find(|s| s.uid == uid) else {
            return error("That study just went away.");
        };
        let meta = sv.meta();
        let links = crate::dialogs::study::link_choices(&self.chart, uid);
        let inputs: Vec<Value> = meta
            .inputs
            .iter()
            .map(|s| {
                let cur = match sv.inst.inputs.values.get(s.id).unwrap_or(&s.default) {
                    In::Int(v) => json!(v),
                    In::Float(v) => json!(v),
                    In::Bool(v) => json!(v),
                    In::Text(v) => json!(v),
                };
                let mut o = json!({"id": s.id, "title": s.title, "value": cur, "kind": input_kind_text(&s.kind)});
                if matches!(s.kind, InputKind::Source) {
                    if let Some((_, name)) = links.iter().find(|(k, _)| Some(k.as_str()) == o["value"].as_str()) {
                        o["value"] = json!(name);
                    }
                    if !links.is_empty() {
                        o["other_plots"] = json!(links.iter().map(|(_, n)| n).collect::<Vec<_>>());
                    }
                }
                o
            })
            .collect();
        let look = &sv.look;
        let plots: Vec<Value> = meta
            .plots
            .iter()
            .enumerate()
            .filter_map(|(i, _)| {
                let spec = sv.inst.plot_spec(i);
                if spec.style == PlotStyle::Hidden {
                    return None;
                }
                let l = look.plots.get(i)?;
                let mut o = json!({
                    "plot": i,
                    "title": spec.title,
                    "visible": l.display(spec) != Display::NONE,
                    "colors": l.colors.iter().map(|c| colour_text(*c)).collect::<Vec<_>>(),
                });
                if !spec.editable() {
                    o["fixed"] = json!(true);
                } else if !(matches!(spec.style, PlotStyle::Shape | PlotStyle::Candle | PlotStyle::OhlcBar)
                    || spec.style.colors_only())
                {
                    o["style"] = json!(plot_style_text(l.style(spec)));
                    o["width"] = json!(l.width(spec));
                    if l.draws_line(spec) {
                        o["line_style"] = json!(line_style_text(l.line_style(spec)));
                    }
                }
                Some(o)
            })
            .collect();
        let levels: Vec<Value> = meta
            .hlines
            .iter()
            .zip(&look.hlines)
            .enumerate()
            .filter(|(_, (spec, _))| spec.editable)
            .map(|(i, (spec, h))| {
                json!({"level": i, "title": spec.title, "visible": h.visible, "value": h.value,
                    "color": colour_text(h.color), "line_style": line_style_text(h.style), "width": h.width})
            })
            .collect();
        let fills: Vec<Value> = meta
            .fills
            .iter()
            .zip(&look.fills)
            .enumerate()
            .filter(|(_, (spec, _))| spec.editable)
            .map(|(i, (spec, f))| {
                let mut o =
                    json!({"fill": i, "title": spec.title, "visible": f.visible(spec.visible_with(&sv.inst.inputs))});
                if spec.gradient.is_none() {
                    o["colors"] = json!(f.colors.iter().map(|c| colour_text(*c)).collect::<Vec<_>>());
                }
                o
            })
            .collect();
        let intervals: Map<String, Value> = UNITS
            .iter()
            .zip(look.intervals)
            .map(|(u, on)| (u.to_string(), json!(on)))
            .collect();
        pretty(&json!({
            "title": sv.title(true),
            "visible": sv.visible,
            "inputs": inputs,
            "style": {
                "plots": plots,
                "levels": levels,
                "fills": fills,
                "labels_on_scale": look.labels_on_scale,
                "precision": look.precision.map_or(json!("default"), |p| json!(p)),
            },
            "intervals": intervals,
            "saved_default": self.store.indicator_default(meta.id).is_some(),
        }))
    }

    pub(super) fn indicator_style(&mut self, uid: u64, a: &Value) -> Value {
        // In `add`, and as `get` shows it, it's an object of its own.
        let a = a.get("style").filter(|s| s.is_object()).unwrap_or(a);
        let Some(sv) = self.chart.studies.iter().find(|s| s.uid == uid) else {
            return error("That study just went away.");
        };
        let meta = sv.meta();
        let specs: Vec<_> = (0..meta.plots.len()).map(|i| sv.inst.plot_spec(i).clone()).collect();
        let mut look: StudyLook = sv.look.clone();
        let mut bad: Vec<String> = Vec::new();
        let mut did = 0;

        let plot_titles: Vec<&str> = specs
            .iter()
            .map(|s| if s.style == PlotStyle::Hidden { "" } else { s.title })
            .collect();
        for p in a.get("plots").and_then(Value::as_array).into_iter().flatten() {
            let key = p.get("plot").or_else(|| p.get("title")).unwrap_or(&Value::Null);
            let Some(i) = pick(key, &plot_titles).filter(|&i| specs[i].style != PlotStyle::Hidden) else {
                bad.push(format!("no plot {key}"));
                continue;
            };
            let spec = &specs[i];
            if !spec.editable() {
                bad.push(format!("{}: the script fixes its look", spec.title));
                continue;
            }
            let fixed_style = matches!(spec.style, PlotStyle::Shape | PlotStyle::Candle | PlotStyle::OhlcBar)
                || spec.style.colors_only();
            let l: &mut PlotLook = &mut look.plots[i];
            if let Some(v) = p.get("visible").and_then(Value::as_bool) {
                l.visible = Some(v);
                did += 1;
                // A candle's high, low and close parts follow it.
                if matches!(spec.style, PlotStyle::Candle | PlotStyle::OhlcBar) {
                    for child in look.plots.iter_mut().skip(i + 1).take(3) {
                        child.visible = Some(v);
                    }
                }
            }
            let l: &mut PlotLook = &mut look.plots[i];
            let colours: Vec<&Value> = match (p.get("colors"), p.get("color")) {
                (Some(Value::Array(c)), _) => c.iter().collect(),
                (_, Some(c)) => vec![c],
                _ => Vec::new(),
            };
            for (k, c) in colours.into_iter().enumerate() {
                match (strict_colour(c), l.colors.get_mut(k)) {
                    (Some(c), Some(slot)) => {
                        *slot = c;
                        did += 1;
                    }
                    (None, _) => bad.push(format!(
                        "{}: colour {c} isn't #RRGGBB, #RRGGBBAA or a colour name",
                        spec.title
                    )),
                    (_, None) => bad.push(format!("{}: has {} colour(s)", spec.title, l.colors.len())),
                }
            }
            if let Some(w) = p.get("width") {
                match w.as_u64().filter(|w| (1..=4).contains(w)) {
                    Some(w) if !fixed_style => {
                        l.width = Some(w as u8);
                        did += 1;
                    }
                    Some(_) => bad.push(format!("{}: its width is fixed", spec.title)),
                    None => bad.push(format!("{}: width is 1 to 4", spec.title)),
                }
            }
            if let Some(s) = p.get("style").and_then(Value::as_str) {
                match plot_style_of(s) {
                    Some(ps) if !fixed_style => {
                        l.style = Some(ps);
                        did += 1;
                    }
                    Some(_) => bad.push(format!("{}: its style is fixed", spec.title)),
                    None => bad.push(format!(
                        "{}: no style \"{s}\" (one of {})",
                        spec.title,
                        PlotStyle::ALL.map(plot_style_text).join(", ")
                    )),
                }
            }
            if let Some(s) = p.get("line_style") {
                match s.as_str().and_then(line_style_of) {
                    Some(ls) if !fixed_style && l.draws_line(spec) => {
                        l.line_style = Some(ls);
                        did += 1;
                    }
                    Some(_) => bad.push(format!("{}: its style draws no line", spec.title)),
                    None => bad.push(format!("{}: line_style is solid, dashed or dotted", spec.title)),
                }
            }
        }

        let level_titles: Vec<&str> = meta
            .hlines
            .iter()
            .map(|h| if h.editable { h.title } else { "" })
            .collect();
        for p in a.get("levels").and_then(Value::as_array).into_iter().flatten() {
            let key = p.get("level").or_else(|| p.get("title")).unwrap_or(&Value::Null);
            let Some(i) = pick(key, &level_titles).filter(|&i| meta.hlines[i].editable) else {
                bad.push(format!("no level {key}"));
                continue;
            };
            let h = &mut look.hlines[i];
            if let Some(v) = p.get("visible").and_then(Value::as_bool) {
                h.visible = v;
                did += 1;
            }
            if let Some(v) = p.get("value") {
                match v.as_f64().filter(|x| x.is_finite()) {
                    Some(x) => {
                        h.value = x;
                        did += 1;
                    }
                    None => bad.push(format!("{}: value must be a number", meta.hlines[i].title)),
                }
            }
            if let Some(c) = p.get("color") {
                match strict_colour(c) {
                    Some(c) => {
                        h.color = c;
                        did += 1;
                    }
                    None => bad.push(format!("{}: colour {c} isn't usable", meta.hlines[i].title)),
                }
            }
            if let Some(s) = p.get("line_style") {
                match s.as_str().and_then(line_style_of) {
                    Some(s) => {
                        h.style = s;
                        did += 1;
                    }
                    None => bad.push(format!(
                        "{}: line_style is solid, dashed or dotted",
                        meta.hlines[i].title
                    )),
                }
            }
            if let Some(w) = p.get("width") {
                match w.as_u64().filter(|w| (1..=4).contains(w)) {
                    Some(w) => {
                        h.width = w as u8;
                        did += 1;
                    }
                    None => bad.push(format!("{}: width is 1 to 4", meta.hlines[i].title)),
                }
            }
        }

        let fill_titles: Vec<&str> = meta
            .fills
            .iter()
            .map(|f| if f.editable { f.title } else { "" })
            .collect();
        for p in a.get("fills").and_then(Value::as_array).into_iter().flatten() {
            let key = p.get("fill").or_else(|| p.get("title")).unwrap_or(&Value::Null);
            let Some(i) = pick(key, &fill_titles).filter(|&i| meta.fills[i].editable) else {
                bad.push(format!("no fill {key}"));
                continue;
            };
            let spec = &meta.fills[i];
            let f = &mut look.fills[i];
            if let Some(v) = p.get("visible").and_then(Value::as_bool) {
                f.visible = Some(v);
                did += 1;
            }
            let colours: Vec<&Value> = match (p.get("colors"), p.get("color")) {
                (Some(Value::Array(c)), _) => c.iter().collect(),
                (_, Some(c)) => vec![c],
                _ => Vec::new(),
            };
            if !colours.is_empty() && spec.gradient.is_some() {
                bad.push(format!("{}: a gradient's colours come from the script", spec.title));
                continue;
            }
            for (k, c) in colours.into_iter().enumerate() {
                match (strict_colour(c), f.colors.get_mut(k)) {
                    (Some(c), Some(slot)) => {
                        *slot = c;
                        did += 1;
                    }
                    (None, _) => bad.push(format!("{}: colour {c} isn't usable", spec.title)),
                    (_, None) => bad.push(format!("{}: has {} colour(s)", spec.title, f.colors.len())),
                }
            }
        }

        if let Some(v) = a.get("labels_on_scale") {
            match v.as_bool() {
                Some(b) => {
                    look.labels_on_scale = b;
                    did += 1;
                }
                None => bad.push("labels_on_scale is true or false".into()),
            }
        }
        if let Some(v) = a.get("precision") {
            match v {
                Value::Null => {
                    look.precision = None;
                    did += 1;
                }
                Value::String(s) if s.eq_ignore_ascii_case("default") => {
                    look.precision = None;
                    did += 1;
                }
                _ => match v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())) {
                    Some(p) if p <= 8 => {
                        look.precision = Some(p as u8);
                        did += 1;
                    }
                    _ => bad.push("precision is \"default\" or 0 to 8".into()),
                },
            }
        }
        if did == 0 && bad.is_empty() {
            return error(
                "style needs plots [{plot, visible?, color?|colors?, width?, style?, line_style?}], levels [{level, visible?, value?, color?, line_style?, width?}], fills [{fill, visible?, color?|colors?}], labels_on_scale or precision.",
            );
        }
        if did > 0
            && let Some(s) = self.chart.study_mut(uid)
        {
            s.look = look;
            self.chart.touch();
        }
        let title = self.indicator_title(uid);
        if bad.is_empty() {
            text(format!("Restyled {title}."))
        } else if did > 0 {
            error(format!("Restyled {title}, but skipped: {}.", bad.join("; ")))
        } else {
            error(format!("Nothing changed: {}.", bad.join("; ")))
        }
    }

    fn indicator_visibility(&mut self, uid: u64, a: &Value) -> Value {
        let Some(sv) = self.chart.studies.iter().find(|s| s.uid == uid) else {
            return error("That study just went away.");
        };
        let mut intervals = sv.look.intervals;
        let src = a.get("intervals").unwrap_or(a);
        let mut did = false;
        let mut bad = Vec::new();
        for (i, u) in UNITS.iter().enumerate() {
            if let Some(v) = src.get(*u) {
                match v.as_bool() {
                    Some(b) => {
                        intervals[i] = b;
                        did = true;
                    }
                    None => bad.push(format!("{u} is true or false")),
                }
            }
        }
        if !did {
            return error(format!(
                "visibility needs intervals {{{}}}: true to show on that kind of interval.",
                UNITS.map(|u| format!("{u}?")).join(", ")
            ));
        }
        if let Some(s) = self.chart.study_mut(uid) {
            s.look.intervals = intervals;
        }
        self.chart.touch();
        let on: Vec<&str> = UNITS
            .iter()
            .zip(intervals)
            .filter(|(_, on)| *on)
            .map(|(u, _)| *u)
            .collect();
        let title = self.indicator_title(uid);
        let shown = if on.is_empty() {
            "no intervals".to_string()
        } else {
            on.join(", ")
        };
        if bad.is_empty() {
            text(format!("{title} shows on {shown}."))
        } else {
            error(format!("{title} shows on {shown}. Skipped: {}.", bad.join("; ")))
        }
    }

    /// The Defaults menu: reset to the saved default (or factory), save the
    /// current settings as the default for new ones, or restore factory.
    fn indicator_defaults(&mut self, uid: u64, a: &Value) -> Value {
        let Some(sv) = self.chart.studies.iter().find(|s| s.uid == uid) else {
            return error("That study just went away.");
        };
        let meta = sv.meta();
        let (inputs, look) = (sv.inst.inputs.clone(), sv.look.clone());
        let what = st(a, "do");
        if what == "presets" || what.ends_with("_preset") {
            return self.indicator_presets(uid, meta, what, st(a, "preset"));
        }
        let (new_inputs, new_look) = match what {
            "reset" => self.study_defaults(meta),
            "save" => {
                self.save_study_default(meta, &inputs, &look);
                return text(format!("New {} will start with these settings.", meta.short));
            }
            "factory" => {
                self.clear_study_default(meta);
                (meta.default_inputs(), StudyLook::defaults(meta))
            }
            _ => {
                return error(
                    "defaults needs do: reset (to the saved default), save (these settings as the default), factory, presets, save_preset, apply_preset or delete_preset.",
                );
            }
        };
        self.chart.set_inputs(uid, &new_inputs);
        if let Some(s) = self.chart.study_mut(uid) {
            s.look = new_look;
        }
        self.chart.touch();
        let title = self.indicator_title(uid);
        match what {
            "factory" => text(format!(
                "{title} is back to factory settings; the saved default is gone."
            )),
            _ => text(format!("{title} is back to its default settings.")),
        }
    }

    /// The Defaults menu's presets: named inputs (and a strategy's
    /// properties), without the look.
    fn indicator_presets(&mut self, uid: u64, meta: &'static opentern_series::Meta, what: &str, name: &str) -> Value {
        let names = self.presets(meta);
        if what == "presets" {
            return pretty(&json!({"presets": names}));
        }
        let name = crate::presets::clean(name);
        if name.is_empty() {
            return error(format!("{what} needs \"preset\": its name."));
        }
        if what != "save_preset" && !names.contains(&name) {
            return error(format!(
                "{} has no preset \"{name}\". It has: {}.",
                meta.short,
                if names.is_empty() {
                    "none".into()
                } else {
                    names.join(", ")
                }
            ));
        }
        match what {
            "save_preset" => {
                let strategy = self.preset_strategy(uid);
                if !Preset::possible(meta, strategy.is_some()) {
                    return error(format!("{} has no inputs to save.", meta.short));
                }
                let Some(s) = self.chart.studies.iter().find(|s| s.uid == uid) else {
                    return error("That study just went away.");
                };
                let p = Preset::of(meta, &s.inst.inputs, strategy.as_ref(), &name);
                self.save_preset(meta, &p);
                text(format!("Saved these inputs as \"{name}\"."))
            }
            "apply_preset" => {
                let Some(p) = self.saved_preset(meta, &name) else {
                    return error("That preset can't be read.");
                };
                self.apply_preset(uid, &p);
                text(format!("Applied \"{name}\". Now {}.", self.indicator_title(uid)))
            }
            "delete_preset" => {
                self.delete_preset(meta, &name);
                text(format!("Deleted the preset \"{name}\"."))
            }
            _ => error("do is presets, save_preset, apply_preset or delete_preset."),
        }
    }
}
