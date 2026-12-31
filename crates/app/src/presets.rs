//! Presets of an indicator's or a script's inputs (issue #184): saved by
//! name from its settings' Defaults menu, and to and from `.json` files. A
//! strategy's come with its properties (capital, commission, order size).
//! Never colours, styles or what's visible: applying one leaves the look.
//!
//! They're templates of the kind `inputs:<study id>`, so they're there on
//! every chart, travel with the templates in exports and handoffs, and an
//! older Opentern keeps them without knowing them. A file is the same JSON
//! ([`Preset`]), and untrusted: [`Preset::read`].

use crate::app::App;
use crate::i18n::{nt, tr};
use crate::icons::ph;
use opentern_engine::Props;
use opentern_series::Meta;
use opentern_series::study::{InputKind, InputSpec, Inputs, Value as In, parse_link, within};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// The start of their template kinds; the study's id follows.
pub(crate) const KIND: &str = "inputs:";
const FORMAT: &str = "opentern-preset";
/// Bump it only for a change older versions can't read.
const VERSION: u64 = 1;
/// Far past any real one.
const MAX_BYTES: u64 = 256 << 10;
const MAX_NAME: usize = 60;
const MAX_TEXT: usize = 10_000;

pub(crate) fn kind(study: &str) -> String {
    format!("{KIND}{study}")
}

/// A picked file: its name without the extension and what's in it, or why
/// it couldn't be read.
pub(crate) type Read = Result<(String, Vec<u8>), String>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Preset {
    format: String,
    version: u64,
    /// The study's id; a script's without its folder.
    study: String,
    /// The study's own name.
    #[serde(default)]
    title: String,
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

/// A script's id without its folder, which is another computer's; `None`
/// for a built-in.
fn script_id(id: &str) -> Option<String> {
    let (lang, file) = id.split_once(':')?;
    Some(format!("{lang}:{}", file.rsplit('/').next().unwrap_or(file)))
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
            format: FORMAT.into(),
            version: VERSION,
            study: script_id(meta.id).unwrap_or_else(|| meta.id.to_string()),
            title: meta.name.to_string(),
            name: clean(name),
            inputs: kept,
            properties: props.and_then(|p| p.as_object().cloned()).unwrap_or_default(),
        }
    }

    /// Reads a file for this study (`stem`: its name, for a preset without
    /// one). Only what the study takes stays in it. The error is a sentence
    /// to show.
    pub fn read(bytes: &[u8], stem: &str, meta: &Meta, strategy: bool) -> Result<Preset, String> {
        let not_one = || nt!("That file isn't an input preset.").to_string();
        // (Some editors start a file with a byte order mark.)
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let v: Value = serde_json::from_slice(bytes).map_err(|_| not_one())?;
        if v.get("format").and_then(Value::as_str) != Some(FORMAT) {
            return Err(not_one());
        }
        if v.get("version").and_then(Value::as_u64).is_some_and(|n| n > VERSION) {
            return Err(
                nt!("This file was made by a newer version of Opentern. Update Opentern to import it.").to_string(),
            );
        }
        let mut p: Preset = serde_json::from_value(v).map_err(|_| not_one())?;
        let empty = p.inputs.is_empty() && p.properties.is_empty();
        let mut inputs = Map::new();
        for spec in &meta.inputs {
            if let Some(x) = p.inputs.get(spec.id).and_then(|v| value_for(spec, v)) {
                inputs.insert(spec.id.to_string(), json_of(&x));
            }
        }
        p.inputs = inputs;
        p.properties = match strategy {
            true => (p.properties.iter())
                .filter_map(|(k, v)| Some((k.clone(), property(k, v)?)))
                .collect(),
            false => Map::new(),
        };
        // A script may have another file name or folder here.
        let ours = match (script_id(meta.id), script_id(&p.study)) {
            (Some(a), Some(b)) => a == b || p.title == meta.name,
            _ => p.study == meta.id,
        };
        if !ours || empty || (p.inputs.is_empty() && p.properties.is_empty()) {
            return Err(nt!("That preset is for another indicator or script.").to_string());
        }
        let name = [p.name.as_str(), stem, meta.short]
            .into_iter()
            .map(clean)
            .find(|n| !n.is_empty())
            .unwrap_or_default();
        p.name = name;
        Ok(p)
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

    fn same_values(&self, other: &Preset) -> bool {
        self.inputs == other.inputs && self.properties == other.properties
    }

    /// Writes it to `path` (`.json` added when it's missing), under the
    /// file's name.
    pub fn write(mut self, path: &Path) -> Result<(), String> {
        let mut to = path.to_path_buf();
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
            let mut s = path.as_os_str().to_owned();
            s.push(".json");
            // (Nobody was asked about a file with that name.)
            if !Path::new(&s).exists() {
                to = PathBuf::from(s);
            }
        }
        let stem = to.file_stem().map(|s| clean(&s.to_string_lossy()));
        if let Some(stem) = stem.filter(|s| !s.is_empty()) {
            self.name = stem;
        }
        let json = serde_json::to_string_pretty(&self).map_err(|e| e.to_string())?;
        std::fs::write(&to, json + "\n").map_err(|e| e.to_string())
    }
}

/// Reads a picked file, no more of it than a preset can be.
pub(crate) fn read_file(path: &Path) -> Read {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(nt!("That file isn't an input preset.").into());
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    Ok((stem.unwrap_or_default(), bytes))
}

fn dialog(title: &str) -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter(tr("Input presets"), &["json"])
}

/// Import: the system's picker, and the file read off the UI thread.
pub(crate) fn pick_file(ctx: &egui::Context) -> Option<crossbeam_channel::Receiver<Option<Read>>> {
    if crate::app::headless() {
        return None;
    }
    let (tx, rx) = crossbeam_channel::bounded(1);
    // Made here (some platforms need the UI thread), awaited on another.
    let fut = dialog(tr("Import")).pick_file();
    let (ctx, window) = (ctx.clone(), ctx.viewport_id());
    std::thread::spawn(move || {
        let _ = tx.send(pollster::block_on(fut).map(|h| read_file(h.path())));
        ctx.request_repaint_of(window);
    });
    Some(rx)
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

    /// The name an imported preset goes under: its own, with a number when
    /// a different preset has it (a file never writes over one of yours).
    pub(crate) fn free_preset_name(&self, meta: &Meta, p: &Preset) -> String {
        let numbered = (2..).map(|n| format!("{} ({n})", p.name));
        let free = |n: &String| match self.saved_preset(meta, n) {
            Some(there) => there.same_values(p),
            None => !self.has_preset(meta, n),
        };
        std::iter::once(p.name.clone())
            .chain(numbered)
            .find(free)
            .unwrap_or_default()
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

    /// Export: asks where, and writes it there off the UI thread. The file
    /// is offered under the saved preset's name when it's one of them.
    pub(crate) fn export_preset(&mut self, meta: &Meta, p: Preset) {
        if crate::app::headless() || self.preset_export.is_some() {
            return;
        }
        let saved = self.presets(meta).into_iter();
        let name = saved
            .filter_map(|n| self.saved_preset(meta, &n).map(|s| (n, s)))
            .find(|(_, s)| s.same_values(&p))
            .map_or_else(|| meta.short.to_string(), |(n, _)| n);
        let name = name.replace(|c: char| c.is_control() || "/\\:*?\"<>|".contains(c), "_");
        let (tx, rx) = crossbeam_channel::bounded(1);
        // Made here (some platforms need the UI thread), awaited on another.
        let fut = dialog(tr("Export")).set_file_name(format!("{name}.json")).save_file();
        let ctx = self.egui_ctx.clone();
        std::thread::spawn(move || {
            let went = pollster::block_on(fut).map_or(Ok(()), |h| p.write(h.path()));
            let _ = tx.send(went);
            ctx.request_repaint();
        });
        self.preset_export = Some(rx);
    }

    pub(crate) fn poll_preset_export(&mut self) {
        use crossbeam_channel::TryRecvError;
        match self.preset_export.as_ref().map(|rx| rx.try_recv()) {
            None | Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(Err(e))) => self.notify(ph::WARNING, nt!("Couldn't export."), &e, None),
            Some(_) => {}
        }
        self.preset_export = None;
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
