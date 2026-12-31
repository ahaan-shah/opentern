//! The agent's tools for the newer parts of the app: workspaces, the
//! drawings' text placement, Fib levels and position sizing, editing a
//! drawing, the drawing defaults (Settings → Drawings) and templates, the
//! multi-chart's maximize and sizes, alert lines, and moving or clearing
//! alerts.

use super::control::{flag, norm, num, snake, st};
use super::tools::{error, json_text, pretty, text};
use crate::app::App;
use crate::chart::draw::{Along, DrawStyle, Drawing, FibLevel, Fork, Side, Sizing, TextAt, Tool};
use crate::chart::groups;
use crate::dialogs::TemplateKind;
use crate::i18n::trf;
use opentern_engine::alerts::{Alert, Condition, Dir, Freq, ListTarget, MAX_CONDITIONS, Op};
use opentern_series::Rgba;
use opentern_series::study::LineStyle;
use serde_json::{Value, json};

pub(super) fn hex(c: Rgba) -> String {
    format!("#{:06X}", c.0 >> 8)
}

fn colour(v: &Value) -> Option<Rgba> {
    v.as_str().map(crate::scripting::parse_color)
}

fn freq_named(s: &str) -> Option<Freq> {
    Freq::ALL.into_iter().find(|f| norm(f.key()) == norm(s))
}

/// Sets the parts of a drawing's look that `d` names (the same names `add`
/// takes). Colours: `color` is the line (a position's target, a volume
/// profile's up volume); `fill` the second colour (a box's fill, a
/// position's stop, a profile's down volume).
pub fn style_from(tool: Tool, d: &Value, style: &mut DrawStyle) -> Result<(), String> {
    if let Some(c) = d.get("color").and_then(colour) {
        style.color = c;
        // A box's fill follows its colour, see-through, unless one is given.
        if tool.two_colors()
            && !matches!(tool, Tool::LongPosition | Tool::ShortPosition)
            && !matches!(tool, Tool::FixedRangeVolumeProfile | Tool::AnchoredVolumeProfile)
        {
            style.fill = c.transp(80);
        }
    }
    for k in ["fill", "stop_color", "down_color"] {
        if let Some(c) = d.get(k).and_then(colour) {
            style.fill = c;
        }
    }
    for k in ["target_color", "up_color"] {
        if let Some(c) = d.get(k).and_then(colour) {
            style.color = c;
        }
    }
    if let Some(w) = num(d, "width") {
        style.width = w.clamp(1.0, 4.0) as u8;
    }
    if let Some(f) = num(d, "font_size") {
        style.font = f.clamp(8.0, 120.0) as u8;
    }
    match norm(st(d, "line_style")).as_str() {
        "dashed" => style.line = LineStyle::Dashed,
        "dotted" => style.line = LineStyle::Dotted,
        "solid" => style.line = LineStyle::Solid,
        "" => {}
        other => return Err(format!("line_style is solid, dashed or dotted, not \"{other}\".")),
    }
    if let Some(v) = flag(d, "extend_left") {
        style.extend_left = v;
    }
    if let Some(v) = flag(d, "extend_right") {
        style.extend_right = v;
    }
    if let Some(v) = flag(d, "bold") {
        style.bold = v;
    }
    if let Some(v) = flag(d, "price_labels").or_else(|| flag(d, "labels")) {
        style.labels = v;
    }
    if let Some(v) = flag(d, "stats") {
        if !tool.has_stats() && !matches!(tool, Tool::LongPosition | Tool::ShortPosition) {
            return Err("stats is for trend_line, ray, extended_line, arrow, long_position and short_position.".into());
        }
        style.stats = v;
    }
    if d.get("pitchfork_style").is_some() {
        if tool != Tool::Pitchfork {
            return Err("pitchfork_style is for pitchfork.".into());
        }
        style.fork = match norm(st(d, "pitchfork_style")).as_str() {
            "original" | "andrews" => Fork::Original,
            "schiff" => Fork::Schiff,
            "modifiedschiff" => Fork::ModifiedSchiff,
            o => {
                return Err(format!(
                    "pitchfork_style is original, schiff or modified_schiff, not \"{o}\"."
                ));
            }
        };
    }
    if let Some(v) = flag(d, "background") {
        if tool != Tool::Pitchfork {
            return Err("background is for pitchfork.".into());
        }
        style.background = v;
    }
    if let Some(v) = num(d, "deviation") {
        if tool != Tool::RegressionTrend {
            return Err("deviation is for regression_trend.".into());
        }
        let v = v.clamp(0.0, 10.0);
        style.deviation = (v != 2.0).then_some(v);
    }
    if let Some(a) = num(d, "angle") {
        if tool != Tool::Text {
            return Err("angle turns the text tool only (other tools' text follows their line).".into());
        }
        style.angle = a as f32;
    }
    if let Some(w) = num(d, "wrap") {
        if !matches!(tool, Tool::Text | Tool::Callout) {
            return Err("wrap is for text and callout.".into());
        }
        style.wrap = (w > 0.0).then(|| w as f32 / style.font.max(6) as f32);
    }
    // Where the text of a line or a box sits.
    if let Some(p) = d.get("text_position") {
        if !tool.carries_text() {
            return Err(format!("{} has no text position.", tool.name()));
        }
        let mut at = style.text_at(tool);
        let pick = |k: &str| p.get(k).and_then(Value::as_str).map(norm).unwrap_or_default();
        match pick("along").as_str() {
            "start" | "left" => at.along = Along::Start,
            "middle" | "center" | "centre" => at.along = Along::Middle,
            "end" | "right" => at.along = Along::End,
            "" => {}
            o => return Err(format!("text_position.along is start, middle or end, not \"{o}\".")),
        }
        match pick("side").as_str() {
            "above" | "top" => at.side = Side::Above,
            "on" | "inside" | "online" => at.side = Side::On,
            "below" | "bottom" => at.side = Side::Below,
            "" => {}
            o => {
                return Err(format!(
                    "text_position.side is above, on (inside for a rectangle) or below, not \"{o}\"."
                ));
            }
        }
        style.text_at = (at != TextAt::usual(tool)).then_some(at);
    }
    // Fib levels: numbers, or {value, color?, on?}; an empty list removes
    // them all; "standard" goes back to TradingView's.
    if let Some(l) = d.get("levels") {
        if !tool.has_levels() {
            return Err("levels are for fib_retracement, fib_extension, fib_time_zone and pitchfork.".into());
        }
        if l.as_str().is_some_and(|s| norm(s) == "standard") {
            style.levels = DrawStyle::keeps_levels(tool).then(|| style.standard_levels(tool));
        } else {
            let standard = style.standard_levels(tool);
            let items = l.as_array().ok_or("levels is a list (or \"standard\").")?;
            let mut out = Vec::new();
            for v in items {
                let value = v
                    .as_f64()
                    .or_else(|| v.get("value").and_then(Value::as_f64))
                    .ok_or("Each level is a number or {value, color?, on?}.")?;
                let color = v
                    .get("color")
                    .and_then(colour)
                    .or_else(|| {
                        standard
                            .iter()
                            .find(|s| (s.value - value).abs() < 1e-9)
                            .map(|s| s.color)
                    })
                    .unwrap_or(style.color);
                let on = v.get("on").and_then(Value::as_bool).unwrap_or(true);
                out.push(FibLevel { value, color, on });
            }
            out.sort_by(|a, b| a.value.total_cmp(&b.value));
            style.levels = Some(out);
        }
    }
    // A position's size: the account, the risk and the lot.
    if let Some(z) = d.get("sizing") {
        if !matches!(tool, Tool::LongPosition | Tool::ShortPosition) {
            return Err("sizing is for long_position and short_position.".into());
        }
        let mut s = style.sizing.unwrap_or_default();
        if let Some(v) = num(z, "account") {
            s.account = v.max(0.0);
        }
        if let Some(v) = num(z, "risk") {
            s.risk = v.max(0.0);
        }
        match norm(st(z, "risk_unit")).as_str() {
            "percent" | "pct" | "" => {
                if z.get("risk_unit").is_some() {
                    s.risk_pct = true;
                }
            }
            "amount" | "cash" | "currency" => s.risk_pct = false,
            o => return Err(format!("sizing.risk_unit is percent or amount, not \"{o}\".")),
        }
        if s.risk_pct {
            s.risk = s.risk.min(100.0);
        }
        if let Some(v) = num(z, "lot") {
            s.lot = v.max(0.0);
        }
        style.sizing = (s != Sizing::default()).then_some(s);
    }
    Ok(())
}

/// A drawing's look, as `add` and `edit` take it, plus a position's size.
pub fn style_json(d: &Drawing) -> Value {
    let s = &d.style;
    let mut out = json!({
        "color": hex(s.color),
        "width": s.width,
        "line_style": snake(&format!("{:?}", s.line)),
    });
    if d.tool.two_colors() {
        out["fill"] = json!(hex(s.fill));
    }
    if matches!(d.tool, Tool::Text) || !d.text.is_empty() {
        out["font_size"] = json!(s.font);
        out["bold"] = json!(s.bold);
    }
    if d.tool == Tool::Text && s.angle != 0.0 {
        out["angle"] = json!(s.angle);
    }
    if let Some(w) = s.wrap.filter(|_| matches!(d.tool, Tool::Text | Tool::Callout)) {
        out["wrap"] = json!((w * s.font.max(6) as f32).round());
    }
    if d.tool.carries_text() && !d.text.is_empty() {
        let at = s.text_at(d.tool);
        out["text_position"] = json!({
            "along": snake(&format!("{:?}", at.along)),
            "side": snake(&format!("{:?}", at.side)),
        });
    }
    if (d.tool.has_stats() || matches!(d.tool, Tool::LongPosition | Tool::ShortPosition)) && s.stats {
        out["stats"] = json!(true);
    }
    if d.tool == Tool::Pitchfork {
        out["pitchfork_style"] = json!(snake(&format!("{:?}", s.fork)));
        out["background"] = json!(s.background);
    }
    if d.tool == Tool::RegressionTrend {
        out["deviation"] = json!(s.deviation());
        out["labels"] = json!(s.labels);
    }
    if d.tool.has_levels() {
        let levels = s.fib_levels(d.tool);
        out["levels"] = json!(
            levels
                .iter()
                .map(|l| json!({"value": l.value, "color": hex(l.color), "on": l.on}))
                .collect::<Vec<_>>()
        );
    }
    if matches!(d.tool, Tool::LongPosition | Tool::ShortPosition) && d.pts.len() >= 3 {
        let z = s.sizing.unwrap_or_default();
        let (e, t, stop) = (d.pts[0].p, d.pts[1].p, d.pts[2].p);
        let mut size = json!({
            "account": z.account,
            "risk": z.risk,
            "risk_unit": if z.risk_pct { "percent" } else { "amount" },
            "lot": z.lot,
            "risk_reward": if (e - stop).abs() > 0.0 { ((t - e) / (e - stop)).abs() } else { 0.0 },
        });
        if let Some((q, risk)) = z.qty(e, stop) {
            size["qty"] = json!(q);
            size["risk_amount"] = json!(risk);
            size["reward_amount"] = json!(q * (t - e).abs());
        }
        out["sizing"] = size;
    }
    out
}

fn tool_named(name: &str) -> Result<Tool, String> {
    let want = norm(name);
    super::control::drawing_tools()
        .find(|t| norm(&format!("{t:?}")) == want)
        .ok_or_else(|| format!("No drawing tool \"{name}\"."))
}

impl App {
    /// `drawings` actions beyond add, list, remove and clear: edit,
    /// defaults, templates and template.
    /// The drawings a call means: `ids`, `id`, or all of a `group`.
    pub(super) fn drawing_ids(&self, a: &Value) -> Result<Vec<u64>, String> {
        let ids: Vec<u64> = match (a.get("ids").and_then(Value::as_array), num(a, "id")) {
            (Some(v), _) => v.iter().filter_map(Value::as_u64).collect(),
            (None, Some(id)) => vec![id as u64],
            _ if a.get("group").is_some_and(|g| !g.is_null()) => {
                groups::members(&self.chart.drawings, self.drawing_group(a)?.id)
            }
            _ => return Err(format!("{} needs \"ids\" or a \"group\", from list.", st(a, "action"))),
        };
        let here = |id: &u64| self.chart.drawings.iter().any(|d| d.id == *id);
        let ids: Vec<u64> = ids.into_iter().filter(here).collect();
        match ids.is_empty() {
            true => Err("No drawing with that id on this chart (see list).".into()),
            false => Ok(ids),
        }
    }

    /// The group a call names, by its id or its name.
    fn drawing_group(&self, a: &Value) -> Result<groups::Tag, String> {
        let want = &a["group"];
        let name = want.as_str().unwrap_or("").trim();
        let id = want.as_u64().or_else(|| name.parse().ok());
        let all = || self.chart.drawings.iter().filter_map(|d| d.group.as_ref());
        all()
            .find(|g| Some(g.id) == id)
            .or_else(|| all().find(|g| !name.is_empty() && g.name.eq_ignore_ascii_case(name)))
            .cloned()
            .ok_or_else(|| "No such group on this chart (see list: each drawing's group has an id and a name).".into())
    }

    pub(crate) fn tool_drawings_more(&mut self, a: &Value) -> Option<Value> {
        Some(match st(a, "action") {
            "edit" => {
                let ids = match self.drawing_ids(a) {
                    Ok(v) => v,
                    Err(e) => return Some(error(e)),
                };
                let points = match a.get("points").and_then(Value::as_array) {
                    Some(p) => match p.iter().map(|x| self.anchor_of(x)).collect::<Result<Vec<_>, _>>() {
                        Ok(v) => Some(v),
                        Err(e) => return Some(error(e)),
                    },
                    None => None,
                };
                let mut list = self.chart.drawings.clone();
                let mut done = 0;
                for d in list.iter_mut().filter(|d| ids.contains(&d.id)) {
                    if let Err(e) = style_from(d.tool, a, &mut d.style) {
                        return Some(error(e));
                    }
                    if let Some(t) = a.get("text").and_then(Value::as_str) {
                        d.text = t.to_string();
                    }
                    if let Some(v) = flag(a, "locked") {
                        d.locked = v;
                    }
                    if let Some(v) = flag(a, "hidden") {
                        d.hidden = v;
                    }
                    if let Some(p) = &points {
                        if p.len() != d.pts.len() {
                            return Some(error(format!(
                                "{} has {} points; give all of them.",
                                d.tool.name(),
                                d.pts.len()
                            )));
                        }
                        d.pts = p.clone();
                    }
                    done += 1;
                }
                if done == 0 {
                    return Some(error("No drawing with that id on this chart (see list)."));
                }
                self.chart.push_undo();
                self.chart.drawings = list;
                self.chart.drawings_changed += 1;
                text(format!("Changed {done}. The user can undo with Ctrl+Z."))
            }
            // Groups, as the Object tree has them: a new one, or more
            // drawings into one that's there.
            "group" => {
                let ids = match self.drawing_ids(a) {
                    Ok(v) => v,
                    Err(e) => return Some(error(e)),
                };
                let mut list = self.chart.drawings.clone();
                let tag = if a.get("group").is_some_and(|g| !g.is_null()) {
                    let tag = match self.drawing_group(a) {
                        Ok(g) => g,
                        Err(e) => return Some(error(e)),
                    };
                    // In front of those there, so the group stays where it is.
                    let above = groups::members(&list, tag.id).into_iter().rfind(|id| !ids.contains(id));
                    for d in list.iter_mut().filter(|d| ids.contains(&d.id)) {
                        d.group = Some(tag.clone());
                    }
                    if above.is_some() {
                        groups::place(&mut list, &ids, above);
                    }
                    tag
                } else {
                    if ids.len() < 2 {
                        return Some(error(
                            "A new group needs two drawings or more in \"ids\" (or \"group\", to add to one).",
                        ));
                    }
                    let n = groups::next_id(&list);
                    let name = match st(a, "name").trim() {
                        "" => trf!("Group {n}"),
                        n => n.to_string(),
                    };
                    groups::group(&mut list, &ids, name)
                };
                self.chart.push_undo();
                self.chart.drawings = list;
                self.chart.drawings_changed += 1;
                pretty(&json!({
                    "group": {"id": tag.id, "name": tag.name},
                    "ids": groups::members(&self.chart.drawings, tag.id),
                }))
            }
            // A whole group, or some drawings out of theirs.
            "ungroup" => {
                let ids = match self.drawing_ids(a) {
                    Ok(v) => v,
                    Err(e) => return Some(error(e)),
                };
                let mut list = self.chart.drawings.clone();
                let mut done = 0;
                for d in list.iter_mut().filter(|d| ids.contains(&d.id)) {
                    done += d.group.take().is_some() as usize;
                }
                if done == 0 {
                    return Some(error("Those drawings aren't in a group (see list)."));
                }
                groups::tidy(&mut list);
                self.chart.push_undo();
                self.chart.drawings = list;
                self.chart.drawings_changed += 1;
                text(format!(
                    "Took {done} out of their group. The user can undo with Ctrl+Z."
                ))
            }
            "rename_group" => {
                let tag = match self.drawing_group(a) {
                    Ok(g) => g,
                    Err(e) => return Some(error(e)),
                };
                let name = st(a, "name").trim();
                if name.is_empty() {
                    return Some(error("rename_group needs \"group\" and \"name\"."));
                }
                self.chart.push_undo();
                groups::rename(&mut self.chart.drawings, tag.id, name);
                self.chart.drawings_changed += 1;
                text(format!("\"{}\" is now \"{name}\".", tag.name))
            }
            // Settings → Drawings: the look new drawings of a kind get, and
            // what happens after a drawing.
            "defaults" => {
                match norm(st(a, "after_drawing")).as_str() {
                    "cursor" | "backtothecursor" => self.set_after_drawing(true),
                    "keep" | "keepthetool" => self.set_after_drawing(false),
                    "" => {}
                    o => return Some(error(format!("after_drawing is keep or cursor, not \"{o}\"."))),
                }
                let name = st(a, "tool");
                if !name.is_empty() {
                    let tool = match tool_named(name) {
                        Ok(t) => t,
                        Err(e) => return Some(error(e)),
                    };
                    if flag(a, "reset") == Some(true) {
                        self.reset_drawing_default(tool);
                    } else {
                        let mut style = self
                            .draw_styles
                            .get(&tool)
                            .cloned()
                            .unwrap_or_else(|| DrawStyle::for_tool(tool));
                        if let Err(e) = style_from(tool, a, &mut style) {
                            return Some(error(e));
                        }
                        self.save_drawing_default(tool, &style);
                    }
                }
                let own: Vec<Value> = self
                    .draw_styles
                    .iter()
                    .map(|(t, s)| {
                        let d = Drawing {
                            id: 0,
                            tool: *t,
                            pts: Vec::new(),
                            style: s.clone(),
                            text: String::new(),
                            locked: false,
                            hidden: false,
                            visible_on: None,
                            group: None,
                        };
                        json!({"tool": snake(&format!("{t:?}")), "style": style_json(&d)})
                    })
                    .collect();
                pretty(&json!({
                    "after_drawing": if self.back_to_cursor { "cursor" } else { "keep" },
                    "tools_with_their_own_default": own,
                }))
            }
            // Named drawing templates (the bar's palette button).
            "templates" => {
                let tools: Vec<Tool> = match st(a, "tool") {
                    "" => super::control::drawing_tools().collect(),
                    n => match tool_named(n) {
                        Ok(t) => vec![t],
                        Err(e) => return Some(error(e)),
                    },
                };
                let list: Vec<Value> = tools
                    .into_iter()
                    .filter_map(|t| {
                        // Each name, with the text it puts on a drawing if it keeps one.
                        let names: Vec<Value> = self
                            .store
                            .templates(&TemplateKind::Drawing(t).key())
                            .iter()
                            .map(
                                |x| match self.drawing_template(t, &x.name).filter(|d| !d.text.is_empty()) {
                                    Some(d) => json!({"name": x.name, "text": d.text}),
                                    None => json!(x.name),
                                },
                            )
                            .collect();
                        (!names.is_empty()).then(|| json!({"tool": snake(&format!("{t:?}")), "templates": names}))
                    })
                    .collect();
                pretty(&json!(list))
            }
            "template" => {
                let Some(id) = num(a, "id").map(|v| v as u64) else {
                    return Some(error("template needs \"id\" (the drawing) and \"name\"."));
                };
                let Some(d) = self.chart.drawings.iter().find(|d| d.id == id).cloned() else {
                    return Some(error("No drawing with that id on this chart."));
                };
                let name = st(a, "name");
                if name.is_empty() {
                    return Some(error("template needs \"name\"."));
                }
                match norm(st(a, "do")).as_str() {
                    "save" => {
                        let kind = TemplateKind::Drawing(d.tool);
                        let keep = a.get("keep_text").and_then(Value::as_bool).unwrap_or(false);
                        let tpl = crate::chart::draw::DrawingTemplate::of(&d, keep);
                        match serde_json::to_string(&tpl) {
                            Ok(j) => {
                                if let Err(e) = self.store.save_template(&kind.key(), name, &j) {
                                    return Some(error(format!("Couldn't save it: {e}")));
                                }
                                let what = if tpl.text.is_empty() { "look" } else { "look and text" };
                                text(format!("Saved {}'s {what} as \"{name}\".", d.tool.name()))
                            }
                            Err(e) => error(e.to_string()),
                        }
                    }
                    "delete" => {
                        self.delete_template(TemplateKind::Drawing(d.tool), name);
                        text(format!("Deleted \"{name}\"."))
                    }
                    _ => match self.drawing_template(d.tool, name) {
                        Some(tpl) => {
                            self.chart.push_undo();
                            if let Some(x) = self.chart.drawings.iter_mut().find(|x| x.id == id) {
                                tpl.apply(x);
                            }
                            self.chart.drawings_changed += 1;
                            text(format!("Applied \"{name}\"."))
                        }
                        None => error(format!("{} has no template \"{name}\" (see templates).", d.tool.name())),
                    },
                }
            }
            _ => return None,
        })
    }

    /// Settings → Drawings: after drawing, back to the cursor or not.
    pub(crate) fn set_after_drawing(&mut self, cursor: bool) {
        self.back_to_cursor = cursor;
        self.save_value(crate::settings::AFTER_DRAWING, if cursor { "cursor" } else { "keep" });
    }

    /// `chart_view` actions for the multi-chart and alert lines.
    pub(crate) fn tool_chart_view_more(&mut self, a: &Value) -> Option<Value> {
        Some(match st(a, "action") {
            "maximize" => {
                if self.chart_count() < 2 {
                    return Some(error("There's one chart; maximize is for a multi-chart layout."));
                }
                let want = flag(a, "on").unwrap_or(self.multi.maximized.is_none());
                if want != self.multi.maximized.is_some() {
                    self.toggle_maximized();
                }
                text(if want {
                    "The active chart fills the chart area (the others are kept)."
                } else {
                    "All charts are shown."
                })
            }
            "sync" => {
                let mut s = self.multi.sync;
                for (k, to) in [
                    ("symbol", &mut s.symbol),
                    ("interval", &mut s.interval),
                    ("crosshair", &mut s.crosshair),
                    ("time", &mut s.time),
                    ("date_range", &mut s.date_range),
                ] {
                    if let Some(v) = flag(a, k) {
                        *to = v;
                    }
                }
                self.set_sync(s);
                json_text(&json!({
                    "symbol": s.symbol, "interval": s.interval, "crosshair": s.crosshair,
                    "time": s.time, "date_range": s.date_range,
                }))
            }
            "new_charts" => {
                use crate::multi::NewChart;
                let to = match norm(st(a, "mode")).as_str() {
                    "copy" | "copyactive" | "copythischart" => NewChart::CopyActive,
                    "blank" | "blankchart" => NewChart::Blank,
                    _ => return Some(error("new_charts takes mode: copy (the active chart whole) or blank.")),
                };
                if to != self.layout.new_chart {
                    self.layout.new_chart = to;
                    self.multi.changed += 1;
                }
                text(match to {
                    NewChart::CopyActive => "New charts in the grid copy the active chart.",
                    NewChart::Blank => "New charts in the grid start blank, on the active chart's symbol and interval.",
                })
            }
            "drawings_visible" => {
                let on = flag(a, "on").unwrap_or(self.layout.hide_drawings);
                self.layout.hide_drawings = !on;
                text(if on {
                    "Drawings are shown."
                } else {
                    "Drawings are hidden (not deleted)."
                })
            }
            "lock_drawings" => {
                let on = flag(a, "on").unwrap_or(!self.layout.lock_drawings);
                self.layout.lock_drawings = on;
                text(if on {
                    "Every drawing is locked: the user can't move them by accident."
                } else {
                    "Drawings are unlocked."
                })
            }
            "magnet" => {
                let on = flag(a, "on").unwrap_or(!self.layout.magnet);
                self.layout.magnet = on;
                text(if on {
                    "The magnet is on: the user's drawing points snap to the bars' prices."
                } else {
                    "The magnet is off."
                })
            }
            "reset_sizes" => {
                self.multi.cells = None;
                self.multi.changed += 1;
                text("The charts are back to even sizes.")
            }
            "alert_lines" => {
                let s = &mut self.chart.style;
                if let Some(v) = flag(a, "on") {
                    s.alert_lines = v;
                }
                if let Some(v) = flag(a, "scale") {
                    s.alert_tags = v;
                }
                if let Some(c) = a.get("color").and_then(colour) {
                    s.alert_color = c;
                }
                if let Some(w) = num(a, "width") {
                    s.alert_width = w.clamp(1.0, 4.0) as u8;
                }
                match norm(st(a, "line_style")).as_str() {
                    "dashed" => s.alert_style = LineStyle::Dashed,
                    "dotted" => s.alert_style = LineStyle::Dotted,
                    "solid" => s.alert_style = LineStyle::Solid,
                    _ => {}
                }
                let out = json!({
                    "alert_lines": s.alert_lines,
                    "alerts_on_scale": s.alert_tags,
                    "color": hex(s.alert_color),
                    "width": s.alert_width,
                    "line_style": snake(&format!("{:?}", s.alert_style)),
                });
                self.chart.touch();
                pretty(&out)
            }
            _ => return None,
        })
    }

    /// The alert an `alerts` create call asks for.
    pub(super) fn alert_from(&self, a: &Value) -> Result<Alert, String> {
        let Some(all) = a.get("conditions").and_then(Value::as_array).filter(|c| !c.is_empty()) else {
            return self.alert_on_one(a);
        };
        if all.len() > MAX_CONDITIONS {
            return Err(format!("An alert has at most {MAX_CONDITIONS} conditions."));
        }
        if all.len() > 1 && !st(a, "watchlist").is_empty() {
            return Err("An alert with several conditions watches one symbol, not a watchlist.".into());
        }
        const OWN: [&str; 8] = [
            "value",
            "op",
            "change_pct",
            "bars",
            "drawing",
            "indicator",
            "plot",
            "script_alert",
        ];
        let mut made: Vec<Alert> = Vec::new();
        for (k, c) in all.iter().enumerate() {
            let (Some(c), mut one) = (c.as_object(), a.clone()) else {
                return Err("conditions is a list of objects, like {\"value\": 100, \"op\": \"crossing\"}.".into());
            };
            // Its own part of the call; the rest is the alert's.
            if let Some(o) = one.as_object_mut() {
                o.retain(|k, _| !OWN.contains(&k.as_str()));
                o.extend(
                    c.iter()
                        .filter(|(k, _)| OWN.contains(&k.as_str()))
                        .map(|(k, v)| (k.clone(), v.clone())),
                );
                // One interval for all: the chart's, unless told.
                if all.len() > 1 && st(a, "timeframe").is_empty() {
                    o.insert("timeframe".into(), self.chart.tf.label().into());
                }
            }
            made.push(
                self.alert_on_one(&one)
                    .map_err(|e| format!("Condition {}: {e}", k + 1))?,
            );
        }
        let conditions: Vec<_> = made.iter().map(|m| (m.condition.clone(), None)).collect();
        let mut alert = made.swap_remove(0);
        alert.set_conditions(conditions);
        // Judged together at the close, as the dialog starts it.
        if alert.several() && st(a, "freq").is_empty() {
            alert.freq = Freq::OncePerBarClose;
        }
        Ok(alert)
    }

    /// An alert with the one condition the call names.
    fn alert_on_one(&self, a: &Value) -> Result<Alert, String> {
        let said = norm(st(a, "op"));
        let op = match said.as_str() {
            "crossingup" | "crossesup" | "up" => Op::CrossingUp,
            "crossingdown" | "crossesdown" | "down" => Op::CrossingDown,
            "greaterthan" | "above" | "gt" => Op::GreaterThan,
            "lessthan" | "below" | "lt" => Op::LessThan,
            _ => Op::Crossing,
        };
        let mut freq = freq_named(st(a, "freq")).unwrap_or_default();
        let mut tf = match st(a, "timeframe") {
            "" => self.chart.tf.label(),
            t => opentern_core::Timeframe::parse(t)
                .ok_or(format!("\"{t}\" isn't a timeframe."))?
                .label(),
        };
        let (ind, value) = (st(a, "indicator"), num(a, "value"));
        // A watchlist alert runs on symbols no chart shows.
        let mut anywhere = true;
        let condition = if let Some(pct) = num(a, "change_pct") {
            if !(pct.is_finite() && pct != 0.0) {
                return Err("change_pct is the move in %, like 5.".into());
            }
            let dir = match said.as_str() {
                _ if pct < 0.0 => Dir::Down,
                "down" | "falls" | "drops" | "below" | "lessthan" | "crossingdown" => Dir::Down,
                "up" | "rises" | "above" | "greaterthan" | "crossingup" => Dir::Up,
                _ => Dir::Either,
            };
            // The day's change, as the watchlist's, unless told otherwise.
            if st(a, "timeframe").is_empty() {
                tf = "1D".into();
            }
            Condition::Move {
                dir,
                pct: pct.abs(),
                bars: num(a, "bars").unwrap_or(1.0).clamp(1.0, 500.0) as u32,
            }
        } else if let Some(id) = num(a, "drawing") {
            let Some(d) = self.chart.drawings.iter().find(|d| d.id == id as u64) else {
                return Err("No drawing with that id on this chart (see drawings list).".into());
            };
            anywhere = false;
            let c = crate::alerts::line_condition(d, op).ok_or(format!(
                "{} can't have an alert: a trend line, ray, extended line, horizontal line or horizontal ray can.",
                d.tool.name()
            ))?;
            // A trend line only counts between its ends.
            if let Condition::Line {
                extend: false, t1, t2, ..
            } = &c
                && *t1.max(t2) <= crate::alerts::now_ms()
            {
                return Err(
                    "That trend line ends before now, so its alert could never go off. Draw a ray through the same points and use that."
                        .into(),
                );
            }
            c
        } else if !ind.is_empty() {
            let uid = self.find_study(ind).ok_or(format!("\"{ind}\" isn't on the chart."))?;
            let sv = self.chart.studies.iter().find(|s| s.uid == uid);
            let m = sv.ok_or("That study just went away.")?.meta();
            let run = self.scripts.iter().find(|r| r.uid == Some(uid));
            // Python runs only with the app, on the chart's symbol.
            anywhere = run.is_none_or(|r| r.pine.is_some() || r.lang.in_process());
            let want = st(a, "script_alert");
            if want.is_empty() {
                let pt = norm(st(a, "plot"));
                let k = m.plots.iter().position(|p| norm(p.title) == pt);
                if k.is_none() && !pt.is_empty() {
                    let all: Vec<&str> = m.plots.iter().map(|p| p.title).collect();
                    return Err(format!(
                        "{} has no plot \"{}\". It has: {}.",
                        m.short,
                        st(a, "plot"),
                        all.join(", ")
                    ));
                }
                let k = k.unwrap_or(0);
                let p = m.plots.get(k).ok_or(format!("{} has no plots to alert on.", m.short))?;
                Condition::Plot {
                    uid,
                    study: m.short.to_string(),
                    plot: k,
                    title: crate::dialogs::alert::plot_name(m.short, p.title),
                    op,
                    value,
                }
            } else {
                let run = run
                    .filter(|_| anywhere)
                    .ok_or(format!("{} has no alerts of its own.", m.short))?;
                let titles = run.pine.as_ref().map(|p| p.alert_conditions()).unwrap_or_default();
                let title = titles.iter().find(|t| norm(t) == norm(want)).cloned();
                if title.is_none() && norm(want) != "any" {
                    return Err(match titles.is_empty() {
                        true => format!(
                            "{} has no alertcondition(); use script_alert \"any\" for its alert() calls.",
                            m.short
                        ),
                        false => format!(
                            "{} has no alert \"{want}\". It has: {}; or any.",
                            m.short,
                            titles.join(", ")
                        ),
                    });
                }
                Condition::Script {
                    uid,
                    study: m.short.to_string(),
                    title,
                }
            }
        } else {
            anywhere = false;
            Condition::Price {
                op,
                value: value
                    .ok_or("Say what to watch: \"value\" (a price), \"change_pct\", \"drawing\" or \"indicator\".")?,
            }
        };
        let (wl, symbol) = (st(a, "watchlist"), st(a, "symbol"));
        let mut list = None;
        let symbol = if !wl.is_empty() {
            let k = self.list_index(wl).ok_or(format!("No watchlist called \"{wl}\"."))?;
            if !anywhere {
                return Err(
                    "A watchlist alert can watch a move in % (change_pct) or an indicator, not a price, a drawing or a Python script."
                        .into(),
                );
            }
            let w = &self.watchlists[k];
            let symbols: Vec<_> = w.symbols().into_iter().take(crate::dialogs::alert::MAX_LIST).collect();
            if symbols.is_empty() {
                return Err(format!("{} has no symbols.", w.name));
            }
            list = Some(ListTarget {
                name: w.name.clone(),
                symbols,
            });
            // Once would stop at the first symbol.
            if freq == Freq::Once {
                freq = Freq::OncePerBar;
            }
            String::new()
        } else if symbol.is_empty() {
            self.chart.symbol.id.clone()
        } else {
            let id = match self.known_symbol(symbol) {
                Some(s) => s.id,
                None if symbol.contains(':') => symbol.to_uppercase(),
                None => {
                    return Err(format!(
                        "Which {symbol}? Give its full id, like NASDAQ:AAPL (see search_symbols)."
                    ));
                }
            };
            if id != self.chart.symbol.id && (condition.on_study() || num(a, "drawing").is_some()) {
                return Err("Indicators and drawings are the chart's: open the symbol first, or use watchlist.".into());
            }
            id
        };
        let expires = num(a, "expires_days").filter(|d| *d > 0.0);
        let mut alert = Alert {
            name: st(a, "name").to_string(),
            symbol,
            tf,
            message: st(a, "message").to_string(),
            freq,
            condition,
            list,
            ext: a.get("extended_hours").and_then(Value::as_bool),
            expires: expires.map(|d| crate::alerts::now_ms() + (d * 86_400_000.0) as i64),
            ..Alert::default()
        };
        // Told the way the person's last new alert was.
        self.last_notify(&mut alert);
        Ok(alert)
    }

    /// What an `edit` call changes about an alert (a price alert's level is
    /// `move`).
    pub(super) fn alert_edited(&self, x: &mut Alert, a: &Value) -> Result<(), String> {
        let mut any = false;
        for (k, to) in [("name", &mut x.name), ("message", &mut x.message)] {
            if let Some(s) = a.get(k).and_then(Value::as_str) {
                *to = s.to_string();
                any = true;
            }
        }
        if a.get("freq").is_some() {
            x.freq =
                freq_named(st(a, "freq")).ok_or("freq is once, once_per_bar, once_per_bar_close or every_time.")?;
            any = true;
        }
        if let Some(d) = num(a, "expires_days") {
            x.expires = (d > 0.0).then(|| crate::alerts::now_ms() + (d * 86_400_000.0) as i64);
            any = true;
        }
        if let Some(on) = a.get("extended_hours").and_then(Value::as_bool) {
            if on && !crate::watcher::extendable(x) {
                return Err("extended_hours is for alerts on a US stock's price or its move in %.".into());
            }
            x.ext = Some(on);
            any = true;
        }
        if a.get("conditions").is_some() {
            if x.list.is_some() {
                return Err("A watchlist alert's condition can't be changed: make a new one.".into());
            }
            // On its own symbol, interval and trigger, unless told.
            let mut call = a.clone();
            for (k, v) in [("symbol", &x.symbol), ("timeframe", &x.tf)] {
                if st(a, k).is_empty() {
                    call[k] = v.as_str().into();
                }
            }
            let new = self.alert_from(&call)?;
            // The studies it had that aren't on the chart now stay with it.
            let old: Vec<_> = (0..x.parts())
                .map(|k| (x.part(k).clone(), x.spec(k).cloned()))
                .collect();
            let spec = |c: &Condition| old.iter().find(|o| o.0 == *c).and_then(|o| o.1.clone());
            x.set_conditions(new.conditions().map(|c| (c.clone(), spec(c))));
            x.tf = new.tf;
            any = true;
        }
        match any {
            true => Ok(()),
            false => Err(
                "edit takes name, message, freq, expires_days (0 = never), extended_hours or conditions (all of them, in place of those it has). For a price alert's level use move."
                    .into(),
            ),
        }
    }

    /// `alerts` actions: move one to a price, delete them all.
    pub(crate) fn tool_alerts_more(&mut self, a: &Value) -> Option<Value> {
        Some(match st(a, "action") {
            "move" => {
                let (Some(id), Some(price)) = (num(a, "id"), num(a, "price")) else {
                    return Some(error("move needs \"id\" and \"price\"."));
                };
                let id = id as i64;
                let on_price = |x: &Alert| -> Vec<usize> {
                    let is = |k: &usize| matches!(x.part(*k), Condition::Price { .. });
                    (0..x.parts()).filter(is).collect()
                };
                let alert = self.alerts.list.iter().map(|(x, _)| x).find(|x| x.id == id);
                let levels = alert.map(on_price).unwrap_or_default();
                let part = match num(a, "condition") {
                    Some(k) => levels.iter().copied().find(|x| *x as f64 + 1.0 == k),
                    None if levels.len() > 1 => {
                        return Some(error(
                            "That alert watches several prices: say which with \"condition\" (1 is its first).",
                        ));
                    }
                    None => levels.first().copied(),
                };
                let Some(part) = part else {
                    return Some(error("No price alert with that id."));
                };
                self.move_alert((id, part), price);
                text(format!("Moved it to {price}."))
            }
            "quiet" | "snooze_all" => {
                let on = flag(a, "on").unwrap_or(true);
                if st(a, "action") == "quiet" {
                    self.alerts.set_quiet(&mut self.store, on);
                    text(match on {
                        true => "Alerts fire without a sound now; they're still logged and sent.",
                        false => "Alerts sound again.",
                    })
                } else {
                    self.alerts.set_snoozed(&mut self.store, on);
                    text(match on {
                        true => "Every alert is snoozed: none is watched until they're resumed.",
                        false => "Alerts are watched again.",
                    })
                }
            }
            "delete_all" => {
                if flag(a, "confirm") != Some(true) {
                    return Some(error(
                        "This deletes every alert and can't be undone. Ask the user first, then call again with \"confirm\": true.",
                    ));
                }
                let ids: Vec<i64> = self.alerts.list.iter().map(|(x, _)| x.id).collect();
                let n = ids.len();
                for id in ids {
                    self.delete_alert(id);
                }
                text(format!("Deleted all {n} alerts."))
            }
            _ => return None,
        })
    }

    /// The `workspaces` tool: the numbered pills above the top bar.
    pub(crate) fn tool_workspaces(&mut self, a: &Value) -> Value {
        let n = self.ws.list.len();
        // 1-based numbers, as on the pills.
        let pick = |k: &str| {
            num(a, k)
                .map(|v| v.round() as usize)
                .filter(|v| (1..=n).contains(v))
                .map(|v| v - 1)
        };
        let out_of_range = || error(format!("There are {n} workspaces; use a number from 1 to {n}."));
        match st(a, "action") {
            "switch" => match pick("number") {
                Some(i) => {
                    self.switch_workspace(i);
                    if self.ws.current != i {
                        return error(format!("Workspace {} is still the one shown.", self.ws.current + 1));
                    }
                    text(format!(
                        "Workspace {} ({}) is shown; the tools act on its charts.",
                        i + 1,
                        self.ws_title(i)
                    ))
                }
                None => out_of_range(),
            },
            "new" => {
                self.new_workspace();
                let n = self.ws.current + 1;
                text(if self.untitled() {
                    format!(
                        "Workspace {n} is new and shown, with a blank chart: use open_symbol to put a symbol on it."
                    )
                } else {
                    format!(
                        "Workspace {n} is new and shown, on the layout \"{}\" (changes to its setup show wherever that's \
                         open) with {}: use open_symbol for another symbol, or layouts new for a blank chart.",
                        self.layout_name, self.chart.symbol.id
                    )
                })
            }
            "close" => match pick("number").or(a.get("number").is_none().then_some(self.ws.current)) {
                Some(_) if n == 1 => error("The last workspace can't be closed."),
                Some(i) => {
                    let name = self.ws_title(i);
                    self.close_workspace(i);
                    if self.ws.list.len() == n {
                        return error(format!("{name} is still open: it couldn't be closed."));
                    }
                    text(format!("Closed {name} (the user can reopen it with Ctrl+Shift+T)."))
                }
                None => out_of_range(),
            },
            "reopen" => {
                let before = self.ws.list.len();
                self.reopen_workspace();
                if self.ws.list.len() > before {
                    text(format!("Reopened {}.", self.ws_title(self.ws.current)))
                } else {
                    error("No workspace was closed in this run.")
                }
            }
            "rename" => match pick("number").or(a.get("number").is_none().then_some(self.ws.current)) {
                Some(i) => {
                    self.rename_workspace(i, st(a, "name"));
                    text(format!("Workspace {} is \"{}\".", i + 1, self.ws_title(i)))
                }
                None => out_of_range(),
            },
            "duplicate" => match pick("number").or(a.get("number").is_none().then_some(self.ws.current)) {
                Some(i) => {
                    self.duplicate_workspace(i);
                    if self.ws.list.len() == n {
                        return error("It couldn't be copied.");
                    }
                    text(format!("Copied it to workspace {}, now shown.", self.ws.current + 1))
                }
                None => out_of_range(),
            },
            "move" => match (pick("number"), pick("to")) {
                (Some(i), Some(to)) => {
                    self.move_workspace(i, to);
                    text(format!("Moved it to place {}.", to + 1))
                }
                _ => out_of_range(),
            },
            _ => {
                let list: Vec<Value> = (0..n)
                    .map(|i| {
                        let charts = if i == self.ws.current {
                            self.chart_count()
                        } else {
                            self.ws.list[i].saved.as_ref().map_or(1, |s| s.charts.len())
                        };
                        let main = if i == self.ws.current {
                            let c = if self.active == 0 {
                                Some(&self.chart)
                            } else {
                                self.slots.first().and_then(|s| s.as_ref()).map(|s| &s.chart)
                            };
                            c.map(|c| (c.symbol.id.clone(), c.tf.label()))
                        } else {
                            self.ws.list[i]
                                .saved
                                .as_ref()
                                .and_then(|s| s.charts.first())
                                .map(|c| (c.symbol.id.clone(), c.tf.label()))
                        };
                        json!({
                            "number": i + 1,
                            "name": self.ws_title(i),
                            "renamed": self.ws.list[i].name.is_some(),
                            "symbol": main.as_ref().map(|m| m.0.clone()),
                            "interval": main.as_ref().map(|m| m.1.clone()),
                            "charts": charts,
                            "shown": i == self.ws.current,
                        })
                    })
                    .collect();
                pretty(&json!({"workspaces": list}))
            }
        }
    }
}
