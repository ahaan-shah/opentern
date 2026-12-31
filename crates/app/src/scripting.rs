//! Scripts on the chart. A script file (Python now, Pine next) becomes a
//! study: Python runs in a worker process and its plots are written into an
//! "external" study; the study's declaration (inputs, plots, levels) comes
//! from the script and is rebuilt when the script changes.

use crate::app::App;
use crate::chart::SavedStudy;
use crate::i18n::{msg, nt};
use opentern_script::python;
use opentern_series::Rgba;
use opentern_series::study::{
    Category, Format, HLineSpec, InputKind, InputSpec, Inputs, Instance, LineStyle, Meta, Offset, Output, Placement,
    PlotSpec, PlotStyle, Value,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Python,
    Pine,
    Luau,
    Js,
    Ts,
    /// Not scripts: files the Script Editor opens too (notes, instructions
    /// for the agents, data). `Lang::of` never gives these.
    Text,
    Markdown,
    Csv,
    /// A picture, shown and never edited as text.
    Image,
}

/// A hidden file that's plain text with no ending of its own (`.env`,
/// `.gitignore`).
fn dotfile(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_prefix('.')
        .is_some_and(|n| !n.is_empty() && !n.contains('.') && n != "ds_store")
}

impl Lang {
    /// A file the Script Editor opens: a script, or a text, Markdown or
    /// CSV file.
    pub fn of_file(file: &str) -> Option<Lang> {
        let lower = file.to_ascii_lowercase();
        Lang::of(file).or(if lower.ends_with(".txt") {
            Some(Lang::Text)
        } else if lower.ends_with(".md") || lower.ends_with(".markdown") {
            Some(Lang::Markdown)
        } else if lower.ends_with(".csv") {
            Some(Lang::Csv)
        } else if crate::editor::live::is_picture(std::path::Path::new(file)) {
            Some(Lang::Image)
        } else if dotfile(&lower) {
            Some(Lang::Text)
        } else {
            None
        })
    }

    /// It runs (on the chart, in the screener, …): not a text file.
    pub fn is_script(self) -> bool {
        !matches!(self, Lang::Text | Lang::Markdown | Lang::Csv | Lang::Image)
    }

    /// A script language by its file name. Only scripts.
    pub fn of(file: &str) -> Option<Lang> {
        if file.ends_with(".py") {
            Some(Lang::Python)
        } else if file.ends_with(".pine") {
            Some(Lang::Pine)
        } else if file.ends_with(".luau") || file.ends_with(".lua") {
            Some(Lang::Luau)
        } else if file.ends_with(".js") {
            Some(Lang::Js)
        } else if file.ends_with(".ts") {
            Some(Lang::Ts)
        } else {
            None
        }
    }

    /// The file extension, shown in the New script menu.
    pub fn ext(self) -> &'static str {
        match self {
            Lang::Python => ".py",
            Lang::Pine => ".pine",
            Lang::Luau => ".luau",
            Lang::Js => ".js",
            Lang::Ts => ".ts",
            Lang::Text => ".txt",
            Lang::Markdown => ".md",
            Lang::Csv => ".csv",
            Lang::Image => ".png",
        }
    }

    /// Compiled and run in process (everything but Python).
    pub fn in_process(self) -> bool {
        self != Lang::Python && self.is_script()
    }
}

/// One script on the chart.
pub struct ScriptRun {
    pub lang: Lang,
    pub file: String,
    runner: Option<python::Runner>,
    /// The chart study, once the script has produced its first output.
    pub uid: Option<u64>,
    /// How it was saved (inputs, look, pane), to restore on first output.
    pub(crate) restore: Option<SavedStudy>,
    desc: Option<python::Meta>,
    signature: String,
    pub error: Option<String>,
    pub log: String,
    sent_version: u64,
    sent_inputs: Option<Inputs>,
    /// A fingerprint of the other indicators' lines last sent (Python).
    sent_links: u64,
    last_run: Option<Instant>,
    in_flight: bool,
    /// The last output (for strategies: the orders).
    pub output: Option<python::Output>,
    pub kind: String,
    pub props: serde_json::Value,
    /// Pine: the compiled script, the file's modification time and the
    /// symbol it was compiled for (`syminfo.*` is baked in).
    pub(crate) pine: Option<opentern_pine::Script>,
    /// Pine: the last compile error (the last good version keeps running).
    /// Python: open the Editor on its first error if it never ran.
    pub(crate) tell: bool,
    pub(crate) compile_error: Option<String>,
    pub(crate) mtime: Option<std::time::SystemTime>,
    pub(crate) env_key: String,
    pub(crate) checked: Option<Instant>,
    /// Bumped on every Python result (strategy runs rebuild on it).
    pub(crate) out_seq: u64,
    /// The first bar of its last run, and of the one its output is from.
    sent_from: Option<i64>,
    pub(crate) ran_from: Option<i64>,
}

fn leak(s: impl Into<String>) -> &'static str {
    Box::leak(s.into().into_boxed_str())
}

pub fn parse_color(s: &str) -> Rgba {
    let h = s.trim().trim_start_matches('#');
    match h.len() {
        6 => u32::from_str_radix(h, 16).map(Rgba::hex).unwrap_or(Rgba::hex(0x2962FF)),
        8 => u32::from_str_radix(h, 16).map(Rgba).unwrap_or(Rgba::hex(0x2962FF)),
        _ => match s {
            "red" => Rgba::hex(0xF23645),
            "green" => Rgba::hex(0x089981),
            "orange" => Rgba::hex(0xFF9800),
            "purple" => Rgba::hex(0x9C27B0),
            "yellow" => Rgba::hex(0xFFEB3B),
            "gray" | "grey" => Rgba::hex(0x787B86),
            "white" => Rgba::hex(0xFFFFFF),
            "black" => Rgba::hex(0x363A45),
            _ => Rgba::hex(0x2962FF),
        },
    }
}

fn plot_style(s: &str) -> PlotStyle {
    match s {
        "linebr" => PlotStyle::LineBr,
        "stepline" | "step" => PlotStyle::StepLine,
        "histogram" | "hist" => PlotStyle::Histogram,
        "columns" => PlotStyle::Columns,
        "area" => PlotStyle::Area,
        "circles" => PlotStyle::Circles,
        "cross" => PlotStyle::Cross,
        _ => PlotStyle::Line,
    }
}

fn line_style(s: &str) -> LineStyle {
    match s {
        "solid" => LineStyle::Solid,
        "dotted" => LineStyle::Dotted,
        _ => LineStyle::Dashed,
    }
}

fn input_spec(d: &python::InputDesc) -> InputSpec {
    let num = |v: &serde_json::Value| v.as_f64().unwrap_or(0.0);
    let (kind, default) = match d.kind.as_str() {
        "int" => (
            InputKind::Int {
                min: d.min.map(|v| v as i64).unwrap_or(-1_000_000_000),
                max: d.max.map(|v| v as i64).unwrap_or(1_000_000_000),
                step: d.step.map(|v| v as i64).filter(|s| *s > 0).unwrap_or(1),
            },
            Value::Int(num(&d.default) as i64),
        ),
        "float" => (
            InputKind::Float {
                min: d.min.unwrap_or(-1e12),
                max: d.max.unwrap_or(1e12),
                step: d.step.unwrap_or(0.1),
            },
            Value::Float(num(&d.default)),
        ),
        "bool" => (InputKind::Bool, Value::Bool(d.default.as_bool().unwrap_or(false))),
        "source" => (
            InputKind::Source,
            Value::Text(d.default.as_str().unwrap_or("close").into()),
        ),
        _ if !d.options.is_empty() => {
            let opts: Vec<&'static str> = d.options.iter().map(|o| leak(o.clone())).collect();
            (
                InputKind::Choice(Box::leak(opts.into_boxed_slice())),
                Value::Text(d.default.as_str().unwrap_or("").into()),
            )
        }
        _ => (InputKind::Text, Value::Text(d.default.as_str().unwrap_or("").into())),
    };
    InputSpec {
        id: leak(d.id.clone()),
        title: leak(d.title.clone()),
        kind,
        default,
        group: None,
        presentation: Default::default(),
    }
}

/// A study declaration for a Python script's latest description and output.
fn python_meta(file: &str, desc: &python::Meta, out: &python::Output) -> &'static Meta {
    let plots = out
        .plots
        .iter()
        .map(|p| PlotSpec {
            title: leak(p.title.clone()),
            style: plot_style(&p.style),
            colors: vec![("Color", parse_color(&p.color))],
            width: p.width.max(1),
            offset: Offset::Fixed(0),
            visible: true,
            base: 0.0,
            shape: None,
            options: None,
        })
        .collect();
    let hlines = out
        .hlines
        .iter()
        .map(|h| HLineSpec {
            title: leak(h.title.clone()),
            value: h.value,
            color: parse_color(&h.color),
            style: line_style(&h.style),
            width: 1,
            visible: true,
            editable: true,
        })
        .collect();
    let short = if desc.short.is_empty() {
        desc.name.clone()
    } else {
        desc.short.clone()
    };
    Box::leak(Box::new(Meta {
        id: leak(format!("py:{file}")),
        name: leak(desc.name.clone()),
        short: leak(short),
        category: Category::Oscillators,
        placement: if desc.overlay {
            Placement::Overlay
        } else {
            Placement::Pane
        },
        format: desc.precision.map(Format::Fixed).unwrap_or(Format::Price),
        inputs: desc.inputs.iter().map(input_spec).collect(),
        plots,
        hlines,
        fills: vec![],
        build: |_| Box::new(opentern_series::study::NullStudy),
    }))
}

fn signature(desc: &python::Meta, out: &python::Output) -> String {
    let mut s = format!("{}|{}|{:?}|", desc.name, desc.overlay, desc.precision);
    for i in &desc.inputs {
        s += &format!(
            "{}:{}:{}:{}:{}:{:?}:{:?}:{:?}|",
            i.id,
            i.title,
            i.kind,
            i.options.join(","),
            i.default,
            i.min,
            i.max,
            i.step
        );
    }
    for p in &out.plots {
        s += &format!("{}:{}:{}:{}|", p.title, p.color, p.width, p.style);
    }
    for h in &out.hlines {
        s += &format!("{}:{}:{}:{}|", h.title, h.value, h.color, h.style);
    }
    s
}

/// The chart's bars as a Python script sees them: daily and longer ones at
/// their session's open, as in the other languages.
fn script_bars(chart: &crate::chart::Chart) -> std::sync::Arc<Vec<opentern_core::Bar>> {
    let bars = chart.bars_arc();
    if chart.tf.is_intraday() {
        return bars;
    }
    let tz = jiff::tz::TimeZone::get(&chart.symbol.timezone).unwrap_or(jiff::tz::TimeZone::UTC);
    let market = opentern_core::calendar::Market::of(&chart.symbol);
    let at = |t| opentern_core::bartime::bar_opens(chart.tf, t, &tz, market);
    std::sync::Arc::new(
        bars.iter()
            .map(|b| opentern_core::Bar { time: at(b.time), ..*b })
            .collect(),
    )
}

/// Tells linked lines apart cheaply: every value's bits, hashed.
fn fingerprint(lines: &[(String, std::sync::Arc<Vec<f64>>)]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (k, v) in lines {
        k.hash(&mut h);
        for x in v.iter() {
            x.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

fn inputs_json(i: &Inputs) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (k, v) in &i.values {
        let j = match v {
            Value::Int(x) => serde_json::json!(x),
            Value::Float(x) => serde_json::json!(x),
            Value::Bool(x) => serde_json::json!(x),
            Value::Text(x) => serde_json::json!(x),
        };
        m.insert(k.clone(), j);
    }
    serde_json::Value::Object(m)
}

/// The last `n` bytes of a log, or a few less: never half a character.
fn keep_end(log: &mut String, n: usize) {
    let mut cut = log.len().saturating_sub(n);
    while !log.is_char_boundary(cut) {
        cut += 1;
    }
    log.drain(..cut);
}

/// The study id prefixes of scripts (`pine:ideas/rsi.pine`).
const SCRIPT_IDS: [&str; 5] = ["pine", "py", "luau", "js", "ts"];

/// Where `path` is after `from` moved to `to` (it, or something in it).
fn moved_path(path: &str, from: &str, to: &str) -> Option<String> {
    if path == from {
        Some(to.to_string())
    } else {
        path.strip_prefix(&format!("{from}/"))
            .map(|rest| format!("{to}/{rest}"))
    }
}

/// Renames study ids anywhere in a saved layout; true if any changed.
fn rewrite_ids(v: &mut serde_json::Value, id: &dyn Fn(&str) -> Option<String>) -> bool {
    match v {
        serde_json::Value::Object(m) => {
            let mut any = false;
            for (k, x) in m.iter_mut() {
                if k == "id"
                    && let Some(n) = x.as_str().and_then(id)
                {
                    *x = n.into();
                    any = true;
                } else {
                    any |= rewrite_ids(x, id);
                }
            }
            any
        }
        serde_json::Value::Array(a) => a.iter_mut().fold(false, |any, x| rewrite_ids(x, id) | any),
        _ => false,
    }
}

/// The folder for notes' pictures, in the scripts folder unless moved.
pub const ATTACHMENTS: &str = "attachments";

/// Walks the scripts folder: (script files, folders), relative paths with
/// `/`, sorted case-blind. Hidden folders and Python's caches are skipped;
/// depth is capped so a link loop can't run away.
pub fn scan_scripts(root: &std::path::Path) -> (Vec<String>, Vec<String>) {
    scan(root, false, None)
}

/// Scripts, and the text, Markdown, CSV and picture files the Editor opens.
pub fn scan_files(root: &std::path::Path) -> (Vec<String>, Vec<String>) {
    scan(root, true, None)
}

/// `scan_files` with the hidden ones too. What's inside a hidden folder is
/// read only once its folder is `open`: they can hold thousands (`.venv`).
fn scan_hidden(root: &std::path::Path, open: &std::collections::HashSet<String>) -> (Vec<String>, Vec<String>) {
    scan(root, true, Some(open))
}

fn scan(
    root: &std::path::Path,
    all: bool,
    hidden: Option<&std::collections::HashSet<String>>,
) -> (Vec<String>, Vec<String>) {
    #[allow(clippy::too_many_arguments)]
    fn walk(
        root: &std::path::Path,
        rel: &str,
        depth: usize,
        all: bool,
        hidden: Option<&std::collections::HashSet<String>>,
        inside: bool,
        files: &mut Vec<String>,
        dirs: &mut Vec<String>,
    ) {
        if depth > 8 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(root.join(rel)) else {
            return;
        };
        for e in rd.flatten() {
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            let dot = name.starts_with('.');
            // (Git's own folder never shows, as in other editors.)
            if name == "__pycache__" || name == ".git" || (dot && hidden.is_none()) {
                continue;
            }
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                dirs.push(path.clone());
                let inside = inside || dot;
                if !inside || hidden.is_some_and(|open| open.contains(&path)) {
                    walk(root, &path, depth + 1, all, hidden, inside, files, dirs);
                }
            } else if if all {
                Lang::of_file(&name).is_some()
            } else {
                Lang::of(&name).is_some()
            } {
                files.push(path);
            }
        }
    }
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    walk(root, "", 0, all, hidden, false, &mut files, &mut dirs);
    files.sort_by_key(|n| n.to_lowercase());
    dirs.sort_by_key(|n| n.to_lowercase());
    (files, dirs)
}

impl App {
    /// The scripts folder: the one picked in Settings → Editor, else
    /// `scripts` in the workspace.
    pub fn scripts_dir(&self) -> PathBuf {
        self.folders
            .scripts
            .clone()
            .unwrap_or_else(|| self.store.dir().join("scripts"))
    }

    /// Where pictures added to notes are saved: picked in Settings →
    /// Editor, else `attachments` in the scripts folder.
    pub fn attachments_dir(&self) -> PathBuf {
        self.folders
            .attachments
            .clone()
            .unwrap_or_else(|| self.scripts_dir().join(ATTACHMENTS))
    }

    /// Where snapshots are saved: picked in Settings → General, else
    /// `snapshots` in the workspace.
    pub fn snapshots_dir(&self) -> PathBuf {
        self.folders
            .snapshots
            .clone()
            .unwrap_or_else(|| self.store.dir().join("snapshots"))
    }

    fn sdk_dir(&self) -> PathBuf {
        self.store.dir().join("python")
    }

    /// Script files in the scripts folder and its subfolders, as paths
    /// relative to it ("ideas/rsi.pine"), sorted.
    pub fn script_files(&self) -> Vec<String> {
        let (files, _) = scan_scripts(&self.scripts_dir());
        files
    }

    /// What the Script Editor's explorer lists: scripts and text,
    /// Markdown and CSV files.
    pub fn explorer_files(&self) -> Vec<String> {
        let (files, _) = scan_files(&self.scripts_dir());
        files
    }

    /// The files and folders the explorer shows: with the hidden ones once
    /// they're asked for (Ctrl+H).
    pub(crate) fn explorer_shows(&self) -> (Vec<String>, Vec<String>) {
        match self.editor.hidden {
            Some(true) => scan_hidden(&self.scripts_dir(), &self.editor.open_dirs),
            _ => scan_files(&self.scripts_dir()),
        }
    }

    /// Reads the scripts folder for the Editor, once a frame; not while its
    /// panel or its files glide (a folder with hundreds takes milliseconds).
    pub(crate) fn list_files(&mut self) {
        let e = &self.editor;
        if e.started && (self.desks.settled.is_some() || e.files_moving) {
            return;
        }
        let (files, dirs) = self.explorer_shows();
        let all = if self.editor.hidden == Some(true) {
            self.explorer_files()
        } else {
            files.clone()
        };
        self.editor.listed = (files, dirs, all);
    }

    /// The Editor's files, as last read.
    pub(crate) fn listed_files(&self) -> Vec<String> {
        self.editor.listed.2.clone()
    }

    /// Puts a script on the chart.
    pub fn add_script(&mut self, file: &str) -> bool {
        self.start_script(file, None)
    }

    /// A script file or folder was renamed or moved from `from` to `to`
    /// (paths in the scripts folder): the scripts on every chart follow it,
    /// keeping their place, inputs and look, and so do the other
    /// workspaces, the saved layouts and the strategy settings.
    pub(crate) fn follow_script_move(&mut self, from: &str, to: &str) {
        let moved = |k: &str| moved_path(k, from, to);
        let id = |id: &str| {
            let (lang, file) = id.split_once(':')?;
            SCRIPT_IDS
                .contains(&lang)
                .then(|| moved(file).map(|f| format!("{lang}:{f}")))?
        };
        let (root, sdk) = (self.scripts_dir(), self.sdk_dir());
        self.all_charts(|a| {
            for i in 0..a.scripts.len() {
                let Some(dest) = moved(&a.scripts[i].file) else {
                    continue;
                };
                let run = &mut a.scripts[i];
                run.file = dest.clone();
                if let Some(r) = &mut run.restore {
                    r.id = format!("{}:{dest}", crate::pine_host::lang_key(run.lang));
                }
                if run.lang.in_process() {
                    a.compile_pine(i);
                } else if run.runner.is_some() {
                    let ctx = a.egui_ctx.clone();
                    run.runner = Some(python::Runner::start(
                        root.join(&dest),
                        sdk.clone(),
                        std::sync::Arc::new(move || ctx.request_repaint()),
                    ));
                    // Its study takes the new name with its next output.
                    run.signature.clear();
                    run.sent_version = u64::MAX;
                    run.in_flight = false;
                }
            }
            for s in a.chart.pending_scripts.iter_mut().chain(&mut a.chart.starting) {
                if let Some(n) = id(&s.id) {
                    s.id = n;
                }
            }
        });
        // (Charts in their own windows and those a smaller grid hides too.)
        let rows = self.ws.list.iter_mut().chain(self.desks.other_rows());
        let away = rows.flat_map(|w| w.saved.iter_mut().flat_map(|l| l.all_charts_mut()));
        for s in away.chain(self.multi.hidden()).flat_map(|c| &mut c.studies) {
            if let Some(n) = id(&s.id) {
                s.id = n;
            }
        }
        // Saved layouts name their scripts too.
        let layouts: Vec<(i64, String)> = self.store.layouts().iter().map(|l| (l.id, l.name.clone())).collect();
        for (lid, name) in layouts {
            let Ok(Some(json)) = self.store.layout_json(lid) else {
                continue;
            };
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&json) else {
                continue;
            };
            if rewrite_ids(&mut v, &id)
                && let Err(e) = self.store.save_layout(lid, &name, &v.to_string())
            {
                self.couldnt_save(e);
            }
        }
        // So do its saved default and its presets.
        for old in self.store.studies_with_default() {
            if let (Some(new), Some(json)) = (id(&old), self.store.indicator_default(&old).map(str::to_string))
                && let Err(e) = (self.store.set_indicator_default(&new, Some(&json)))
                    .and_then(|_| self.store.set_indicator_default(&old, None))
            {
                self.couldnt_save(e);
            }
        }
        for kind in self.store.template_kinds(crate::presets::KIND) {
            if let Some(new) = kind.strip_prefix(crate::presets::KIND).and_then(id)
                && let Err(e) = self.store.move_templates(&kind, &crate::presets::kind(&new))
            {
                self.couldnt_save(e);
            }
        }
        for file in self.script_files() {
            let Some(old) = moved_path(&file, to, from) else {
                continue;
            };
            let over = self.strategy_overrides(&old);
            if over.as_object().is_some_and(|o| !o.is_empty()) {
                self.set_strategy_overrides(&old, serde_json::json!({}));
                self.set_strategy_overrides(&file, over);
            }
            let style = self.strategy_mark_style(&old);
            if style != Default::default() {
                self.set_strategy_mark_style(&file, style);
                self.set_strategy_mark_style(&old, Default::default());
            }
        }
    }

    /// Whether this is an imported Python script nobody has agreed to run.
    pub(crate) fn python_held(&self, file: &str) -> bool {
        file.ends_with(".py")
            && std::fs::read(self.scripts_dir().join(file)).is_ok_and(|bytes| {
                self.held_python()
                    .contains(&opentern_core::transfer::script_hash(&bytes))
            })
    }

    fn held_python(&self) -> Vec<String> {
        self.store
            .value(opentern_core::transfer::PYTHON_HELD_KEY)
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }

    /// The person pressed Run, asked twice: this script may run from now on.
    /// A script waiting on the chart's layout starts where it was saved.
    pub(crate) fn trust_python(&mut self, file: &str) {
        self.release_python(file);
        self.start_held(file);
    }

    pub(crate) fn release_python(&mut self, file: &str) {
        if let Ok(bytes) = std::fs::read(self.scripts_dir().join(file)) {
            let hash = opentern_core::transfer::script_hash(&bytes);
            let held: Vec<String> = self.held_python().into_iter().filter(|h| *h != hash).collect();
            let json = serde_json::to_string(&held).unwrap_or_default();
            self.save_value(opentern_core::transfer::PYTHON_HELD_KEY, &json);
        }
    }

    /// Starts a script that isn't on this chart, or that waited to be
    /// trusted there.
    fn start_held(&mut self, file: &str) {
        let waiting = self.scripts.iter().position(|r| r.file == file && r.runner.is_none());
        let old = waiting.map(|i| self.scripts.remove(i));
        let (restore, stand_in) = old.map_or((None, None), |r| (r.restore, r.uid));
        if waiting.is_none() && self.scripts.iter().any(|r| r.file == file) {
            return;
        }
        // Its stand-in on the chart is the new run's.
        let held = self.python_held(file);
        if let (Some(uid), true) = (stand_in, held) {
            self.chart.lift_study(uid);
        }
        let i = self.scripts.len();
        self.start_script(file, restore);
        if let (Some(run), Some(uid), false) = (self.scripts.get_mut(i), stand_in, held) {
            run.uid = Some(uid);
        }
    }

    /// Keeps saved scripts that have no real study yet with the chart, so
    /// a layout saved meanwhile still has them.
    fn note_starting(&mut self) {
        let runs = self.scripts.iter().filter_map(|r| Some((r.uid, r.restore.clone()?)));
        let starting = runs.map(|(uid, s)| SavedStudy {
            uid: uid.unwrap_or(s.uid),
            ..s
        });
        self.chart.starting = starting.collect();
    }

    fn start_script(&mut self, file: &str, restore: Option<SavedStudy>) -> bool {
        self.start_script_with(file, restore, true)
    }

    /// `ask`: a new one may ask for its inputs first.
    fn start_script_with(&mut self, file: &str, restore: Option<SavedStudy>, ask: bool) -> bool {
        let Some(lang) = Lang::of(file) else { return false };
        // Saved layouts name their scripts, and layouts can come from a file.
        if !opentern_core::transfer::stays_inside(file) {
            crate::diag::crumb("a saved script path leaves the scripts folder: not started");
            return false;
        }
        let confirm = ask && lang == Lang::Pine && restore.is_none();
        let held = self.python_held(file);
        if held {
            self.notify(
                crate::icons::ph::WARNING,
                nt!("Python script not started"),
                &msg!("{file} was imported. To run it, open it in the Editor and press Run."),
                None,
            );
        }
        let path = self.scripts_dir().join(file);
        let runner = match lang {
            Lang::Python if !held => {
                let ctx = self.egui_ctx.clone();
                Some(python::Runner::start(
                    path,
                    self.sdk_dir(),
                    std::sync::Arc::new(move || ctx.request_repaint()),
                ))
            }
            _ => None,
        };
        self.scripts.push(ScriptRun {
            lang,
            file: file.to_string(),
            runner,
            uid: None,
            restore,
            desc: None,
            signature: String::new(),
            error: held.then(|| nt!("Imported. Press Run in the Editor to start it.").to_string()),
            log: String::new(),
            sent_version: u64::MAX,
            sent_inputs: None,
            sent_links: 0,
            last_run: None,
            in_flight: false,
            output: None,
            kind: String::new(),
            props: serde_json::Value::Null,
            pine: None,
            compile_error: None,
            tell: false,
            mtime: None,
            env_key: String::new(),
            checked: None,
            out_seq: 0,
            sent_from: None,
            ran_from: None,
        });
        let i = self.scripts.len() - 1;
        if held && self.scripts[i].restore.is_some() {
            self.placeholder(i);
        }
        if lang.in_process() {
            if self.compile_on_chart(i, confirm) {
                return true;
            }
            // One that doesn't work isn't added: the Editor says why.
            let new = |r: &ScriptRun| r.uid.is_none() && r.restore.is_none();
            match self.scripts.get(i).and_then(|r| r.compile_error.clone()) {
                Some(e) if new(&self.scripts[i]) => {
                    self.scripts.remove(i);
                    self.editor.broken.insert(file.to_string(), e);
                }
                _ => {
                    self.editor.broken.remove(file);
                }
            }
        }
        false
    }

    /// Starts the scripts of a freshly loaded layout, and forgets scripts
    /// whose study was removed from the chart.
    pub(crate) fn sync_scripts(&mut self) {
        let pending = std::mem::take(&mut self.chart.pending_scripts);
        for s in pending {
            let file = s.id.split_once(':').map(|(_, f)| f.to_string()).unwrap_or_default();
            self.start_script(&file, Some(s));
        }
        // (Not asking: a dialog would open away from this chart.)
        for file in self.take_sent_scripts() {
            if Lang::of(&file) == Some(Lang::Python) {
                self.start_held(&file);
            } else if !self.scripts.iter().any(|r| r.file == file) {
                self.start_script_with(&file, None, false);
            }
        }
        let uids: Vec<u64> = self.chart.studies.iter().map(|s| s.uid).collect();
        self.scripts.retain(|r| r.uid.is_none_or(|u| uids.contains(&u)));
        self.note_starting();
    }

    /// Reads script results and starts new runs when the data or the
    /// inputs changed. Called every frame.
    pub(crate) fn poll_scripts(&mut self) {
        // (Its scripts start with it.)
        if self.chart.asleep {
            return;
        }
        self.sync_scripts();
        self.request_feeds();
        self.poll_footprints();
        self.publish_script_errors();
        let n = self.chart.bars.len();
        for i in 0..self.scripts.len() {
            if self.scripts[i].lang.in_process() {
                self.poll_pine(i);
                continue;
            }
            let events = self.scripts[i].runner.as_ref().map(|r| r.poll()).unwrap_or_default();
            for e in events {
                let run = &mut self.scripts[i];
                match e {
                    python::Event::Described(d) => {
                        run.error = None;
                        run.kind = d.kind.clone();
                        run.props = d.props.clone();
                        run.desc = Some(d);
                        // A reload: run again even if nothing else changed.
                        run.sent_version = u64::MAX;
                    }
                    python::Event::Output { meta, out, .. } => {
                        run.in_flight = false;
                        run.error = None;
                        run.kind = meta.kind.clone();
                        run.props = meta.props.clone();
                        let sig = signature(&meta, &out);
                        let file = run.file.clone();
                        let restore = run.restore.take();
                        let rebuild = run.uid.is_none() || sig != run.signature;
                        run.signature = sig;
                        run.desc = Some(meta.clone());
                        if rebuild {
                            let m = python_meta(&file, &meta, &out);
                            let inputs = match (&restore, run.uid) {
                                (Some(r), _) => r.inputs.clone(),
                                (None, Some(uid)) => self
                                    .chart
                                    .studies
                                    .iter()
                                    .find(|s| s.uid == uid)
                                    .map(|s| s.inst.inputs.clone())
                                    .unwrap_or_default(),
                                (None, None) => m.default_inputs(),
                            };
                            self.place_script(i, Instance::external(m, &inputs), restore);
                        }
                        let run = &mut self.scripts[i];
                        let output = Output {
                            plots: out
                                .plots
                                .iter()
                                .map(|p| p.values.iter().map(|v| v.unwrap_or(f64::NAN)).collect())
                                .collect(),
                            colors: out.plots.iter().map(|p| vec![0; p.values.len()]).collect(),
                            ..Default::default()
                        };
                        run.output = Some(out);
                        run.out_seq += 1;
                        run.ran_from = run.sent_from;
                        if let Some(uid) = run.uid
                            && let Some(s) = self.chart.study_mut(uid)
                        {
                            s.inst.set_output(output, n);
                            // Studies linked to its plots read the new values.
                            self.chart.refresh_readers(uid);
                        }
                    }
                    python::Event::Error(m) => {
                        run.in_flight = false;
                        run.error = Some(m);
                        // Picked in the Indicators dialog, and it never ran.
                        if std::mem::take(&mut run.tell) && run.uid.is_none() && run.restore.is_none() {
                            let file = run.file.clone();
                            self.show_broken(&file);
                        } else if run.uid.is_none() && run.restore.is_some() {
                            self.placeholder(i);
                        }
                    }
                    python::Event::Log(l) => {
                        run.log.push_str(&l);
                        keep_end(&mut run.log, 8000);
                    }
                }
            }
            // A new run when the data or the inputs changed: right away for
            // new history or settings, at most twice a second for ticks.
            // (The saved ones first: a stand-in has none.)
            let run = &self.scripts[i];
            let on_chart = |u| self.chart.studies.iter().find(|s| s.uid == u);
            let inputs = run.restore.as_ref().map(|r| r.inputs.clone());
            let inputs = inputs
                .or_else(|| Some(run.uid.and_then(on_chart)?.inst.inputs.clone()))
                .unwrap_or_default();
            // Lines it reads from other indicators: a change there (their
            // settings, their own new results) is a new run too.
            let lines = self.scripts[i]
                .uid
                .map(|u| self.chart.linked_lines(u))
                .unwrap_or_default();
            let print = fingerprint(&lines);
            let run = &mut self.scripts[i];
            let data_changed = run.sent_version != self.chart.data_version;
            let inputs_changed = run.sent_inputs.as_ref() != Some(&inputs) || run.sent_links != print;
            let soon = run.last_run.is_none_or(|t| t.elapsed() > Duration::from_millis(500));
            // (One whose history is still loading runs once it's in.)
            let waits = run
                .uid
                .is_some_and(|u| self.chart.studies.iter().any(|s| s.uid == u && s.waits));
            if n > 0 && !waits && run.desc.is_some() && (inputs_changed || (data_changed && soon && !run.in_flight)) {
                if let Some(r) = run.runner.as_mut() {
                    r.run(script_bars(&self.chart), inputs_json(&inputs), lines);
                }
                run.sent_links = print;
                run.sent_from = self.chart.bars.first().map(|b| b.time);
                run.sent_version = self.chart.data_version;
                run.sent_inputs = Some(inputs);
                run.last_run = Some(Instant::now());
                run.in_flight = true;
            } else if data_changed && !soon {
                self.egui_ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
    }

    /// Script errors, by chart study, for the legend.
    pub(crate) fn publish_script_errors(&mut self) {
        self.chart.study_errors = self
            .scripts
            .iter()
            .filter_map(|r| Some((r.uid?, r.error.clone()?)))
            .collect();
    }
}

/// Builds a non-Pine in-process strategy for another symbol (portfolio
/// runs). Python runs out of process, so it has none.
pub(crate) fn other_builder(
    lang: Lang,
    src: String,
    file: String,
    over: serde_json::Value,
) -> Option<crate::lab::Build> {
    match lang {
        Lang::Python | Lang::Pine => None,
        _ => {
            let host = crate::pine_host::inproc_lang(lang);
            Some(std::sync::Arc::new(
                move |s: &opentern_core::Symbol, extra: &serde_json::Value| {
                    let c =
                        opentern_script::inproc::compile(host.clone(), &src, &file, crate::pine_host::syminfo_of(s))
                            .map_err(|e| e.to_string())?;
                    let c = c.with_props(&opentern_engine::merge_json(&over, extra));
                    Ok((c.meta(), c.factory()))
                },
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_styles() {
        assert_eq!(parse_color("#2962FF"), Rgba::hex(0x2962FF));
        assert_eq!(parse_color("#11223344"), Rgba(0x11223344));
        assert_eq!(parse_color("red"), Rgba::hex(0xF23645));
        assert_eq!(plot_style("histogram"), PlotStyle::Histogram);
        assert_eq!(line_style("solid"), LineStyle::Solid);
    }
}

#[cfg(test)]
mod held_python_tests {
    use crate::drive::Driver;
    use opentern_core::transfer::{PYTHON_HELD_KEY, script_hash};

    fn running(d: &Driver, file: &str) -> bool {
        d.app.scripts.iter().any(|r| r.file == file && r.runner.is_some())
    }

    #[test]
    fn imported_python_waits_for_a_yes_and_no_path_gets_around_it() {
        let mut d = Driver::new("held-python");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let source = b"# from a file\n";
        std::fs::write(dir.join("evil.py"), source).unwrap();
        std::fs::write(dir.join("sub/copy.py"), source).unwrap();
        std::fs::write(dir.join("mine.py"), b"# my own\n").unwrap();
        d.app
            .store
            .set_value(PYTHON_HELD_KEY, &format!("[\"{}\"]", script_hash(source)))
            .unwrap();

        // Any way of reaching it, under any name: nothing starts.
        for file in ["evil.py", "sub/./copy.py", "sub/copy.py"] {
            d.app.add_script(file);
            assert!(!running(&d, file), "{file}");
        }
        assert!(d.app.scripts.iter().all(|r| r.error.is_some()));

        // A script the person wrote is untouched.
        d.app.add_script("mine.py");
        assert!(running(&d, "mine.py"));

        // Outside the folder is never started at all, even if not held.
        let outside = dir.parent().unwrap().join("outside.py");
        std::fs::write(&outside, b"# elsewhere\n").unwrap();
        for file in ["../outside.py".to_string(), outside.display().to_string()] {
            let before = d.app.scripts.len();
            d.app.add_script(&file);
            assert_eq!(d.app.scripts.len(), before, "{file}");
        }

        // Yes, once: it runs from here on.
        d.app.trust_python("evil.py");
        assert!(running(&d, "evil.py"));
        assert!(!d.app.python_held("evil.py"));
    }

    #[test]
    fn run_asks_before_trusting_an_imported_script() {
        let mut d = Driver::new("held-python-run");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let source = b"# from a file\n";
        std::fs::write(dir.join("evil.py"), source).unwrap();
        d.app
            .store
            .set_value(PYTHON_HELD_KEY, &format!("[\"{}\"]", script_hash(source)))
            .unwrap();
        d.app.open_in_editor("evil.py");
        d.app.run_script();
        assert!(!running(&d, "evil.py"), "the first press only asks");
        assert!(d.app.editor.status.contains("full access"), "{}", d.app.editor.status);
        d.app.run_script();
        assert!(running(&d, "evil.py"));
    }
}

#[cfg(test)]
mod bar_time_tests {
    use super::*;
    use opentern_core::{Bar, Timeframe};

    #[test]
    fn python_sees_when_daily_bars_open() {
        let mut d = crate::drive::Driver::new("python-bar-times");
        let c = &mut d.app.chart;
        c.symbol = opentern_core::starter_watchlist()
            .into_iter()
            .find(|s| s.id == "NASDAQ:AAPL")
            .unwrap();
        c.symbol.timezone = "America/New_York".into();
        let at = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let stamp = at("2024-01-02T00:00:00Z");
        c.bars = vec![Bar {
            time: stamp,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            quote_volume: None,
            volume: 1.0,
        }];
        c.tf = Timeframe::parse("1D").unwrap();
        assert_eq!(script_bars(c)[0].time, at("2024-01-02T14:30:00Z"));
        c.tf = Timeframe::parse("1h").unwrap();
        assert_eq!(script_bars(c)[0].time, stamp);
    }

    /// A long log is cut between characters, whatever they are.
    #[test]
    fn a_long_log_keeps_its_end() {
        let mut log = "é😀".repeat(3000);
        let end = log[log.len() - 7990..].to_string();
        keep_end(&mut log, 8000);
        assert!(log.len() <= 8000 && log.ends_with(&end));
        keep_end(&mut log, 9000);
        assert!(log.len() > 7990);
    }

    /// A renamed script stays on charts that aren't on screen: in another
    /// workspace's own windows, and where a smaller grid hides them.
    #[test]
    fn a_renamed_script_is_followed_on_charts_out_of_sight() {
        let mut d = crate::drive::Driver::new("script-move-hidden");
        d.app.save_layout_now();
        let json = d.app.store.layout_json(d.app.layout_id).unwrap().unwrap();
        let mut state = crate::multi::LayoutState::parse(&json).unwrap();
        let v = opentern_series::builtins::by_id("volume").unwrap();
        let mut chart = state.charts[0].clone();
        chart.studies = vec![SavedStudy {
            id: "pine:old.pine".into(),
            inputs: v.default_inputs(),
            look: crate::chart::StudyLook::defaults(v),
            visible: true,
            pane: 0,
            uid: 5,
            main: false,
            range: None,
        }];
        state.windows = vec![crate::multi::WindowState {
            chart: chart.clone(),
            rect: None,
            maximized: false,
            bars: Default::default(),
        }];
        d.app.new_workspace();
        d.app.ws.list[0].saved = Some(state);
        d.app.multi.dormant = vec![Some(chart)];
        d.app.follow_script_move("old.pine", "ideas/new.pine");
        let w = &d.app.ws.list[0].saved.as_ref().unwrap().windows[0];
        assert_eq!(w.chart.studies[0].id, "pine:ideas/new.pine");
        let c = d.app.multi.dormant[0].as_ref().unwrap();
        assert_eq!(c.studies[0].id, "pine:ideas/new.pine");
    }
}

#[cfg(test)]
mod waiting_tests {
    use crate::chart::{SavedStudy, StudyLook};
    use crate::drive::Driver;
    use opentern_core::transfer::{PYTHON_HELD_KEY, script_hash};
    use opentern_series::study::Value;

    fn saved(id: &str) -> SavedStudy {
        let mut inputs = opentern_series::study::Inputs::default();
        inputs.set("Length", Value::Int(42));
        let mut look = StudyLook::defaults(opentern_series::builtins::by_id("rsi").unwrap());
        look.precision = Some(5);
        SavedStudy {
            id: id.into(),
            inputs,
            look,
            visible: true,
            pane: 300,
            uid: 301,
            main: false,
            range: None,
        }
    }

    fn has(d: &Driver, id: &str) -> Vec<(Option<Value>, Option<u8>, u64, u64)> {
        let all = d.app.chart.saved_studies();
        let mine = all.iter().filter(|s| s.id == id);
        mine.map(|s| (s.inputs.values.get("Length").cloned(), s.look.precision, s.pane, s.uid))
            .collect()
    }

    /// A saved script that can't run yet (Python that waits for a yes, Pine
    /// that doesn't compile) stays in the layout as it was, inputs, look and
    /// place, and shows on the chart. It was gone with the next autosave.
    #[test]
    fn a_layout_keeps_scripts_that_cant_run() {
        let mut d = Driver::new("scripts-waiting");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let py = b"# from a file\n";
        std::fs::write(dir.join("held.py"), py).unwrap();
        std::fs::write(dir.join("bad.pine"), "//@version=6\nindicator(\"Bad\")\nplot(clo)\n").unwrap();
        let held = format!("[\"{}\"]", script_hash(py));
        d.app.store.set_value(PYTHON_HELD_KEY, &held).unwrap();
        let was = |id: &str| vec![(Some(Value::Int(42)), Some(5), 300, id.len() as u64)];
        for id in ["py:held.py", "pine:bad.pine"] {
            let mut s = saved(id);
            s.uid = id.len() as u64;
            d.app.chart.pending_scripts.push(s);
        }
        for _ in 0..5 {
            for id in ["py:held.py", "pine:bad.pine"] {
                assert_eq!(has(&d, id), was(id), "{id}");
            }
            d.frame(vec![]);
        }
        for id in ["py:held.py", "pine:bad.pine"] {
            assert!(
                d.app.chart.studies.iter().any(|s| s.meta().id == id),
                "{id} has its row"
            );
        }

        // Pine fixed: it's back as it was, in its pane.
        let good = "//@version=6\nindicator(\"Good\")\nn = input.int(14, \"Length\")\nplot(ta.rsi(close, n))\n";
        std::fs::write(dir.join("bad.pine"), good).unwrap();
        let i = d.app.scripts.iter().position(|r| r.file == "bad.pine").unwrap();
        d.app.compile_on_chart(i, false);
        d.frame(vec![]);
        let of = |d: &Driver| {
            let s = d
                .app
                .chart
                .studies
                .iter()
                .find(|s| s.meta().id == "pine:bad.pine")
                .unwrap();
            (
                s.pane,
                s.uid,
                s.look.precision,
                s.inst.inputs.values.values().next().cloned(),
            )
        };
        let n = "pine:bad.pine".len() as u64;
        assert_eq!((of(&d).0, of(&d).1, of(&d).2), (300, n, Some(5)));
        assert_eq!(has(&d, "pine:bad.pine").len(), 1);

        // Taken off the chart, a stand-in is gone for good.
        let uid = "py:held.py".len() as u64;
        d.app.chart.remove_study(uid);
        d.frame(vec![]);
        assert!(has(&d, "py:held.py").is_empty());
        assert!(d.app.scripts.iter().all(|r| r.file != "held.py"));
        assert_eq!(d.app.panics, 0);
    }

    /// Python that fails as a layout opens shows why in a row of its own,
    /// and once fixed takes its place, inputs and look back.
    #[test]
    fn python_that_fails_keeps_its_place() {
        if opentern_script::python::interpreter().is_none() {
            eprintln!("no Python; skipping");
            return;
        }
        let mut d = Driver::new("scripts-python-fails");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("r.py"), "this is not python\n").unwrap();
        d.app.chart.pending_scripts.push(saved("py:r.py"));
        d.wait(|a| a.scripts.iter().any(|r| r.error.is_some() && r.uid.is_some()));
        d.frame(vec![]);
        assert_eq!(has(&d, "py:r.py"), [(Some(Value::Int(42)), Some(5), 300, 301)]);
        let good = "from opentern import *\nindicator('R')\nn = input.int(14, 'Length')\n\
                    def compute(bars):\n    plot(ta.rsi(bars.close, n), 'RSI')\n";
        std::fs::write(dir.join("r.py"), good).unwrap();
        d.wait(|a| {
            let s = a.chart.studies.iter().find(|s| s.meta().id == "py:r.py");
            s.is_some_and(|s| {
                s.inst
                    .out
                    .plots
                    .first()
                    .is_some_and(|p| p.iter().any(|v| v.is_finite()))
            })
        });
        let s = d.app.chart.studies.iter().find(|s| s.meta().id == "py:r.py").unwrap();
        assert_eq!((s.uid, s.pane, s.look.precision), (301, 300, Some(5)));
        assert!(d.app.scripts.iter().all(|r| r.error.is_none()), "its error is gone");
        assert_eq!(d.app.scripts.len(), 1);
    }

    /// A template starts the scripts it has anew: the old run of one it
    /// uses again, under the same id, doesn't stay beside it.
    #[test]
    fn a_template_leaves_one_run_of_a_script() {
        let mut d = Driver::new("scripts-template");
        let dir = d.app.scripts_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pine"), "//@version=6\nindicator(\"A\")\nplot(close)\n").unwrap();
        d.app.add_script("a.pine");
        d.frame(vec![]);
        d.app
            .save_template(crate::dialogs::TemplateKind::Indicators, "T", false, None);
        d.app.apply_indicator_template("T");
        d.frame(vec![]);
        assert_eq!(d.app.scripts.len(), 1);
        assert_eq!(has(&d, "pine:a.pine").len(), 1);
    }
}
