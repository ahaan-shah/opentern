//! `settings`: what the user changes in Settings and in the Chart settings
//! dialog, for the agent. Left out on purpose (the maintainer, 21 Dec 2026):
//! About and updates, keyboard shortcuts, data providers, agents, the
//! folders, the Editor's page, the language, agent animations, the price
//! cache, the proxy, the title bar, starting at login, notification
//! accounts and export/import. Colours are `appearance`'s and the chart
//! type `chart_view`'s.

use super::control::{norm, st};
use super::cursor::{Place, Spot, Step};
use super::looks::Scope;
use super::tools::{error, json_text, text};
use crate::app::App;
use crate::chart::ChartStyle;
use crate::sound::{self, Repeat, Tone};
use opentern_data::overview::Market;
use serde_json::{Map, Value, json};

/// Chart settings the agent may set, by `ChartStyle`'s own field names,
/// with what each takes (shown by `get`).
const CHART: &[(&str, &str)] = &[
    ("line_width", "1-4"),
    ("baseline_level", "0-100, % of the pane from the bottom"),
    ("box_size", "renko, kagi, point & figure; null = ATR"),
    ("atr_length", "bars"),
    ("pnf_reversal", "boxes"),
    ("line_break", "lines"),
    ("row_ticks", "footprint ticks per row; null = auto"),
    ("imbalance", "footprint imbalance, %"),
    ("precision", "decimals 0-8; null = the symbol's"),
    ("timezone", "exchange, utc, local or a zone like Asia/Kolkata"),
    ("show_body", "bool"),
    ("show_borders", "bool"),
    ("show_wick", "bool"),
    ("color_on_prev_close", "bool"),
    ("show_title", "bool"),
    (
        "show_session",
        "bool: the extended hours' name (Overnight) beside their icon",
    ),
    ("show_ohlc", "bool"),
    ("show_bar_change", "bool"),
    (
        "show_volume",
        "bool: the figure in the status line; the volume bars are the Volume indicator (indicator hide)",
    ),
    ("show_study_titles", "bool"),
    ("show_study_inputs", "bool"),
    ("show_study_values", "bool"),
    ("last_price_line", "bool"),
    ("last_price_label", "bool"),
    ("countdown", "bool"),
    ("ext_price_label", "bool"),
    ("ext_price_line", "bool"),
    ("pre_market_color", SESSION_BACKGROUND),
    ("after_hours_color", SESSION_BACKGROUND),
    ("overnight_color", SESSION_BACKGROUND),
    ("pre_market_label_color", SESSION_LABEL),
    ("after_hours_label_color", SESSION_LABEL),
    ("overnight_label_color", SESSION_LABEL),
    ("study_labels", "bool"),
    ("high_low_labels", "bool"),
    ("price_only", "bool: auto-scale fits the candles only"),
    ("alert_tags", "bool"),
    ("alert_lines", "bool"),
    ("alert_width", "1-4"),
    ("alert_style", "solid, dashed or dotted"),
    (
        "event_marks",
        "bool: dividends, splits, earnings and rollovers above the time axis",
    ),
    ("scale_font", "px"),
    ("top_margin", "%"),
    ("bottom_margin", "%"),
    ("right_margin", "bars"),
    ("gradient", "bool"),
    ("show_grid_vert", "bool"),
    ("show_grid_horz", "bool"),
    ("crosshair_style", "solid, dashed or dotted"),
    ("watermark", "bool"),
];

/// What the extended hours' colours on US stocks take.
const SESSION_BACKGROUND: &str = "the background behind the bars: #RRGGBB or a name; null = the usual";
const SESSION_LABEL: &str = "the price's label and line, the icon and name: #RRGGBB or a name; null = the usual";

/// The extended hours' colours: written as a colour, null for the usual.
fn session_colour(key: &str) -> bool {
    CHART
        .iter()
        .any(|(k, takes)| *k == key && [SESSION_BACKGROUND, SESSION_LABEL].contains(takes))
}

/// What alerts do while Opentern is closed, as Settings → Notifications
/// words it.
const CLOSED: [&str; 3] = ["pause", "keep_checking", "keep_checking_after_restart"];

/// A chart setting as the agent writes it, in `ChartStyle`'s JSON.
fn chart_value(key: &str, v: &Value) -> Result<Value, String> {
    let style = |s: &str| match norm(s).as_str() {
        "solid" => Ok(json!("Solid")),
        "dashed" => Ok(json!("Dashed")),
        "dotted" => Ok(json!("Dotted")),
        _ => Err(format!("{key} is solid, dashed or dotted.")),
    };
    Ok(match key {
        "alert_style" | "crosshair_style" => style(v.as_str().unwrap_or(""))?,
        _ if session_colour(key) => match v {
            Value::Null => Value::Null,
            Value::String(s) if matches!(norm(s).as_str(), "default" | "theme" | "usual") => Value::Null,
            _ => {
                let c = v.as_str().and_then(super::looks::parse_colour);
                json!(c.ok_or(format!("{key} is #RRGGBB, a name like blue, or null for the usual."))?)
            }
        },
        "timezone" => {
            let s = v.as_str().unwrap_or("").trim();
            match norm(s).as_str() {
                "exchange" | "" => json!("Exchange"),
                "utc" | "gmt" => json!("Utc"),
                "local" | "computer" => json!("Local"),
                _ if jiff::tz::TimeZone::get(s).is_ok() => {
                    json!({"Zone": s})
                }
                _ => {
                    return Err(format!(
                        "\"{s}\" isn't a timezone: use exchange, utc, local or e.g. Asia/Kolkata."
                    ));
                }
            }
        }
        _ => v.clone(),
    })
}

/// A chart setting as `get` shows it.
fn chart_shown(key: &str, v: &Value) -> Value {
    match (key, v) {
        ("alert_style" | "crosshair_style", Value::String(s)) => json!(s.to_lowercase()),
        ("timezone", Value::String(s)) => json!(s.to_lowercase()),
        (_, Value::Number(n)) if session_colour(key) => {
            json!(super::more::hex(opentern_series::Rgba(n.as_u64().unwrap_or(0) as u32)))
        }
        ("timezone", Value::Object(o)) => o.get("Zone").cloned().unwrap_or(Value::Null),
        _ => v.clone(),
    }
}

/// `style` with `patch` (checked keys and values) applied.
fn patched(style: &ChartStyle, patch: &Map<String, Value>) -> Result<ChartStyle, String> {
    let mut v = serde_json::to_value(style).map_err(|e| e.to_string())?;
    for (k, val) in patch {
        if k == "extended_hours" {
            continue;
        }
        if !CHART.iter().any(|(c, _)| c == k) {
            let all: Vec<&str> = CHART.iter().map(|(c, _)| *c).collect();
            return Err(format!(
                "chart has no \"{k}\". It takes: {}, extended_hours. Other colours are appearance's, the chart type chart_view's.",
                all.join(", ")
            ));
        }
        v[k] = chart_value(k, val)?;
    }
    serde_json::from_value(v).map_err(|e| {
        let what = patch.keys().cloned().collect::<Vec<_>>().join(", ");
        format!("Couldn't set {what}: {e}. help settings lists what each takes.")
    })
}

impl App {
    /// Where chart setting `key` shows on the active chart; `None` when
    /// it's no one place (the bars, the grid, the margins).
    fn setting_spot(&self, key: &str) -> Option<Spot> {
        let c = &self.chart;
        Some(match key {
            "show_volume" => Spot::Setting(c.id, Place::Volume),
            "show_title" | "show_session" | "show_ohlc" | "show_bar_change" => Spot::Setting(c.id, Place::Legend),
            "show_study_titles" | "show_study_inputs" | "show_study_values" => {
                Spot::Study(c.id, c.studies.first()?.uid)
            }
            "last_price_label" | "last_price_line" | "countdown" => Spot::Setting(c.id, Place::Price),
            "precision" | "scale_font" | "study_labels" | "high_low_labels" => Spot::Setting(c.id, Place::Scale),
            "timezone" => Spot::Bar("clock"),
            "extended_hours" => Spot::Bar("ext"),
            _ => return None,
        })
    }

    /// Where the cursor goes for a `set`: to each place it changes, once.
    /// None for what shows nowhere (sounds, number styles).
    pub(super) fn agent_leads_settings(&self, a: &Value) -> Vec<Step> {
        let legend = Spot::Setting(self.chart.id, Place::Legend);
        let mut spots = Vec::new();
        if let Some(patch) = a.get("chart").and_then(Value::as_object)
            && let Ok(new) = patched(&self.chart.style, patch)
        {
            let (was, new) = (json!(self.chart.style), json!(new));
            for (k, v) in patch {
                let changes = match k.as_str() {
                    "extended_hours" => v.as_bool().is_some_and(|on| on != self.chart.ext),
                    _ => was[k] != new[k],
                };
                spots.extend(self.setting_spot(k).filter(|s| changes && !spots.contains(s)));
            }
        }
        let logos = a["app"]["symbol_logos"].as_bool();
        if logos.is_some_and(|on| on != self.logos.enabled) && !spots.contains(&legend) {
            spots.push(legend);
        }
        // A volume that isn't there yet comes in at the legend's end.
        let volume = Spot::Setting(self.chart.id, Place::Volume);
        spots
            .into_iter()
            .map(|s| match s {
                s if s == volume => Step::press(s).or(legend),
                s => Step::press(s),
            })
            .collect()
    }

    /// The cursor pressed `spot`: the chart settings that show there.
    pub(super) fn settings_pressed(&mut self, spot: Spot, a: &Value) {
        let Some(patch) = a.get("chart").and_then(Value::as_object) else {
            return;
        };
        let here: Map<String, Value> = patch
            .iter()
            .filter(|(k, _)| self.setting_spot(k) == Some(spot))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !here.is_empty() {
            // The call itself reports anything wrong.
            let _ = self.set_chart_settings(&Value::Object(here), a);
        }
    }

    pub(crate) fn tool_settings(&mut self, a: &Value) -> Value {
        match norm(st(a, "action")).as_str() {
            "" | "get" => json_text(&self.settings_now()),
            "set" => {
                let mut done = Vec::new();
                if let Some(c) = a.get("chart") {
                    match self.set_chart_settings(c, a) {
                        Ok(s) => done.push(s),
                        Err(e) => return error(e),
                    }
                }
                if let Some(x) = a.get("app") {
                    match self.set_app_settings(x) {
                        Ok(s) => done.extend(s),
                        Err(e) => return error(e),
                    }
                }
                if done.is_empty() {
                    return error("set takes chart {…} and/or app {…}: help settings lists them.");
                }
                text(done.join(" "))
            }
            o => error(format!("settings has no action \"{o}\": use get or set.")),
        }
    }

    /// Every setting the agent may change, with its value now.
    fn settings_now(&self) -> Value {
        let style = serde_json::to_value(&self.chart.style).unwrap_or_default();
        let mut chart = Map::new();
        for (k, what) in CHART {
            chart.insert((*k).into(), json!([chart_shown(k, &style[*k]), what]));
        }
        chart.insert("extended_hours".into(), json!([self.chart.ext, "bool"]));
        let spec = sound::defaults(&self.store);
        let numbers: Map<String, Value> = Market::ALL
            .iter()
            .map(|m| {
                let n = crate::format::numbers(*m);
                let word = if n == crate::format::Numbers::Indian {
                    "lakhs"
                } else {
                    "millions"
                };
                (m.key().to_string(), json!(word))
            })
            .collect();
        json!({
            "chart": chart,
            "chart_note": "[value, what it takes] on the active chart. set {chart: {…}, scope?: chart | workspace (default) | all (every chart, and new ones)}.",
            "app": {
                "timezone": chart_shown("timezone", &serde_json::to_value(&self.timezone).unwrap_or_default()),
                "timezone_takes": "every chart's: exchange, utc, local or a zone like Asia/Kolkata",
                "hidden_files": self.shows_hidden_files(),
                "symbol_logos": self.logos.enabled,
                "large_numbers": numbers,
                "large_numbers_takes": "millions or lakhs, per market",
                "alert_sound": {
                    "tone": spec.tone.key(),
                    "repeat": match spec.repeat { Repeat::Until => json!("until_stopped"), Repeat::Times(n) => json!(n) },
                    "volume": (spec.volume * 100.0).round(),
                },
                "alert_sound_takes": {
                    "tone": Tone::ALL.iter().map(|t| t.key()).collect::<Vec<_>>(),
                    "repeat": "until_stopped, or 1, 2, 3, 5 or 10 times",
                    "volume": "0-100",
                },
                "when_closed": CLOSED[self.when_closed()],
                "when_closed_takes": CLOSED,
            },
        })
    }

    /// 0, 1 or 2: `CLOSED`.
    fn when_closed(&self) -> usize {
        let bg = crate::daemon::background_on(&self.store);
        let login = self.store.value(crate::daemon::AT_LOGIN).as_deref() == Some("on");
        match (bg, login) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => 2,
        }
    }

    fn set_chart_settings(&mut self, c: &Value, a: &Value) -> Result<String, String> {
        let scope = Scope::of(a)?;
        let Some(patch) = c.as_object() else {
            return Err("chart is an object, e.g. {\"show_volume\": false, \"countdown\": true}.".into());
        };
        // Checked once on the active chart before anything changes.
        let checked = patched(&self.chart.style, patch)?;
        let ext = match patch.get("extended_hours") {
            None => None,
            Some(v) => Some(v.as_bool().ok_or("extended_hours is true or false.")?),
        };
        if patch.contains_key("timezone") {
            // Every chart's, whatever the scope.
            self.set_timezone(checked.timezone);
        }
        if patch.keys().any(|k| k != "extended_hours" && k != "timezone") {
            self.restyle(scope, &|s| {
                if let Ok(n) = patched(s, patch) {
                    *s = n;
                }
            });
        }
        if let Some(on) = ext {
            match scope {
                Scope::Chart => self.set_ext(on),
                Scope::Workspace => self.each_chart(|a| a.set_ext(on)),
                Scope::All => {
                    self.set_app_chart_ext(on);
                    self.each_desk(|a| a.ext_everywhere(on));
                }
            }
        }
        let names: Vec<&str> = patch.keys().map(String::as_str).collect();
        let mut said = format!("Set {} on {}.", names.join(", "), scope.on());
        if names.contains(&"timezone") && scope != Scope::All {
            said += " The timezone is every chart's.";
        }
        if names.contains(&"show_volume") {
            said += " show_volume is only the figure in the status line: for the volume bars, use indicator show or hide on Volume.";
        }
        Ok(said)
    }

    fn set_app_settings(&mut self, x: &Value) -> Result<Vec<String>, String> {
        let Some(o) = x.as_object() else {
            return Err("app is an object, e.g. {\"symbol_logos\": false}.".into());
        };
        let known = [
            "timezone",
            "hidden_files",
            "symbol_logos",
            "large_numbers",
            "alert_sound",
            "when_closed",
        ];
        if let Some(k) = o.keys().find(|k| !known.contains(&k.as_str())) {
            return Err(format!(
                "app has no \"{k}\". It takes: {}. The rest of Settings (shortcuts, providers, agents, folders, language, the proxy, …) is the user's to change.",
                known.join(", ")
            ));
        }
        let mut done = Vec::new();
        if let Some(v) = o.get("timezone") {
            let zone = serde_json::from_value(chart_value("timezone", v)?).map_err(|e| e.to_string())?;
            self.set_timezone(zone);
            done.push("Every chart is on that timezone.".into());
        }
        if let Some(v) = o.get("hidden_files") {
            let on = v.as_bool().ok_or("hidden_files is true or false.")?;
            if on != self.shows_hidden_files() {
                self.toggle_hidden_files();
            }
            done.push(format!(
                "The explorer {} hidden files.",
                if on { "shows" } else { "leaves out" }
            ));
        }
        if let Some(v) = o.get("symbol_logos") {
            let on = v.as_bool().ok_or("symbol_logos is true or false.")?;
            self.logos.enabled = on;
            self.save_value("symbol_logos", if on { "on" } else { "off" });
            done.push(format!("Symbol logos are {}.", if on { "on" } else { "off" }));
        }
        if let Some(v) = o.get("large_numbers") {
            let m = v
                .as_object()
                .ok_or("large_numbers is {us|india|crypto: millions or lakhs}.")?;
            for (k, n) in m {
                let market = Market::ALL
                    .into_iter()
                    .find(|x| x.key() == norm(k))
                    .ok_or(format!("large_numbers has no market \"{k}\": us, india or crypto."))?;
                let style = match norm(n.as_str().unwrap_or("")).as_str() {
                    "millions" | "billions" | "intl" | "international" => crate::format::Numbers::Intl,
                    "lakhs" | "crores" | "indian" => crate::format::Numbers::Indian,
                    _ => return Err("large_numbers takes millions or lakhs.".into()),
                };
                crate::format::set_numbers(market, style);
            }
            self.save_value(crate::format::NUMBERS_KEY, &crate::format::numbers_json());
            done.push("Large numbers are set.".into());
        }
        if let Some(v) = o.get("alert_sound") {
            let mut spec = sound::defaults(&self.store);
            if let Some(t) = v.get("tone") {
                spec.tone = Tone::from_key(&norm(t.as_str().unwrap_or(""))).ok_or_else(|| {
                    let all: Vec<&str> = Tone::ALL.iter().map(|t| t.key()).collect();
                    format!("tone is one of {}.", all.join(", "))
                })?;
                self.save_value(sound::TONE_KEY, spec.tone.key());
            }
            if let Some(r) = v.get("repeat") {
                spec.repeat = match (r.as_u64(), norm(r.as_str().unwrap_or("")).as_str()) {
                    (Some(n), _) => Repeat::from_code(n as u32),
                    (None, "untilstopped" | "until" | "forever") => Repeat::Until,
                    (None, "once") => Repeat::Times(1),
                    _ => return Err("repeat is until_stopped or a number of times.".into()),
                };
                self.save_value(sound::REPEAT_KEY, &spec.repeat.code().to_string());
            }
            if let Some(vol) = v.get("volume").and_then(Value::as_f64) {
                spec.volume = (vol / 100.0).clamp(0.0, 1.0) as f32;
                self.save_value(sound::VOLUME_KEY, &format!("{:.2}", spec.volume));
            }
            done.push(format!(
                "Alerts ring with {} at {:.0}%.",
                spec.tone.key(),
                spec.volume * 100.0
            ));
        }
        if let Some(v) = o.get("when_closed") {
            let want = norm(v.as_str().unwrap_or(""));
            let k = CLOSED
                .iter()
                .position(|c| norm(c) == want)
                .ok_or(format!("when_closed is {}.", CLOSED.join(", ")))?;
            self.set_when_closed(k)?;
            done.push(format!(
                "While Opentern is closed, alerts {}.",
                CLOSED[k].replace('_', " ")
            ));
        }
        Ok(done)
    }

    /// Settings → Notifications → "When Opentern is closed".
    fn set_when_closed(&mut self, k: usize) -> Result<(), String> {
        use crate::daemon::{AT_LOGIN, BACKGROUND};
        self.save_value(BACKGROUND, if k > 0 { "on" } else { "off" });
        let at_login = self.store.value(AT_LOGIN).as_deref() == Some("on");
        let want = k == 2;
        if want != at_login {
            let dir = self.store.dir().to_path_buf();
            let separate = dir != opentern_core::data_dir();
            crate::daemon::set_at_login(&dir, separate, want)
                .map_err(|e| format!("Couldn't set alerts to start at login: {e}"))?;
            self.save_value(AT_LOGIN, if want { "on" } else { "off" });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_settings_patch_only_what_they_name() {
        let s = ChartStyle::default();
        let p: Map<String, Value> =
            serde_json::from_value(json!({"show_volume": false, "timezone": "Asia/Kolkata", "alert_style": "dashed"}))
                .unwrap();
        let n = patched(&s, &p).unwrap();
        assert!(!n.show_volume);
        assert_eq!(
            n.timezone,
            crate::chart::style::TimeZoneChoice::Zone("Asia/Kolkata".into())
        );
        assert_eq!(n.alert_style, opentern_series::study::LineStyle::Dashed);
        assert_eq!(n.countdown, s.countdown);
        let bad: Map<String, Value> = serde_json::from_value(json!({"up_body": 1})).unwrap();
        assert!(patched(&s, &bad).unwrap_err().contains("appearance"));
        // The extended hours: a colour goes in as written and back to the usual.
        let set = |s: &ChartStyle, v: Value| patched(s, v.as_object().unwrap());
        let n = set(&s, json!({"overnight_color": "#26C6DA", "show_session": false})).unwrap();
        assert_eq!(n.overnight_color, Some(opentern_series::Rgba::hex(0x26C6DA)));
        assert!(!n.show_session);
        let shown = serde_json::to_value(&n).unwrap();
        assert_eq!(
            chart_shown("overnight_color", &shown["overnight_color"]),
            json!("#26C6DA")
        );
        assert_eq!(
            set(&n, json!({"overnight_color": null, "show_session": true})).unwrap(),
            s
        );
        assert!(set(&s, json!({"overnight_color": "nice"})).is_err());
        // The label's is apart from the background's.
        let n = set(&n, json!({"overnight_label_color": "#FFFFFF"})).unwrap();
        assert_eq!(n.overnight_label_color, Some(opentern_series::Rgba::hex(0xFFFFFF)));
        assert_eq!(n.overnight_color, Some(opentern_series::Rgba::hex(0x26C6DA)));
        let shown = serde_json::to_value(&n).unwrap();
        assert_eq!(
            chart_shown("overnight_label_color", &shown["overnight_label_color"]),
            json!("#FFFFFF")
        );
        let n = set(&n, json!({"overnight_label_color": "theme"})).unwrap();
        assert_eq!(n.overnight_label_color, None);
        assert!(n.overnight_color.is_some());
        let bad: Map<String, Value> = serde_json::from_value(json!({"show_volume": "maybe"})).unwrap();
        assert!(patched(&s, &bad).is_err());
    }

    /// Every chart setting offered is a real field of the chart's look.
    #[test]
    fn every_chart_setting_is_a_field() {
        let v = serde_json::to_value(ChartStyle::default()).unwrap();
        for (k, _) in CHART {
            assert!(v.get(*k).is_some(), "{k}");
        }
    }
}
