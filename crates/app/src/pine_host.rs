//! Pine scripts on the chart. A script compiles (opentern-pine) into a
//! study like any built-in: the chart steps it bar by bar and recomputes
//! the forming bar on every tick. It recompiles when the file is saved
//! here or in another editor, and when the symbol changes (`syminfo.*`).

use crate::app::App;
use crate::chart::{SavedStudy, StudyLook};
use crate::i18n::{msg, nt};
use crate::scripting::Lang;
use opentern_core::AssetKind;
use opentern_pine::{Env, Kind, PineStudy};
use opentern_series::study::{Category, Format, Inputs, Instance, Meta, Placement};
use std::time::{Duration, Instant};

pub(crate) fn kind_name(k: AssetKind) -> &'static str {
    match k {
        AssetKind::Crypto => "crypto",
        AssetKind::Stock => "stock",
        AssetKind::Fund => "fund",
        AssetKind::Index => "index",
        AssetKind::Forex => "forex",
        // TradingView's syminfo.type for commodity futures.
        AssetKind::Futures | AssetKind::Commodity => "futures",
    }
}

/// A compiled script in one of the in-process languages.
enum Compiled {
    Pine(opentern_pine::Script),
    Other(Box<opentern_script::Compiled>),
}

impl Compiled {
    fn meta(&self) -> &'static Meta {
        match self {
            Compiled::Pine(s) => s.meta(),
            Compiled::Other(s) => s.meta(),
        }
    }

    fn kind(&self) -> Kind {
        match self {
            Compiled::Pine(s) => s.kind(),
            Compiled::Other(s) if s.is_strategy() => Kind::Strategy,
            Compiled::Other(_) => Kind::Indicator,
        }
    }

    fn strategy_props(&self) -> Option<&serde_json::Value> {
        match self {
            Compiled::Pine(s) => s.strategy_props(),
            Compiled::Other(s) => s.strategy_props(),
        }
    }

    fn with_props(&self, over: &serde_json::Value) -> Compiled {
        match self {
            Compiled::Pine(s) => Compiled::Pine(s.with_props(over)),
            Compiled::Other(s) => Compiled::Other(Box::new(s.with_props(over))),
        }
    }

    fn factory(&self) -> opentern_series::study::Factory {
        match self {
            Compiled::Pine(s) => s.factory(),
            Compiled::Other(s) => s.factory(),
        }
    }
}

/// The study id prefix for a script language.
pub(crate) fn lang_key(l: Lang) -> &'static str {
    match l {
        Lang::Pine => "pine",
        Lang::Python => "py",
        Lang::Luau => "luau",
        Lang::Js => "js",
        Lang::Ts => "ts",
        // Never run.
        Lang::Text => "txt",
        Lang::Markdown => "md",
        Lang::Csv => "csv",
        Lang::Image => "image",
    }
}

/// The host for an in-process language other than Pine.
pub(crate) fn inproc_lang(l: Lang) -> std::sync::Arc<dyn opentern_script::inproc::Lang> {
    match l {
        Lang::Js => std::sync::Arc::new(opentern_script::js::Js { ts: false }),
        Lang::Ts => std::sync::Arc::new(opentern_script::js::Js { ts: true }),
        _ => std::sync::Arc::new(opentern_script::luau::Luau),
    }
}

/// The quantity strategies on `s` round down to: its lot step, or the
/// usual one for its kind.
pub(crate) fn min_qty_of(s: &opentern_core::Symbol) -> f64 {
    env_of(s).mincontract()
}

/// `syminfo` for Luau and JavaScript scripts.
pub(crate) fn syminfo_of(s: &opentern_core::Symbol) -> opentern_script::SymInfo {
    opentern_script::SymInfo {
        tickerid: s.id.clone(),
        ticker: s.ticker().to_string(),
        description: s.description.clone(),
        mintick: if s.tick_size > 0.0 { s.tick_size } else { 0.01 },
        currency: s.currency.clone(),
        kind: kind_name(s.kind).into(),
        min_qty: s.min_qty,
        timezone: s.timezone.clone(),
    }
}

/// `syminfo.*` for `s`, without libraries.
pub(crate) fn env_of(s: &opentern_core::Symbol) -> Env {
    Env {
        tickerid: s.id.clone(),
        description: s.description.clone(),
        mintick: if s.tick_size > 0.0 { s.tick_size } else { 0.01 },
        currency: s.currency.clone(),
        kind: kind_name(s.kind).into(),
        min_qty: s.min_qty,
        timezone: s.timezone.clone(),
        libraries: Vec::new(),
        feeds: Default::default(),
        prints: Default::default(),
    }
}

/// The user's libraries in `dir` (see `opentern_pine::Env::libraries`):
/// those in `libraries/<Author>/<Name>-<version>.pine` by their import path,
/// even before their code compiles (but not while empty), and library
/// scripts anywhere else by their `library()` title.
pub(crate) fn libraries_in(dir: &std::path::Path) -> Vec<(String, String)> {
    let (files, _) = crate::scripting::scan_scripts(dir);
    let mut out: Vec<(String, String)> = files
        .into_iter()
        .filter(|f| f.ends_with(".pine"))
        .filter_map(|f| {
            let src = std::fs::read_to_string(dir.join(&f)).ok()?;
            match opentern_pine::libs::versioned_path(&f) {
                Some(path) => (!src.trim().is_empty()).then_some((path, src)),
                None => src
                    .contains("library(")
                    .then(|| opentern_pine::library_title(&src))
                    .flatten()
                    .map(|t| (t, src)),
            }
        })
        .collect();
    out.sort();
    out
}

/// Compiles a script in `dir` with no chart (alerts watched in the
/// background): its study with `inputs`, run as on `sym`. Python scripts
/// need the app (they run in a worker it owns). `feeds` is where its
/// requests find other symbols' bars.
pub(crate) fn instance_for_file(
    dir: &std::path::Path,
    file: &str,
    sym: &opentern_core::Symbol,
    inputs: &opentern_series::study::Inputs,
    feeds: &opentern_pine::Feeds,
) -> Result<Instance, String> {
    let lang = Lang::of(file).ok_or_else(|| msg!("{file} isn't a script"))?;
    if !lang.in_process() {
        return Err(nt!("Python scripts' alerts need Opentern open.").into());
    }
    if !opentern_core::transfer::stays_inside(file) {
        return Err(msg!("{file} isn't in the scripts folder"));
    }
    let src = crate::sources::script_source(dir, file).map_err(|e| msg!("Couldn't read {file}: {e}"))?;
    let compiled = match lang {
        Lang::Pine => {
            let env = Env {
                libraries: libraries_in(dir),
                feeds: feeds.clone(),
                ..env_of(sym)
            };
            opentern_pine::compile(&src, file, env)
                .map(Compiled::Pine)
                .map_err(|e| e.to_string())?
        }
        _ => opentern_script::inproc::compile(inproc_lang(lang), &src, file, syminfo_of(sym))
            .map(|c| Compiled::Other(Box::new(c)))
            .map_err(|e| e.to_string())?,
    };
    if compiled.kind() == Kind::Library {
        return Err(msg!("{file} is a library."));
    }
    Ok(Instance::with_factory(compiled.meta(), inputs, compiled.factory()))
}

impl App {
    pub(crate) fn pine_env(&self) -> Env {
        self.pine_env_for(&self.chart.symbol)
    }

    /// What `syminfo.*` says when the script runs on `s`.
    pub(crate) fn pine_env_for(&self, s: &opentern_core::Symbol) -> Env {
        Env {
            libraries: self.pine_libraries(),
            feeds: self.feeds.clone(),
            prints: self.prints.store.clone(),
            ..env_of(s)
        }
    }

    /// Library scripts in the scripts folder, by their `library()` title.
    fn pine_libraries(&self) -> Vec<(String, String)> {
        libraries_in(&self.scripts_dir())
    }

    fn env_key(env: &Env) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        env.libraries.hash(&mut h);
        format!(
            "{}|{}|{}|{}|{}|{:x}",
            env.tickerid,
            env.mintick,
            env.min_qty,
            env.currency,
            env.timezone,
            h.finish()
        )
    }

    /// Compiles script `i` and puts (or updates) its study on the chart.
    pub(crate) fn compile_pine(&mut self, i: usize) {
        self.compile_on_chart(i, false);
    }

    /// Returns true if this addition is waiting for input confirmation.
    pub(crate) fn compile_on_chart(&mut self, i: usize, confirm: bool) -> bool {
        let path = self.scripts_dir().join(&self.scripts[i].file);
        let env = self.pine_env();
        let read = crate::sources::script_source(&self.scripts_dir(), &self.scripts[i].file);
        let run = &mut self.scripts[i];
        run.mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        run.env_key = Self::env_key(&env);
        run.checked = Some(Instant::now());
        let src = match read {
            Ok(s) => s,
            Err(e) => {
                run.compile_error = Some(msg!("Couldn't read {}: {e}", run.file));
                run.error = run.compile_error.clone();
                return false;
            }
        };
        let lang = run.lang;
        let compiled = match lang {
            Lang::Pine => opentern_pine::compile(&src, &run.file, env)
                .map(Compiled::Pine)
                .map_err(|e| e.to_string()),
            _ => opentern_script::inproc::compile(inproc_lang(lang), &src, &run.file, syminfo_of(&self.chart.symbol))
                .map(|c| Compiled::Other(Box::new(c)))
                .map_err(|e| e.to_string()),
        };
        let run = &mut self.scripts[i];
        let script = match compiled {
            Ok(s) => s,
            Err(e) => {
                // Keep the last good version on the chart; show the error.
                run.compile_error = Some(e);
                run.error = run.compile_error.clone();
                // (A new one isn't added: `start_script`.)
                if run.uid.is_none() && run.restore.is_some() {
                    self.placeholder(i);
                }
                return false;
            }
        };
        run.compile_error = None;
        run.error = None;
        run.kind = match script.kind() {
            Kind::Strategy => "strategy",
            Kind::Indicator => "indicator",
            Kind::Library => "library",
        }
        .into();
        run.props = script.strategy_props().cloned().unwrap_or_default();
        let script = if script.kind() == Kind::Strategy {
            let file = run.file.clone();
            script.with_props(&self.strategy_overrides(&file))
        } else {
            script
        };
        let run = &mut self.scripts[i];
        if script.kind() == Kind::Library {
            run.compile_error = Some(nt!("This is a library: import it from another script.").into());
            run.error = run.compile_error.clone();
            return false;
        }
        if confirm
            && let Compiled::Pine(pine) = &script
            && pine.meta().inputs.iter().any(|spec| spec.presentation.confirm)
        {
            let run = self.scripts.remove(i);
            let dialog = Box::new(crate::dialogs::ConfirmInputs::new(run, pine.clone()));
            if let Some(dialog) = self
                .chart_ui
                .input_markers
                .start_confirm(dialog, pine.meta(), &self.chart.symbol.id)
            {
                self.modal = Some(crate::dialogs::Modal::ConfirmInputs(dialog));
            }
            return true;
        }
        self.attach_script(i, script, None);
        false
    }

    pub(crate) fn attach_confirmed_pine(
        &mut self,
        run: crate::scripting::ScriptRun,
        script: opentern_pine::Script,
        inputs: Inputs,
    ) {
        let i = self.scripts.len();
        let interactive = crate::chart::input_markers::has_markers(script.meta());
        self.scripts.push(run);
        self.attach_script(i, Compiled::Pine(script), Some(inputs));
        if interactive {
            self.chart_ui.input_markers.select(self.scripts[i].uid);
        }
    }

    fn attach_script(&mut self, i: usize, script: Compiled, confirmed: Option<Inputs>) {
        let run = &mut self.scripts[i];
        let meta = script.meta();
        let restore = run.restore.take();
        let inputs = match (&restore, run.uid) {
            (Some(r), _) => r.inputs.clone(),
            (None, Some(uid)) => self
                .chart
                .studies
                .iter()
                .find(|s| s.uid == uid)
                .map(|s| s.inst.inputs.clone())
                .unwrap_or_default(),
            (None, None) => confirmed.unwrap_or_else(|| meta.default_inputs()),
        };
        let inst = Instance::with_factory(meta, &inputs, script.factory());
        let run = &mut self.scripts[i];
        run.pine = match script {
            Compiled::Pine(p) => Some(p),
            Compiled::Other(_) => None,
        };
        self.place_script(i, inst, restore);
        self.after_pine_run(i);
    }

    /// Puts what script `i` came to on the chart: in the place of its last
    /// version, or where and as it was saved (`restore`).
    pub(crate) fn place_script(&mut self, i: usize, inst: Instance, restore: Option<SavedStudy>) {
        let meta = inst.meta;
        let was = self.scripts[i].uid;
        let now = was.and_then(|u| self.chart.studies.iter().find(|s| s.uid == u));
        let stays = now.is_some_and(|s| match &restore {
            // A saved script's stand-in is where the script was, but for one
            // whose pane isn't known.
            Some(r) => s.pane != 0 || r.main || meta.placement == Placement::Overlay,
            None => s.meta().placement == meta.placement,
        });
        if let (Some(uid), true) = (was, stays) {
            if let (Some(r), Some(s)) = (restore, self.chart.study_mut(uid)) {
                s.look = r.look;
                s.range = r.range;
            }
            self.chart.replace_instance(uid, inst);
            return;
        }
        // Overlay ↔ pane needs a new place (same id: links stay).
        let held = now.and_then(|s| s.range);
        if let Some(uid) = was {
            self.chart.lift_study(uid);
        }
        // A restored script takes back its saved id (links name it).
        let want = was.unwrap_or(restore.as_ref().map_or(0, |r| r.uid));
        let main = restore.as_ref().is_some_and(|r| r.main);
        let dates = restore.as_ref().map_or(held, |r| r.range);
        let (look, pane, visible) = match restore {
            Some(r) => (r.look, Some(r.pane), r.visible),
            None => (StudyLook::defaults(meta), None, true),
        };
        let uid = self.chart.add_instance_as(inst, look, pane, visible, want);
        if main {
            self.chart.set_pane(uid, 0);
        }
        if dates.is_some() {
            self.chart.restore_range(uid, dates);
        }
        self.scripts[i].uid = Some(uid);
    }

    /// A saved layout's script that doesn't compile still gets its legend
    /// row (named after its file) so its error shows on the chart; the real study
    /// replaces it once it compiles.
    pub(crate) fn placeholder(&mut self, i: usize) {
        let run = &self.scripts[i];
        let name = run
            .file
            .rsplit_once('.')
            .map(|(n, _)| n.to_string())
            .unwrap_or_else(|| run.file.clone());
        let meta: &'static Meta = Box::leak(Box::new(Meta {
            id: Box::leak(format!("{}:{}", lang_key(run.lang), run.file).into_boxed_str()),
            name: Box::leak(name.clone().into_boxed_str()),
            short: Box::leak(name.into_boxed_str()),
            category: Category::Oscillators,
            placement: Placement::Overlay,
            format: Format::Price,
            inputs: vec![],
            plots: vec![],
            hlines: vec![],
            fills: vec![],
            build: |_| Box::new(opentern_series::study::NullStudy),
        }));
        let (pane, visible) = match &run.restore {
            Some(r) => (Some(r.pane), r.visible),
            None => (None, true),
        };
        let inst = Instance::external(meta, &Default::default());
        let want = run.restore.as_ref().map_or(0, |r| r.uid);
        let uid = self
            .chart
            .add_instance_as(inst, StudyLook::defaults(meta), pane, visible, want);
        self.scripts[i].uid = Some(uid);
        // (Python's kind isn't known yet.)
        if let Some(r) = &self.scripts[i].restore {
            let range = r.range;
            if let Some(s) = self.chart.study_mut(uid) {
                s.range = range;
            }
        }
    }

    /// Every frame: recompile on outside edits (checked once a second) or a
    /// new symbol, and pick up runtime errors and logs.
    pub(crate) fn poll_pine(&mut self, i: usize) {
        let due = self.scripts[i]
            .checked
            .is_none_or(|t| t.elapsed() > Duration::from_secs(1));
        if due {
            self.scripts[i].checked = Some(Instant::now());
            let path = self.scripts_dir().join(&self.scripts[i].file);
            let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            let env_key = Self::env_key(&self.pine_env());
            let run = &self.scripts[i];
            if mtime != run.mtime || env_key != run.env_key {
                self.compile_pine(i);
                return;
            }
        }
        self.after_pine_run(i);
    }

    /// Runtime errors and `log.*` output from the study's latest state.
    fn after_pine_run(&mut self, i: usize) {
        let Some(uid) = self.scripts[i].uid else { return };
        // Its errors and logs stay as they were until its run is back.
        if self.chart.computing(uid) {
            return;
        }
        let Some(st) = self
            .chart
            .studies
            .iter()
            .find(|s| s.uid == uid)
            .and_then(|s| s.inst.latest_state())
        else {
            return;
        };
        let (error, logs) = if let Some(p) = st.downcast_ref::<PineStudy>() {
            (p.error().map(|e| e.to_string()), p.logs().join("\n"))
        } else if let Some(p) = st.downcast_ref::<opentern_script::ScriptStudy>() {
            (p.error().map(|e| e.to_string()), p.logs().join("\n"))
        } else {
            return;
        };
        // A script that panicked on its thread says so (its state is gone).
        let crashed = self
            .chart
            .crashed
            .contains_key(&uid)
            .then(|| nt!("Opentern hit an internal error running this script.").to_string());
        let run = &mut self.scripts[i];
        // A compile error wins (the last good version is what's running).
        run.error = run.compile_error.clone().or(crashed).or(error);
        if !logs.is_empty() {
            run.log = logs;
        }
    }
}
