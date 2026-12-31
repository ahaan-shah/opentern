//! Presets of an indicator's or a script's inputs (issue #184), saved by
//! name from its settings' Defaults menu. A strategy's come with its
//! properties (capital, commission, order size). Never colours, styles or
//! what's visible: applying one leaves the look.
//!
//! They're templates of the kind `inputs:<study id>`, so they're there on
//! every chart, travel with the templates in exports and handoffs, and an
//! older Opentern keeps them without knowing them. An imported workspace's
//! are untrusted: values are held to what the study takes.

use crate::app::App;
use opentern_engine::Props;
use opentern_series::Meta;
use opentern_series::study::{InputKind, InputSpec, Inputs, Value as In, parse_link, within};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The start of their template kinds; the study's id follows.
pub(crate) const KIND: &str = "inputs:";
const MAX_NAME: usize = 60;
const MAX_TEXT: usize = 10_000;

pub(crate) fn kind(study: &str) -> String {
    format!("{KIND}{study}")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Preset {
    #[serde(default)]
    pub name: String,
    /// By the inputs' ids.
    inputs: Map<String, Value>,
    /// A strategy's properties, as `strategy(...)`'s arguments.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    properties: Map<String, Value>,
}

/// The strategy script behind a study.
pub(crate) struct Strategy {
    pub file: String,
    /// What the script declares, and what's set now.
    base: Props,
    now: Props,
}

/// A name as it's kept: one line, not endless.
pub(crate) fn clean(name: &str) -> String {
    let line: String = name.chars().filter(|c| !c.is_control()).collect();
    line.trim()
        .chars()
        .take(MAX_NAME)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// An input a preset can hold. Colours are the look's.
fn holds(spec: &InputSpec) -> bool {
    !matches!(spec.kind, InputKind::Color)
}

/// `v` for this input, if it takes it. A source linked to another
/// indicator isn't kept: the link names one on that chart only.
fn value_for(spec: &InputSpec, v: &Value) -> Option<In> {
    let v = match v {
        Value::Bool(b) => In::Bool(*b),
        Value::Number(n) => n.as_i64().map(In::Int).or_else(|| n.as_f64().map(In::Float))?,
        Value::String(s) if s.chars().count() <= MAX_TEXT => In::Text(s.clone()),
        _ => return None,
    };
    let v = spec.accepts(&v).filter(|_| holds(spec))?;
    let In::Text(s) = &v else { return Some(v) };
    let fine = match &spec.kind {
        InputKind::Source => parse_link(s).is_none(),
        InputKind::Timeframe { options: None, .. } => s.is_empty() || opentern_pine::parse_timeframe(s).is_some(),
        InputKind::Session { options: None } => {
            s.len() <= 200 && s.chars().all(|c| c.is_ascii_digit() || "-,:".contains(c))
        }
        InputKind::Time => opentern_pine::parse_input_time(s, &jiff::tz::TimeZone::UTC).is_some(),
        InputKind::Symbol => s.len() <= 500 && !s.chars().any(char::is_control),
        _ => true,
    };
    fine.then_some(v)
}

fn json_of(v: &In) -> Value {
    match v {
        In::Int(x) => (*x).into(),
        In::Float(x) => (*x).into(),
        In::Bool(x) => (*x).into(),
        In::Text(x) => x.clone().into(),
    }
}

/// `v` for this strategy property, held to its limits and choices; `None`
/// when it isn't one or can't be.
fn property(key: &str, v: &Value) -> Option<Value> {
    let number = |min: f64, max: f64| Some(Value::from(within(v.as_f64()?, min, max)));
    let whole = |max: f64| Some(Value::from(within(v.as_f64()?, 0.0, max) as u64));
    let one_of = |all: &[&str]| all.contains(&v.as_str()?).then(|| v.clone());
    match key {
        "initial_capital" => number(0.01, 1e15),
        "default_qty_value" => number(0.0, 1e12),
        "commission_value" => number(0.0, 1e9),
        "margin_long" | "margin_short" => number(0.0, 1000.0),
        "risk_free_rate" => number(-100.0, 1000.0),
        "pyramiding" => whole(1e6),
        "slippage" | "backtest_fill_limits_assumption" => whole(10_000.0),
        "default_qty_type" => one_of(&["fixed", "cash", "percent_of_equity"]),
        "commission_type" => one_of(&["percent", "cash_per_contract", "cash_per_order"]),
        "close_entries_rule" => one_of(&["ANY", "FIFO"]),
        "margin_calls" => one_of(&["maintenance", "strict"]),
        "process_orders_on_close"
        | "calc_on_order_fills"
        | "calc_on_every_tick"
        | "fill_orders_on_standard_ohlc"
        | "use_bar_magnifier" => v.as_bool().map(Value::from),
        _ => None,
    }
}

impl Preset {
    /// Whether this study has anything a preset could keep.
    pub fn possible(meta: &Meta, strategy: bool) -> bool {
        strategy || meta.inputs.iter().any(holds)
    }

    pub fn of(meta: &Meta, inputs: &Inputs, strategy: Option<&Strategy>, name: &str) -> Preset {
        let mut kept = Map::new();
        for spec in meta.inputs.iter().filter(|s| holds(s)) {
            let v = inputs.values.get(spec.id).unwrap_or(&spec.default);
            if !matches!((&spec.kind, v), (InputKind::Source, In::Text(s)) if parse_link(s).is_some()) {
                kept.insert(spec.id.to_string(), json_of(v));
            }
        }
        let props = strategy.map(|s| s.now.to_json());
        Preset {
            name: clean(name),
            inputs: kept,
            properties: props.and_then(|p| p.as_object().cloned()).unwrap_or_default(),
        }
    }

    /// Its values over `inputs`. What the study no longer has is skipped,
    /// and what the preset doesn't hold stays as it is.
    fn fill(&self, meta: &Meta, inputs: &mut Inputs) {
        for spec in &meta.inputs {
            if let Some(x) = self.inputs.get(spec.id).and_then(|v| value_for(spec, v)) {
                inputs.set(spec.id, x);
            }
        }
    }

    /// What it makes of the strategy's saved settings.
    fn overrides(&self, s: &Strategy) -> Value {
        let mut all = s.now.to_json();
        for (k, v) in &self.properties {
            if let Some(v) = property(k, v) {
                all[k.as_str()] = v;
            }
        }
        Props::from_json(&all, s.base.mintick, s.base.min_qty).diff_json(&s.base)
    }
}

impl App {
    /// The strategy script behind study `uid`, with its properties.
    pub(crate) fn preset_strategy(&self, uid: u64) -> Option<Strategy> {
        let run = (self.scripts.iter()).find(|r| r.uid == Some(uid) && r.kind == "strategy")?;
        let (tick, min) = (
            self.chart.symbol.tick_size,
            crate::pine_host::min_qty_of(&self.chart.symbol),
        );
        let over = self.strategy_overrides(&run.file);
        Some(Strategy {
            file: run.file.clone(),
            base: Props::from_json(&run.props, tick, min),
            now: Props::from_json(&opentern_engine::merge_json(&run.props, &over), tick, min),
        })
    }

    /// The names of a study's presets. One this version can't read stays
    /// saved, out of the list.
    pub(crate) fn presets(&self, meta: &Meta) -> Vec<String> {
        let all = self.store.templates(&kind(meta.id)).iter();
        all.filter(|t| serde_json::from_str::<Preset>(&t.json).is_ok())
            .map(|t| t.name.clone())
            .collect()
    }

    pub(crate) fn has_preset(&self, meta: &Meta, name: &str) -> bool {
        self.store.templates(&kind(meta.id)).iter().any(|t| t.name == name)
    }

    pub(crate) fn saved_preset(&self, meta: &Meta, name: &str) -> Option<Preset> {
        let t = self.store.templates(&kind(meta.id)).iter().find(|t| t.name == name)?;
        serde_json::from_str(&t.json).ok()
    }

    /// Saves it under its name, over one that has it.
    pub(crate) fn save_preset(&mut self, meta: &Meta, p: &Preset) {
        if let Ok(json) = serde_json::to_string(p)
            && !p.name.is_empty()
            && let Err(e) = self.store.save_template(&kind(meta.id), &p.name, &json)
        {
            self.couldnt_save(e);
        }
    }

    pub(crate) fn delete_preset(&mut self, meta: &Meta, name: &str) {
        if let Err(e) = self.store.delete_template(&kind(meta.id), name) {
            self.couldnt_save(e);
        }
    }

    /// Puts a preset on study `uid` of the active chart. A strategy's
    /// properties are its script's, on every chart, as in its settings.
    pub(crate) fn apply_preset(&mut self, uid: u64, p: &Preset) {
        let Some(s) = self.chart.studies.iter().find(|s| s.uid == uid) else {
            return;
        };
        let mut inputs = s.inst.inputs.clone();
        p.fill(s.meta(), &mut inputs);
        if inputs != s.inst.inputs {
            self.chart.set_inputs(uid, &inputs);
        }
        if let Some(s) = self.preset_strategy(uid).filter(|_| !p.properties.is_empty()) {
            let over = p.overrides(&s);
            if over != self.strategy_overrides(&s.file) {
                self.set_strategy_overrides(&s.file, over);
            }
        }
    }

    /// `OPENTERN_STILL=presets[:none|many|name]`: an RSI's settings with
    /// sample presets.
    pub(crate) fn still_presets(&mut self, what: &str) {
        let Some(meta) = opentern_series::builtins::by_id("rsi") else {
            return;
        };
        if !self.chart.studies.iter().any(|s| s.meta().id == meta.id) {
            self.add_study(meta);
        }
        let Some(uid) = self
            .chart
            .studies
            .iter()
            .find(|s| s.meta().id == meta.id)
            .map(|s| s.uid)
        else {
            return;
        };
        let mut names: Vec<String> = match what {
            "none" => Vec::new(),
            _ => vec!["Scalping".into(), "Swing".into()],
        };
        if what == "many" {
            names.extend((1..=20).map(|n| format!("Setup {n}")));
        }
        for n in names {
            let p = Preset::of(meta, &meta.default_inputs(), None, &n);
            self.save_preset(meta, &p);
        }
        let Some(mut d) = crate::dialogs::StudySettings::new(self, uid) else {
            return;
        };
        match what {
            "name" => d.naming = Some("Swing".into()),
            _ => self.still_menu = Some("study-defaults".into()),
        }
        self.modal = Some(crate::dialogs::Modal::Study(d));
    }
}

#[cfg(test)]
mod tests;
