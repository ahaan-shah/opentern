//! The app: owns the workspace, theme, updater, data hub, the chart and the
//! window arrangement, and runs each frame behind a crash shield.

use crate::chart::draw::{DrawStyle, Drawing, DrawingTemplate, Shows, Tool, Visibility};
use crate::chart::style::ChartStyle;
use crate::chart::ui::{Action, ChartUi};
use crate::chart::{Chart, StudyDefault, StudyLook, StudyTemplate};
use crate::dialogs::{Modal, TemplateKind};
use crate::i18n::{msg, nt, tr, trf};
use crate::shell::{Arrangement, Tab};
use crate::theme::{self, Theme, ThemeState};
use crate::tip::Tip;
use crate::updater::{Phase, Updater};
use opentern_core::{Settings, Store, Symbol, Timeframe};
use opentern_data::{Event, Hub, Request};
use opentern_series::Meta;
use opentern_series::study::{Inputs, LineStyle};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Settings key for the symbols picked in symbol search.
const RECENTS_KEY: &str = "recent_symbols";
/// The intervals new drawings show on, among the tools' default looks.
const DRAW_SHOWS: &str = "visible_on";
/// Symbol search's filter (kind, exchange, type), kept between runs.
const SEARCH_FILTER_KEY: &str = "search_filter";
/// How many recent symbols are kept.
const RECENTS_MAX: usize = 40;

/// The "+" menu by the price scale, open on chart `chart`.
#[derive(Clone, Debug)]
pub struct PriceMenu {
    pub chart: u64,
    pub price: f64,
    /// The price as the scale shows it.
    pub text: String,
    /// Where the menu's top-right corner goes.
    pub pos: egui::Pos2,
}

/// Store key: the app's chart look (Settings → Chart), which new
/// workspaces start with.
const NEW_CHART_LOOK: &str = "new_chart_look";
/// Store key: whether new charts show extended hours (Settings → Chart).
const NEW_CHART_EXT: &str = "new_chart_ext";

/// The app's chart look, set in Settings → Chart: new workspaces' charts
/// start with it. Before that page was ever changed, the chart template
/// starred in older versions, if any.
pub(crate) fn app_chart_look(store: &Store) -> Option<ChartStyle> {
    let json = store
        .value(NEW_CHART_LOOK)
        .filter(|j| !j.is_empty())
        .or_else(|| store.default_template("chart").map(|t| t.json.clone()))?;
    serde_json::from_str(&json).ok()
}

/// Whether new charts show extended hours (Settings → Chart).
pub(crate) fn app_chart_ext(store: &Store) -> bool {
    store.value(NEW_CHART_EXT).is_some_and(|v| v == "1")
}

pub struct App {
    pub store: Store,
    /// Every chart's timezone (`timezones.rs`).
    pub(crate) timezone: crate::chart::style::TimeZoneChoice,
    pub theme: ThemeState,
    pub updater: Updater,
    pub layout: Arrangement,
    /// The tab the bottom panel reopens on.
    pub last_tab: Tab,
    pub watchlists: Vec<crate::watchlists::Watchlist>,
    pub active_list: usize,
    /// Flagged symbols, in the order flagged (`watchlists::Flag`).
    pub flags: Vec<crate::watchlists::Flagged>,
    /// The colour's list open in the watchlist, if one is.
    pub flag_view: Option<crate::watchlists::Flag>,
    /// The colour a click on a row's flag sets.
    pub last_flag: crate::watchlists::Flag,
    /// A watchlist being filled from a file (`listimport`), and the file
    /// picker it waits on (the list's id).
    pub list_import: Option<crate::listimport::ListImport>,
    pub list_pick: Option<(i64, crossbeam_channel::Receiver<Option<std::path::PathBuf>>)>,
    /// Import → Paste: the list waits for Ctrl+V.
    pub list_paste: Option<crate::listimport::ListPaste>,
    pub import_seq: u64,
    /// Last price and previous close per symbol id.
    pub quotes: HashMap<String, (f64, f64)>,
    /// When each symbol's quote last arrived (`watchlists::stale_quote`).
    pub quote_at: HashMap<String, std::time::Instant>,
    /// The date ranges' calendar opens with the next frame (its shortcut).
    pub(crate) go_to_open: bool,
    /// Delisted pairs already announced this run (`pair_replaced`).
    pub replaced_told: std::collections::HashSet<String>,
    /// US stocks' pre-market or after-hours prices, per symbol id.
    pub extended: HashMap<String, opentern_data::yahoo::Ext>,
    /// The symbols whose prices are followed, and why (`follow.rs`).
    pub(crate) follow: crate::follow::Follow,
    /// What Hotlists and News fetched, for every window.
    pub(crate) lists: crate::side::Lists,
    /// Made-up data (`--demo`): each timeframe is its own path, so charts
    /// and quotes aren't synced.
    pub demo: bool,
    /// Held while the window is open: the background alert process steps
    /// down for it (`daemon.rs`). `None` in tests and a second window.
    pub(crate) app_lock: Option<std::fs::File>,
    pub hub: Hub,
    pub chart: Chart,
    pub chart_ui: ChartUi,
    pub modal: Option<Modal>,
    /// The named layout being worked on (autosaved).
    pub layout_id: i64,
    pub layout_name: String,
    /// The layout menu's Autosave (settings key `layout_autosave`): off,
    /// a layout changes only when Save layout is picked.
    pub(crate) layout_autosave: bool,
    /// The layout as it was when opened or last saved (`mark_clean`).
    pub(crate) layout_clean: Option<serde_json::Value>,
    pub study_menu: Option<(u64, egui::Pos2)>,
    pub compare_menu: Option<(usize, egui::Pos2)>,
    /// The menu from the "+" by the price scale.
    pub price_menu: Option<PriceMenu>,
    /// A right-clicked alert line's menu: (chart, alert, where).
    pub alert_menu: Option<(u64, i64, egui::Pos2)>,
    /// The workspaces above the top bar (`workspaces.rs`).
    pub ws: crate::workspaces::Workspaces,
    /// The desks, each with its own workspaces (`desk/`).
    pub desks: crate::desk::Desks,
    /// The chart's right-click menu: (chart, where, the price there).
    pub chart_menu: Option<(u64, egui::Pos2, Option<f64>)>,
    /// A right-clicked drawing's menu (`drawmenu.rs`).
    pub(crate) drawing_menu: Option<crate::drawmenu::DrawingMenu>,
    /// The drawings copied last, for any chart.
    pub(crate) clip: Option<crate::chart::clip::Clip>,
    pub(crate) paste_keys: crate::drawmenu::PasteKeys,
    /// The price scale's right-click menu: on which chart, where.
    pub scale_menu: Option<(u64, u64, egui::Pos2)>,
    /// The intervals menu from the legend's interval: on which chart, and
    /// the interval's rect it hangs under.
    pub interval_menu: Option<(u64, egui::Rect)>,
    /// The Settings page, when open (it takes the chart area).
    pub settings: Option<crate::settings::SettingsPage>,
    pub scripts: Vec<crate::scripting::ScriptRun>,
    /// Strategy runs and the Strategy Report's state.
    pub strategies: crate::strategy::Strategies,
    /// The paper trading account and its ticket.
    pub paper: crate::paper::Paper,
    /// Alerts, their log and toasts.
    pub alerts: crate::alerts::Alerts,
    pub editor: crate::editor::Editor,
    pub screener: crate::screener::Screener,
    pub seasonal: crate::seasonal::Seasonal,
    pub indices: crate::indices::Indices,
    /// The market overview's state (`overview.rs`).
    pub overview: crate::overview::Overview,
    pub lab: crate::lab::Lab,
    pub dom: crate::dom::Dom,
    /// Other series for Pine `request.security`, shared by every chart.
    pub feeds: opentern_pine::Feeds,
    /// Footprints for the charts and scripts that want them.
    pub prints: crate::footprint::Prints,
    pub feeds_state: crate::feeds::FeedState,
    pub notes: crate::notes::Notes,
    /// When the update pill was last pointed out (a click on
    /// the "Update available" card): it pulses for a few seconds.
    pub update_pulse: Option<std::time::Instant>,
    pub side: crate::side::Side,
    /// The Claude panel's chats and running Claude Code sessions.
    pub claude: crate::claude::Claude,
    /// The first-run welcome, while it shows (`onboarding.rs`).
    pub onboarding: Option<crate::onboarding::Onboarding>,
    /// macOS, where the workspace row sits in the titlebar: whether a press
    /// there moves the window (not on a pill or button; `workspace_bar`).
    pub(crate) titlebar_drag: bool,
    /// A text field had the keys at the end of the last frame. egui lets
    /// go of a field as Esc comes in, so this is how Esc is known to have
    /// left a field (and not to close Settings round it).
    pub(crate) typing_last: bool,
    /// Where the bottom panel's body is, while it's open (last frame's).
    pub(crate) panel_rect: Option<egui::Rect>,
    /// What the window was last told (`main::set_window_movable`).
    #[cfg(target_os = "macos")]
    titlebar_set: Option<bool>,
    /// Windows and Linux: the window has no system title bar, and the
    /// workspace row is ours (`titlebar.rs`); off on macOS and in tests.
    pub(crate) own_titlebar: bool,
    /// A snapshot waiting for the window's screenshot.
    pub(crate) snap: Option<crate::snapshot::Snap>,
    pub(crate) snap_read: crate::snapshot::Read,
    pub(crate) shot: Option<crate::snapshot::Shot>,
    /// The picture asked for is of the whole desk, charts or not.
    pub(crate) snap_desk: bool,
    /// Where the charts were drawn last frame (snapshots cut this out).
    pub(crate) grid_rect: egui::Rect,
    /// For screenshots: a menu to open at launch (`OPENTERN_STILL=menu:<name>`).
    pub(crate) still_menu: Option<String>,
    /// Where a still's pointer rests, whatever the real one does.
    still_hover: Option<egui::Pos2>,
    /// `OPENTERN_STILL=measure`: show a measure once bars are in.
    still_measure: bool,
    /// `agent-draw`: the agent's cursor drawing sample markup.
    still_agent: bool,
    /// `agent-use:<screener|columns|lab|report|indices|overview|charts|panel|side|paint|settings|hide|bars|theme|flags|alert|replay|remove>`: the agent
    /// using that part of the app.
    still_use: Option<String>,
    /// `agent-type`: a made-up agent writing a script, then editing it:
    /// how far it's got (bytes of the call's JSON sent, per step).
    pub(crate) still_type: Option<(usize, usize)>,
    /// `OPENTERN_STILL=alert:move|list|intervals`, `complete`, `debug`: the
    /// alert dialog on a change in % (on a watchlist, or a study on two
    /// intervals), the editor's completions,
    /// the Debug tab; once bars are in.
    still_feature: Option<String>,
    /// `OPENTERN_STILL=watch-drag` (`:bar`): a watchlist row shown held
    /// over the list (the workspace row), for screenshots.
    pub(crate) still_watch_drag: Option<bool>,
    /// `OPENTERN_STILL=text` (or `text:select|several|panel`): sample
    /// drawings with text; `alert-lines`: two price alerts as lines.
    still_text: Option<String>,
    /// `OPENTERN_STILL=drawings:<lines|fork|patterns|notes>[:select]`: the
    /// newer drawing tools on the bars (the last one selected).
    still_drawings: Option<String>,
    still_alert_lines: bool,
    /// `alerts`: two price alerts, as tags on the price scale.
    /// `OPENTERN_STILL=dates:<range>[:menu|:pick]`: the strategy's dates.
    pub(crate) still_dates: Option<String>,
    still_alerts: bool,
    /// `select:<id>`: that study selected once it's on the chart (its
    /// time and price inputs show as markers).
    still_select: Option<String>,
    /// `alert-lines:menu`: the first alert line's menu, once the lines show.
    still_alert_menu: bool,
    /// `chart-menu`: the chart's right-click menu, once bars are in.
    still_chart_menu: bool,
    /// `scale-menu`: the price scale's right-click menu.
    still_scale_menu: Option<bool>,
    still_paper: bool,
    /// `legend-interval`: the legend's intervals menu, once bars are in.
    still_legend_interval: bool,
    /// `workspaces`: three more workspaces in the row (one renamed).
    still_workspaces: Option<String>,
    /// `OPENTERN_STILL=fib` (or `fib:levels`): a selected Fib retracement
    /// (with its Levels panel open) once bars are in.
    still_fib: Option<bool>,
    /// `position`, `position:sizing` or `rect`: one selected drawing of that
    /// kind (with the sizing panel open).
    still_tool: Option<(Tool, bool)>,
    /// `drawing-menu[:inside]`, `chart-menu:paste` and `paste:<symbol>`:
    /// what's done with the still's drawing (`drawmenu.rs`).
    pub(crate) still_clip: Option<String>,
    /// `OPENTERN_STILL=rect:under`: a horizontal line behind that rectangle.
    still_under: bool,
    /// For screenshots: lines on the chart, three of them a group,
    /// picked, with the Object tree open (`groups`).
    still_groups: bool,
    /// For screenshots: the still's drawing as if being dragged.
    still_drag: bool,
    /// `OPENTERN_STILL=price-menu`: the "+" menu by the price scale.
    still_price_menu: bool,
    /// `OPENTERN_STILL=replay:play`: start a replay once bars are in.
    still_replay: bool,
    /// Two charts of one symbol, 5m and 1h, in a replay: together or not.
    still_replays: Option<bool>,
    /// Screenshots: the theme a switch stops halfway to (`theme-fade:`, or
    /// goes all the way with `:play` after it).
    still_fade: Option<String>,
    /// `OPENTERN_STILL=colors[:custom]`: the colour picker on its own.
    still_colors: Option<(bool, opentern_series::Rgba)>,
    /// `OPENTERN_STILL=claude:<message>`: send it once bars are in.
    still_claude: Option<String>,
    /// The favourite drawings toolbar's state between frames.
    pub(crate) favbar: crate::favbar::FavBar,
    /// The keyboard shortcuts in use (Settings → Keyboard shortcuts).
    pub(crate) keys: crate::keys::Keymap,
    pub egui_ctx: egui::Context,
    pub logos: crate::logos::Logos,
    /// Folders picked in Settings → General (`None` = inside the
    /// workspace), read once so frames never ask the database.
    pub(crate) folders: crate::settings::Folders,
    /// The routine backup to a folder (Settings → Export and import).
    pub(crate) backup: crate::backup::Routine,
    /// Watches the scripts folder for a first Python script (the one-time
    /// notice); `None` once it has shown on this computer, or in headless,
    /// still and test runs.
    pub(crate) python_notice: Option<crate::pywatch::PyWatch>,
    /// Past versions of the Editor's files (`editor/past.rs`).
    pub(crate) past: Option<crate::editor::past::Past>,
    /// Nearby devices: the receiving side and its popup (`nearby.rs`).
    pub(crate) nearby: crate::nearby::Nearby,
    /// Work on the keychain, and which keys are in it (`keychain.rs`).
    pub(crate) keychain: crate::keychain::Keychain,
    /// Which proxy isn't answering, as last shown (`proxywatch`).
    pub(crate) proxy_down: Option<crate::proxywatch::Down>,
    /// Per-tool default drawing styles ("Save as default" on the drawing bar).
    pub(crate) draw_styles: HashMap<Tool, DrawStyle>,
    /// Those that changed and aren't saved yet, and when.
    styles_unsaved: HashMap<Tool, Instant>,
    /// Settings → Drawings: after each drawing, back to the cursor (else
    /// the tool stays picked until another is, or Esc).
    pub(crate) back_to_cursor: bool,
    /// A layout's charts replay together (`chart/replay_sync.rs`).
    pub(crate) replay_sync: bool,
    pub(crate) replay_seq: u64,
    /// Settings → Drawings: the intervals new drawings show on.
    pub(crate) draw_shows: Shows,
    /// Settings → General → "Agent animations": the agent's cursor draws
    /// on the chart, works the panels and types in the Script Editor.
    pub(crate) agent_anim: bool,
    /// The agent's cursor over the panels (`claude/cursor.rs`).
    pub(crate) cursor: crate::claude::cursor::Cursor,
    /// The agent typing a script into the editor (`claude/typing.rs`).
    pub(crate) typing: crate::claude::typing::State,
    /// The open layout's drawings by symbol, as last taken from its charts
    /// (`drawings_now` adds what's on them since).
    pub(crate) layout_drawings: std::collections::BTreeMap<String, Vec<Drawing>>,
    /// The other charts of a multi-chart layout (`None` at the active
    /// chart's place; see `multi.rs`).
    pub slots: Vec<Option<crate::multi::Slot>>,
    pub active: usize,
    pub multi: crate::multi::Multi,
    pub(crate) drawings_saved: u64,
    pub(crate) last_style_edit: Option<(u64, Instant)>,
    pub(crate) search_seq: u64,
    /// Symbols picked in symbol search, newest first (read when the
    /// dialog first needs them; settings key `recent_symbols`).
    recents: Option<Vec<Symbol>>,
    pub(crate) saved: u64,
    /// The layout as last written (id, name, JSON): new prices and
    /// script results mark the charts changed but rarely the layout, so an
    /// identical one isn't written again.
    pub(crate) saved_layout: (i64, String, String),
    /// Saves that failed, tried again (`saving.rs`).
    pub(crate) saves: crate::saving::Saving,
    /// Whether someone starred their own intervals (`intervals_set`), read
    /// once: the top bar asks every frame.
    intervals_set: std::cell::Cell<Option<bool>>,
    pub(crate) last_save: Instant,
    last_frame: Option<Instant>,
    pub(crate) panics: u32,
}

/// Maximum frames per second while something is animating.
const FRAME_CAP: f32 = 144.0;

/// How long streamed updates (prices, order books, an agent's reply) wait
/// for their redraw: ~30 a second however fast they arrive. Each one
/// is kept and seen by the app's logic; only the frames they ask for merge.
pub(crate) const STREAM_FRAME: Duration = Duration::from_millis(33);

/// Asks for a frame in `STREAM_FRAME`, from any thread: what woke the app
/// is drawn by then, with whatever else came meanwhile. The earliest ask
/// stands, so a steady stream never puts it off, and one that comes while a
/// frame is being drawn gets the next.
pub(crate) fn stream_frame(ctx: &egui::Context) {
    // egui takes its guess at a frame's length (always 1/60 s with eframe)
    // off every wait: it's put back, or updates redraw at twice the pace.
    const GUESS: Duration = Duration::from_nanos(16_666_667);
    // The main window by name: from another thread, "the current one" is
    // whichever is being drawn at that moment, and only the main one's
    // frame reads what came in (it draws the others too).
    ctx.request_repaint_after_for(STREAM_FRAME + GUESS, egui::ViewportId::ROOT);
}

/// Intervals shown in the top bar until someone stars their own.
pub const DEFAULT_INTERVALS: [&str; 6] = ["1m", "5m", "15m", "1h", "4h", "1D"];

/// Set once someone stars or unstars an interval: from then on an empty
/// list means none starred, not the defaults.
const INTERVALS_SET: &str = "intervals_set";
/// The intervals typed into the intervals menu, which keep a row there.
const OWN_INTERVALS: &str = "interval_own";

/// The favourites kind for bars styles starred into the top bar.
pub const BARS_STYLE_FAVS: &str = "bars_style";

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, store: Store, demo: bool) -> App {
        let layout: Arrangement = cc
            .storage
            .and_then(|s| eframe::get_value(s, "layout"))
            .unwrap_or_default();
        // Before the alerts load: a background process watching them
        // hands over first.
        let lock = crate::instance::take_lock().or_else(|| crate::daemon::take_app_lock(store.dir()));
        let mut app = App::with_context(&cc.egui_ctx, layout, store, demo);
        app.app_lock = lock;
        app
    }

    /// Builds the app against any egui context (the real window, or a
    /// headless one in tests).
    pub(crate) fn with_context(ctx: &egui::Context, layout: Arrangement, mut store: Store, demo: bool) -> App {
        crate::favbar::seed_favorites(&mut store);
        // Before anything saved is read, or written over.
        let aside = crate::kept::at_launch(&mut store);
        let keys = crate::keys::Keymap::load(&store);
        crate::i18n::set(crate::i18n::Lang::saved(&store));
        theme::install_fonts(ctx, &store.settings().font);
        // The computer's fonts as fallbacks, found in the background (not in
        // tests and drills: their text stays the same everywhere).
        if !headless() {
            let wake = ctx.clone();
            crate::sysfonts::start(move || wake.request_repaint());
        }
        crate::popups::install(ctx);
        crate::emoji::install(ctx);
        let theme = ThemeState::new(ctx, &store.settings().theme);
        // The proxy before anything connects (its password, if any, comes
        // from the keychain with the keys).
        crate::dialogs::proxy::apply_saved(&store);
        let wake_ctx = ctx.clone();
        let hub = Hub::start(
            store.dir().join("cache"),
            demo,
            // Streamed data: at most ~30 frames a second (see `STREAM_FRAME`).
            std::sync::Arc::new(move || stream_frame(&wake_ctx)),
        );
        let folders = crate::settings::Folders::load(&store);
        let backup = crate::backup::Routine::load(&store);
        let mut logos = crate::logos::Logos::new(
            store.dir().join("logos"),
            store.value("symbol_logos").as_deref() != Some("off"),
            demo,
        );
        // The layout last worked on, else the most recent one.
        let current = store
            .value("layout_id")
            .and_then(|v| v.parse::<i64>().ok())
            .and_then(|id| store.layouts().iter().find(|l| l.id == id).cloned())
            .or_else(|| store.layouts().first().cloned());
        let (layout_id, layout_name) = current
            .as_ref()
            .map(|l| (l.id, l.name.clone()))
            .unwrap_or((1, tr("Main").to_string()));
        let fresh = current
            .and_then(|l| store.layout_json(l.id).ok().flatten())
            .and_then(|j| crate::workspaces::LayoutSet::parse(&j))
            .is_none();
        let chart = {
            // A brand-new workspace: Bitcoin hourly with volume, in the
            // app's chart look (Settings → Chart).
            let btc = opentern_core::starter_watchlist().remove(0);
            let mut c = Chart::new(1, btc, Timeframe::parse("1h").expect("valid"));
            if let Some(s) = app_chart_look(&store) {
                c.style = s;
                c.apply_timezone();
            }
            c.ext = app_chart_ext(&store);
            if let Some(v) = opentern_series::builtins::by_id("volume") {
                c.add_study(v, &v.default_inputs(), StudyLook::defaults(v), None);
            }
            c
        };
        let (watchlists, active_list) = App::load_watchlists(&store);
        let flags = App::load_flags(&store);
        let paper = crate::paper::Paper::load(&store);
        let alerts = crate::alerts::Alerts::load(
            &store,
            folders.scripts.clone().unwrap_or_else(|| store.dir().join("scripts")),
        );
        // Before any chart opens: a saved chart may be on a custom index.
        let indices = crate::indices::Indices::load(&store);
        logos.marks = indices.looks();
        let overview = crate::overview::Overview::load(&store);
        crate::format::load_numbers(store.value(crate::format::NUMBERS_KEY).as_deref());
        let mut desks = crate::desk::Desks::load(&store);
        desks.unreadable = aside.desks;
        let mut app = App {
            timezone: app_chart_look(&store).unwrap_or_default().timezone,
            store,
            theme,
            app_lock: None,
            updater: Updater::default(),
            last_tab: layout.tab.unwrap_or(Tab::Editor),
            layout,
            watchlists,
            active_list,
            flags,
            flag_view: None,
            last_flag: Default::default(),
            list_import: None,
            list_pick: None,
            list_paste: None,
            import_seq: 0,
            quotes: HashMap::new(),
            quote_at: HashMap::new(),
            go_to_open: false,
            replaced_told: Default::default(),
            extended: HashMap::new(),
            follow: Default::default(),
            lists: Default::default(),
            demo,
            hub,
            saved: u64::MAX,
            saved_layout: Default::default(),
            saves: Default::default(),
            intervals_set: Default::default(),
            chart,
            chart_ui: ChartUi::default(),
            modal: None,
            layout_id,
            layout_name,
            study_menu: None,
            compare_menu: None,
            price_menu: None,
            alert_menu: None,
            chart_menu: None,
            drawing_menu: None,
            clip: None,
            paste_keys: Default::default(),
            scale_menu: None,
            interval_menu: None,
            ws: Default::default(),
            desks,
            settings: None,
            scripts: Vec::new(),
            strategies: Default::default(),
            paper,
            alerts,
            editor: Default::default(),
            screener: Default::default(),
            seasonal: Default::default(),
            indices,
            overview,
            lab: Default::default(),
            dom: Default::default(),
            feeds: Default::default(),
            prints: Default::default(),
            feeds_state: Default::default(),
            notes: Default::default(),
            update_pulse: None,
            side: Default::default(),
            claude: Default::default(),
            onboarding: None,
            titlebar_drag: true,
            typing_last: false,
            panel_rect: None,
            #[cfg(target_os = "macos")]
            titlebar_set: None,
            own_titlebar: !headless() && !crate::titlebar::system_wanted(),
            snap: None,
            snap_read: Default::default(),
            shot: None,
            snap_desk: false,
            grid_rect: egui::Rect::NOTHING,
            still_menu: None,
            still_hover: None,
            still_measure: false,
            still_agent: false,
            still_use: None,
            still_type: None,
            still_feature: None,
            still_watch_drag: None,
            still_text: None,
            still_drawings: None,
            still_alert_lines: false,
            still_dates: None,
            still_alerts: false,
            still_select: None,
            still_alert_menu: false,
            still_chart_menu: false,
            still_scale_menu: None,
            still_paper: false,
            still_legend_interval: false,
            still_workspaces: None,
            still_fib: None,
            still_tool: None,
            still_clip: None,
            still_under: false,
            still_groups: false,
            still_drag: false,
            still_price_menu: false,
            still_replay: false,
            still_replays: None,
            still_fade: None,
            still_colors: None,
            still_claude: None,
            favbar: Default::default(),
            keys,
            logos,
            backup,
            folders,
            python_notice: None,
            past: None,
            nearby: Default::default(),
            keychain: Default::default(),
            proxy_down: None,
            egui_ctx: ctx.clone(),
            draw_styles: HashMap::new(),
            styles_unsaved: HashMap::new(),
            back_to_cursor: false,
            replay_sync: true,
            replay_seq: 0,
            draw_shows: Default::default(),
            agent_anim: true,
            cursor: Default::default(),
            typing: Default::default(),
            layout_drawings: Default::default(),
            layout_autosave: true,
            layout_clean: None,
            slots: vec![None],
            active: 0,
            multi: Default::default(),
            drawings_saved: 0,
            last_style_edit: None,
            search_seq: 0,
            recents: None,
            last_save: Instant::now(),
            last_frame: None,
            panics: 0,
        };
        app.back_to_cursor = app.store.value(crate::settings::AFTER_DRAWING).as_deref() == Some("cursor");
        app.read_replay_sync();
        app.agent_anim = app.store.value(crate::settings::AGENT_ANIM).as_deref() != Some("off");
        app.read_editor_settings();
        app.layout_autosave = app.store.value(crate::layouts::AUTOSAVE).as_deref() != Some("off");
        for t in app.store.templates("drawing") {
            if t.name == DRAW_SHOWS {
                app.draw_shows = serde_json::from_str(&t.json).unwrap_or_default();
            }
            if let (Some(tool), Ok(style)) = (
                crate::chart::draw::Group::ALL
                    .iter()
                    .flat_map(|g| g.tools())
                    .find(|x| x.key() == t.name),
                serde_json::from_str::<DrawStyle>(&t.json),
            ) {
                app.draw_styles.insert(*tool, style);
            }
        }
        app.send_credentials(false);
        // The row of workspaces, each with its layout; from before, the
        // last layout's workspaces become layouts of their own.
        let rows = match app
            .store
            .value(&app.desks.rows_key())
            .and_then(|j| serde_json::from_str::<crate::workspaces::Rows>(&j).ok())
        {
            Some(r) => Some(r),
            None => crate::workspaces::migrate(&mut app.store, app.layout_id),
        };
        let imported = app.store.value(opentern_core::transfer::RESULT_KEY).is_some()
            && app.desk_tree().is_none()
            && !app.desks.has_layout(app.layout_id)
            && app
                .store
                .value("layout_id")
                .is_some_and(|v| v == app.layout_id.to_string());
        let rows = rows.map(|r| {
            if imported {
                App::with_layout(r, app.layout_id)
            } else {
                r
            }
        });
        let in_row = |r: &crate::workspaces::Rows| r.list.iter().any(|w| w.layout == app.layout_id);
        let said = rows.as_ref().is_some_and(in_row);
        if !rows.is_some_and(|r| app.install_rows(r)) {
            app.layout_drawings = app.legacy_drawings();
            app.load_drawings();
            app.open_chart();
            // The layout there is can't be read: what's done now mustn't be
            // saved over it.
            if fresh && app.store.layouts().iter().any(|l| l.id == app.layout_id) {
                if !said {
                    let name = app.layout_name.clone();
                    app.unreadable_layout(&name);
                }
                app.layout_id = crate::workspaces::UNTITLED;
                app.layout_name = tr("Untitled").to_string();
            }
        }
        // The first layout is in the store from the start, so a layout made
        // for a new workspace never takes its id.
        if !app.store.layouts().iter().any(|l| l.id == app.layout_id) {
            app.save_layout_now();
        }
        app.one_timezone();
        app.mark_clean();
        if fresh {
            app.saved = app.layout_version();
        }
        if app.desks.unreadable {
            crate::diag::crumb("the saved desks can't be read");
            app.notify(
                crate::icons::ph::WARNING,
                nt!("Couldn't open your desks"),
                nt!("They're damaged, or saved by a newer Opentern."),
                None,
            );
        }
        if aside.other {
            app.notify(
                crate::icons::ph::WARNING,
                nt!("Some of your saved data couldn't be read"),
                nt!("It's damaged, or saved by a newer Opentern. A copy is kept."),
                None,
            );
        }
        app.onboarding = crate::onboarding::wanted(&mut app.store, fresh);
        app.python_notice = crate::pywatch::PyWatch::at_launch(app.scripts_dir(), &app.egui_ctx);
        crate::proxywatch::start(&app.egui_ctx);
        crate::chart::jobs::set_waker(&app.egui_ctx);
        // After an update: what changed (a new workspace has onboarding instead).
        if let Some(c) = crate::whatsnew::at_launch(&mut app.store, demo)
            && app.onboarding.is_none()
        {
            app.modal = Some(Modal::WhatsNew(Box::new(c)));
        }
        app.restore_desk_windows();
        app.alerts_fired_away();
        app.import_outcome();
        if let Ok(v) = std::env::var("OPENTERN_STILL") {
            // `light`, or `theme:<name>` (e.g. theme:Tokyo Night) for screenshots.
            let name = v.split(',').find_map(|p| match p {
                "light" => Some("Tern Light"),
                p => p.strip_prefix("theme:"),
            });
            if let Some(name) = name {
                app.theme = crate::theme::ThemeState::new(ctx, name);
            }
        }
        app.still();
        app
    }

    /// For screenshots: `OPENTERN_STILL=indicators|symbol|chart-settings|
    /// study:<id>|save-template` opens that dialog at launch;
    /// `script:<file>` puts a workspace script on the chart, `add:<id>` a
    /// built-in.
    fn still(&mut self) {
        if let Ok(what) = std::env::var("OPENTERN_STILL") {
            self.open_still(&what);
        }
    }

    pub(crate) fn open_still(&mut self, what: &str) {
        // Several at once: "script:x.pine,tab:report".
        let mut rest = Vec::new();
        for part in what.split(',') {
            if part == "colors" || part == "colors:custom" {
                self.still_colors = Some((part.ends_with("custom"), opentern_series::Rgba(0x2FD48A99)));
            } else if let Some(file) = part.strip_prefix("script:") {
                self.add_script(file);
            } else if let Some(d) = part.strip_prefix("desk:") {
                self.desk_still(d);
            } else if let Some(id) = part.strip_prefix("add:") {
                if let Some(m) = opentern_series::builtins::by_id(id) {
                    self.add_study(m);
                }
            } else if let Some(id) = part.strip_prefix("move:") {
                // An indicator added before it moved (Move to): off the
                // price chart into a new pane, or out of its pane onto it.
                let found = self
                    .chart
                    .studies
                    .iter()
                    .find(|s| s.meta().id == id)
                    .map(|s| (s.uid, s.pane));
                if let Some((uid, pane)) = found {
                    let to = if pane == 0 {
                        crate::chart::MoveTo::NewBelow
                    } else {
                        crate::chart::MoveTo::Above
                    };
                    self.chart.move_study(uid, to);
                }
            } else if let Some(id) = part.strip_prefix("study-menu:") {
                // An indicator's ⋯ menu, open.
                if let Some(uid) = self.chart.studies.iter().find(|s| s.meta().id == id).map(|s| s.uid) {
                    self.study_menu = Some((uid, egui::pos2(260.0, 120.0)));
                }
            } else if let Some(id) = part.strip_prefix("hide:") {
                // An indicator added before it, hidden (its pane folds).
                for s in self.chart.studies.iter_mut().filter(|s| s.meta().id == id) {
                    s.visible = false;
                }
            } else if part == "grid-mix" {
                // Four charts, each its own market and interval.
                self.set_grid(crate::multi::Grid::Four);
                let starter = opentern_core::starter_watchlist();
                for (i, ticker, tf) in [(1, "ETHUSDT", "4h"), (2, "SPY", "1D"), (3, "NIFTY", "1D")] {
                    let Some(sym) = starter.iter().find(|s| s.ticker() == ticker).cloned() else {
                        continue;
                    };
                    self.activate(i);
                    self.open_symbol(sym);
                    if let Some(tf) = Timeframe::parse(tf) {
                        self.set_interval(tf);
                    }
                }
                self.activate(0);
            } else if let Some(g) = part.strip_prefix("grid:") {
                if let Some(g) = crate::multi::Grid::ALL
                    .into_iter()
                    .find(|x| format!("{x:?}").eq_ignore_ascii_case(g))
                {
                    self.set_grid(g);
                }
            } else if let Some(rest) = part.strip_prefix("compare:") {
                // `compare:ETHUSDT`, or `compare:ETHUSDT:scale` / `:pane`.
                use crate::chart::CompareMode as M;
                let (sym, mode) = match rest.split_once(':') {
                    Some((s, "scale")) => (s, M::Scale),
                    Some((s, "pane")) => (s, M::Pane),
                    _ => (rest, M::Percent),
                };
                let found = opentern_core::starter_watchlist()
                    .into_iter()
                    .find(|s| s.ticker().eq_ignore_ascii_case(sym));
                if let Some(s) = found {
                    self.add_compare(s, mode);
                }
            } else if let Some(id) = part.strip_prefix("symbol:") {
                // `symbol:NSE:INFY`: a listed symbol by id (starter, indices,
                // commodities), else a bare one (a crypto pair on a crypto
                // exchange, a stock elsewhere).
                let crypto = matches!(
                    id.split(':').next(),
                    Some("BINANCE" | "BYBIT" | "OKX" | "COINBASE" | "KRAKEN" | "BITFINEX" | "GEMINI" | "HYPERLIQUID")
                );
                let s = opentern_core::starter_watchlist()
                    .into_iter()
                    .chain(opentern_core::indices())
                    .chain(opentern_core::commodities())
                    .chain(opentern_core::spot_commodities())
                    .chain(opentern_core::futures())
                    .chain(opentern_core::b3::symbols())
                    .find(|s| s.id == id)
                    .or_else(|| opentern_core::oi_perp(id).map(|_| Symbol::bare(id)))
                    .unwrap_or_else(|| Symbol {
                        kind: if crypto {
                            opentern_core::AssetKind::Crypto
                        } else {
                            opentern_core::AssetKind::Stock
                        },
                        description: String::new(),
                        timezone: match id.split(':').next() {
                            Some("NSE" | "BSE") => "Asia/Kolkata".into(),
                            Some(opentern_core::b3::EXCHANGE) => opentern_core::b3::TIMEZONE.into(),
                            _ if crypto => "UTC".into(),
                            _ => "America/New_York".into(),
                        },
                        ..Symbol::bare(id)
                    });
                self.open_symbol(s);
            } else if let Some(tf) = part.strip_prefix("tf:").and_then(Timeframe::parse) {
                self.set_interval(tf);
            } else if part == "ext" {
                if !self.chart.ext {
                    self.toggle_ext();
                }
            } else if part == "claude-chats" || part == "claude-new" {
                self.claude_load();
                self.layout.widget = Some(crate::shell::Widget::Claude);
                if part == "claude-new" {
                    self.claude_new_chat();
                } else {
                    self.claude.view = crate::claude::View::Chats;
                }
            } else if let Some(f) = part.strip_prefix("claude-attach:") {
                self.layout.widget = Some(crate::shell::Widget::Claude);
                self.claude.attached.push(f.to_string());
            } else if let Some(q) = part.strip_prefix("claude-slash").map(|q| q.trim_start_matches(':')) {
                // The `/` list with sample commands, `q` typed after the `/`.
                self.layout.widget = Some(crate::shell::Widget::Claude);
                self.claude_load();
                self.claude.input = format!("/{q}");
                self.claude.slash_sample();
            } else if let Some(m) = part.strip_prefix("claude-menu:") {
                self.layout.widget = Some(crate::shell::Widget::Claude);
                self.claude.still_menu = Some(m.to_string());
            } else if let Some(w) = part.strip_prefix("widget-w:").and_then(|w| w.parse().ok()) {
                self.layout.widget_w = w;
            } else if let Some(m) = part.strip_prefix("agent:") {
                // Picks an agent on the panel (skips the picker).
                let a = match m {
                    "codex" => crate::claude::Agent::Codex,
                    "antigravity" | "agy" => crate::claude::Agent::Antigravity,
                    "opencode" => crate::claude::Agent::OpenCode,
                    _ => crate::claude::Agent::Claude,
                };
                self.claude_load();
                if !self.claude.added.contains(&a) {
                    self.claude.added.push(a);
                }
                self.claude_switch(a, None, 0.0);
            } else if part == "agents" {
                // Every agent added (Settings → Agents, the panel's picker).
                self.claude_load();
                self.claude.added = crate::claude::Agent::ALL.to_vec();
            } else if part == "account-rename" {
                // Claude Code's default account being named (Settings → Agents).
                self.claude.renaming_account = Some((crate::claude::Agent::Claude, String::new(), "Personal".into()));
            } else if part == "claude-ask" {
                // New chats start in Ask first.
                self.claude_load();
                self.claude.mode = crate::claude::process::Mode::Manual;
            } else if let Some(m) = part.strip_prefix("agent-model:") {
                self.claude_load();
                self.claude.still_model(m);
            } else if let Some(m) = part.strip_prefix("claude-model:") {
                self.claude_load();
                self.claude.model = crate::claude::model_id(m);
            } else if let Some(m) = part.strip_prefix("claude:") {
                self.layout.widget = Some(crate::shell::Widget::Claude);
                self.still_claude = Some(m.to_string());
            } else if let Some(v) = part.strip_prefix("calendar:") {
                // The Calendar's view: sessions, upcoming, holidays or
                // symbol.
                self.side.cal_tab = match v {
                    "sessions" => crate::side::CalTab::Sessions,
                    "holidays" => crate::side::CalTab::Holidays,
                    "symbol" => crate::side::CalTab::Symbol,
                    _ => crate::side::CalTab::Upcoming,
                };
            } else if let Some(w) = part.strip_prefix("widget:") {
                self.layout.widget = crate::shell::Widget::ALL.into_iter().find(|x| {
                    let w = w.to_lowercase();
                    x.title().to_lowercase().starts_with(&w) || format!("{x:?}").to_lowercase() == w
                });
            } else if let Some(l) = part.strip_prefix("lang:") {
                let ctx = self.egui_ctx.clone();
                self.set_language(
                    crate::i18n::Lang::from_code(l).unwrap_or(crate::i18n::Lang::English),
                    &ctx,
                );
            } else if part == "screen" {
                self.layout.tab = Some(crate::shell::Tab::Screener);
                self.run_screener();
            } else if let Some(m) = part.strip_prefix("lab:") {
                self.layout.tab = Some(crate::shell::Tab::Lab);
                self.lab_autorun(m);
            } else if let Some(m) = part.strip_prefix("menu:") {
                self.still_menu = Some(m.to_string());
            } else if let Some(f) = part.strip_prefix("search-filter:") {
                // Symbol search's kept filter: `BINANCE+BYBIT:perp`, `NSE`, `:spot`.
                let (ex, ty) = f.split_once(':').unwrap_or((f, ""));
                self.set_search_filter(&opentern_core::SearchFilter {
                    kind: None,
                    exchanges: ex.split('+').filter(|e| !e.is_empty()).map(str::to_uppercase).collect(),
                    perp: match ty {
                        "perp" => Some(true),
                        "spot" => Some(false),
                        _ => None,
                    },
                });
            } else if part == "light" {
                // Handled in `new` (needs the egui context).
            } else if let Some(set) = part.strip_prefix("drawings:") {
                self.still_drawings = Some(set.to_string());
            } else if part == "text" || part.starts_with("text:") {
                self.still_text = Some(part.trim_start_matches("text").trim_start_matches(':').to_string());
            } else if let Some(mode) = part.strip_prefix("workspaces") {
                self.still_workspaces = Some(mode.trim_start_matches(':').to_string());
            } else if part == "drawing-menu" || part == "drawing-menu:inside" {
                self.still_clip = Some(part.trim_start_matches("drawing-menu").trim_start_matches(':').into());
            } else if part == "chart-menu:paste" {
                self.still_clip = Some("chart".into());
            } else if part.starts_with("paste:") {
                self.still_clip = Some(part.into());
            } else if part == "chart-menu" {
                self.still_chart_menu = true;
            } else if let Some(id) = part.strip_prefix("select:") {
                self.still_select = Some(id.to_string());
            } else if matches!(part, "scale-menu" | "scale-menu:pane") {
                self.still_scale_menu = Some(part.ends_with(":pane"));
            } else if let Some(spec) = part.strip_prefix("ext-hours:") {
                self.still_ext_hours(spec);
            } else if part == "paper-waits" {
                self.open_symbol(Symbol::bare("NASDAQ:AAPL"));
                self.paper.clock = Some(1_797_699_600_000);
                self.still_paper = true;
            } else if part == "paper-lines" {
                self.still_paper = true;
            } else if part == "legend-fold" {
                self.chart.legend_collapsed = true;
            } else if part == "legend-interval" {
                self.still_legend_interval = true;
            } else if part == "invert" {
                // The price scale upside down.
                self.chart.invert = true;
            } else if matches!(part, "go-to" | "go-to:range") {
                self.go_to_open = true;
            } else if let Some(rest) = part.strip_prefix("dates:") {
                // `dates:1y`, `dates:5y:menu`, `dates:2026-01-01..2026-06-30:pick`.
                self.still_dates = Some(rest.to_string());
            } else if part == "calendar" {
                // The first date picker opens itself (`widgets::date_picker`).
            } else if part == "alerts" {
                // Two price alerts with the default look: on the scale only.
                self.still_alerts = true;
            } else if part == "alerts-quiet" {
                // Quiet and snoozed, not saved.
                (self.alerts.quiet, self.alerts.snoozed) = (true, true);
            } else if part == "alert-lines" || part == "alert-lines:menu" {
                self.still_alert_lines = true;
                self.still_alerts = true;
                self.still_alert_menu = part.ends_with(":menu");
            } else if let Some(tab) = part.strip_prefix("dom:") {
                // The Order flow panel on a tab (`dom:book|delta|dom`,
                // `dom:trade` = the DOM with Trade on).
                use crate::dom::DomTab;
                self.layout.widget = Some(crate::shell::Widget::Dom);
                let tab = match tab {
                    "delta" => DomTab::Delta,
                    "dom" | "trade" => DomTab::Dom,
                    _ => DomTab::Book,
                };
                self.dom.still(tab, part.ends_with("trade"));
            } else if part == "alert-history" {
                // The Alerts panel's history, with made-up entries (not saved).
                self.layout.widget = Some(crate::shell::Widget::Alerts);
                self.alerts.history = true;
                let now = crate::alerts::now_ms();
                let starter = opentern_core::starter_watchlist();
                for (k, (name, ticker, message)) in [
                    ("BTCUSDT", "BTCUSDT", "BTCUSDT — Price crossing 81650"),
                    (
                        "ETH breakout",
                        "ETHUSDT",
                        "Watch the volume on the retest before adding to the position",
                    ),
                    ("AAPL", "AAPL", "AAPL — Price crossing 231.5"),
                ]
                .into_iter()
                .enumerate()
                {
                    let symbol = starter.iter().find(|s| s.ticker() == ticker).map(|s| s.id.clone());
                    self.alerts.log.push(crate::alerts::Fired {
                        alert_id: k as i64,
                        name: name.into(),
                        symbol: symbol.unwrap_or_default(),
                        time: now - k as i64 * 3_600_000,
                        message: message.into(),
                    });
                }
            } else if part == "note:ring" {
                // A ringing alert's card (silent: volume 0), for screenshots.
                crate::sound::ring(
                    1,
                    crate::sound::Spec {
                        tone: crate::sound::Tone::Chime,
                        repeat: crate::sound::Repeat::Until,
                        volume: 0.0,
                    },
                );
                let fired = (1, self.chart.symbol.id.clone());
                self.notify_alert_fired("BTCUSDT", "BTCUSDT — Price crossing 81650", Some(1), fired);
            } else if part == "update" || part == "update:pulse" {
                // A made-up update waiting (its card pops up);
                // `:pulse` as if that card was clicked.
                self.updater.phase = crate::updater::Phase::Available(opentern_core::update::Release {
                    version: "9.9.9".into(),
                    page: String::new(),
                    notes: String::new(),
                    assets: Vec::new(),
                    tag: "v9.9.9".into(),
                    gh: false,
                });
                self.notify_update("Update available", "Opentern 9.9.9 is ready to install.");
                if part == "update:pulse" {
                    self.update_pulse = Some(std::time::Instant::now() + std::time::Duration::from_secs(3));
                }
            } else if part == "note" {
                // A sample notification, for screenshots of the widget.
                self.notify(
                    crate::icons::ph::ALARM,
                    "BTCUSDT",
                    "BTCUSDT — Price crossing 81650",
                    None,
                );
            } else if let Some(what) = part.strip_prefix("transfer:") {
                self.transfer_still(what);
            } else if let Some(what) = part.strip_prefix("nearby:") {
                self.nearby_still(what);
            } else if let Some(cat) = part.strip_prefix("settings") {
                use crate::settings::Cat;
                let cat = Cat::ALL
                    .into_iter()
                    .find(|c| format!("{c:?}").eq_ignore_ascii_case(cat.trim_start_matches(':')))
                    .unwrap_or(Cat::General);
                self.open_settings(cat);
            } else if part == "update:install" {
                // Checks the feed (`OPENTERN_UPDATE_FEED`) and installs what
                // it finds, as a click on Update would.
                self.updater.install_found = true;
                self.updater.check(&self.egui_ctx.clone(), true);
            } else if let Some(u) = part.strip_prefix("update:") {
                // The update button mid-download (`update:40`) or installed
                // (`update:ready`), with a made-up release.
                use crate::updater::Phase;
                let r = opentern_core::update::Release {
                    version: "9.9.9".into(),
                    page: String::new(),
                    notes: String::new(),
                    assets: Vec::new(),
                    tag: "v9.9.9".into(),
                    gh: false,
                };
                self.updater.phase = match u {
                    "ready" => Phase::Ready(r),
                    "available" => Phase::Available(r),
                    "retry" => Phase::Retry(r, crate::updater::reason("network: offline")),
                    "checking" => {
                        self.updater.step = opentern_core::update::Step::Checking;
                        self.updater.progress = 1.0;
                        Phase::Installing(r)
                    }
                    pct => {
                        self.updater.progress = pct.parse::<f32>().unwrap_or(0.0) / 100.0;
                        Phase::Installing(r)
                    }
                };
            } else if part == "watch-sections" {
                // Sections in the starter list, for screenshots.
                use crate::watchlists::Item;
                let items = &mut self.watchlists[self.active_list].items;
                let at = |items: &Vec<Item>, id: &str| {
                    items
                        .iter()
                        .position(|i| matches!(i, Item::Symbol(s) if s.id.ends_with(id)))
                };
                for (name, first) in [("NSE · BSE", "NIFTY"), ("NYSE · NASDAQ", ":SPY"), ("Crypto", "BTCUSDT")] {
                    if let Some(k) = at(items, first) {
                        items.insert(
                            k,
                            Item::Section {
                                section: name.into(),
                                collapsed: false,
                            },
                        );
                    }
                }
            } else if part == "gradient" {
                let mut st = self.chart.style.clone();
                st.gradient = true;
                self.set_chart_style(st);
            } else if part == "trades" {
                self.layout.tab = Some(crate::shell::Tab::Report);
                self.strategies.tab = crate::strategy::ReportTab::List;
            } else if part == "max" {
                self.size_panel(crate::claude::control::PanelSize::Max);
            } else if part == "screener-filters" {
                // Two indicators and three filters, one a cross (not saved).
                use crate::screener::{Field, Filter, Op, ScreenScript, ScriptCol};
                self.screener.loaded = true;
                self.screener.setup.scripts = vec![
                    ScriptCol::new(ScreenScript::Builtin("rsi".into(), 0)),
                    ScriptCol::new(ScreenScript::Builtin("sma".into(), 0)),
                ];
                self.screener.setup.filters = vec![
                    Filter::new(Field::Change, Op::Above, 0.0),
                    Filter::new(Field::Change, Op::CrossedAbove, 1.5),
                    Filter::new(Field::Change, Op::Below, 5.0),
                ];
            } else if let Some(p) = part.strip_prefix("hover:").and_then(|p| p.split_once('x')) {
                self.still_hover = p.0.parse().ok().zip(p.1.parse().ok()).map(|(x, y)| egui::pos2(x, y));
            } else if let Some(on) = part.strip_prefix("screener-run") {
                // Its rows, with whatever is set up (nothing saved), or on
                // one of the custom indices.
                self.screener.loaded = true;
                if let Some(ticker) = on.strip_prefix(':') {
                    self.screener.setup.universe = crate::universe::Universe::Index(ticker.to_string());
                }
                self.run_screener();
            } else if part == "screener-live" {
                // (Before `screener-run`; not saved.)
                self.screener.setup.live = true;
            } else if part == "tools-away" || part == "tools-away:open" {
                // The drawing tools hidden: their button, or it opened.
                self.show_tools(false);
                if part.ends_with("open") {
                    self.desks.pen = crate::desk::Pen::held();
                }
            } else if part == "session-chips" {
                // The sessions beside the clock, without saving it.
                self.side.sessions.bar = Some(true);
            } else if let Some(h) = part.strip_prefix("panel-h:").and_then(|h| h.parse().ok()) {
                self.layout.panel_h = h;
            } else if let Some(n) = part.strip_prefix("season-years:") {
                self.seasonal.years = n.parse().ok();
            } else if let Some(h) = part.strip_prefix("overview-hover:") {
                self.overview.still_hover = Some(h.to_string());
            } else if let Some(m) = part.strip_prefix("overview") {
                // `overview`, `overview:india`, `overview:crypto:1M`,
                // `overview:us:YTD:Finance` (a sector zoomed in).
                let mut bits = m.trim_start_matches(':').split(':').filter(|b| !b.is_empty());
                if let Some(mk) = bits.next().and_then(opentern_data::overview::Market::from_key) {
                    self.overview.market = mk;
                }
                if let Some(p) = bits.next().and_then(opentern_data::overview::Period::from_label) {
                    self.overview.period = p;
                }
                self.overview.sector = bits.next().map(str::to_string);
                self.set_overview(true);
            } else if part == "season-chart" {
                self.seasonal.view = crate::seasonal::View::Chart;
            } else if part == "index-compare" {
                self.indices.compare = true;
            } else if part == "index-map" {
                self.indices.view = crate::indices::View::Map;
            } else if let Some(c) = part
                .strip_prefix("analysis:")
                .and_then(crate::analysis::Chart::from_key)
            {
                // Every chart picker on `c` (the heatmap's has no Map).
                if c != crate::analysis::Chart::Map {
                    self.overview.chart = Some(c);
                }
                self.indices.view = crate::indices::View::of(Some(c));
            } else if let Some(y) = part
                .strip_prefix("analysis-scroll:")
                .and_then(|v| v.parse::<f32>().ok())
            {
                self.egui_ctx
                    .data_mut(|d| d.insert_temp(egui::Id::new("analysis-scroll"), y));
            } else if let Some(name) = part.strip_prefix("index:") {
                let found = self.indices.defs.iter().find(|d| d.name == name || d.ticker == name);
                self.indices.open = found.map(|d| d.ticker.clone());
                (self.indices.compare, self.indices.map) = (false, false);
                self.layout.tab = Some(crate::shell::Tab::Indices);
            } else if part == "index-overview" {
                self.indices.map = true;
            } else if part == "index-edit" {
                let def = self.indices.defs.first().cloned();
                self.modal = Some(Modal::Index(Box::new(crate::indices::IndexEditor::new(def.as_ref()))));
            } else if part == "index-chart" {
                if let Some(d) = self.indices.defs.first() {
                    self.indices.chart_when_ready = Some(d.ticker.clone());
                    self.layout.tab = Some(crate::shell::Tab::Indices);
                }
            } else if let Some(name) = part.strip_prefix("theme-fade:") {
                self.still_fade = Some(name.to_string());
            } else if part == "measure" {
                self.still_measure = true;
            } else if part == "agent-draw" {
                self.still_agent = true;
            } else if let Some(what) = part.strip_prefix("agent-cut:") {
                self.claude_cut_still(what);
            } else if let Some(what) = part.strip_prefix("agent-use:") {
                self.still_use = Some(what.to_string());
            } else if part == "agent-type" {
                self.still_type = Some((0, 0));
            } else if part == "window" {
                self.open_chart_window();
            } else if matches!(
                part,
                "alert:move"
                    | "alert:list"
                    | "alert:intervals"
                    | "alert:intervals:price"
                    | "alert:conditions:1"
                    | "alert:conditions:2"
                    | "alert:conditions:4"
                    | "alerts:several"
                    | "complete"
                    | "debug"
                    | "find"
                    | "find:replace"
                    | "find:line"
            ) || part == "table"
                || part.starts_with("table:")
            {
                self.still_feature = Some(part.to_string());
            } else if part == "watch-drag" || part == "watch-drag:bar" {
                self.still_watch_drag = Some(part == "watch-drag:bar");
            } else if part == "price-menu" {
                self.still_price_menu = true;
            } else if part == "fib" || part == "fib:levels" {
                self.still_fib = Some(part == "fib:levels");
            } else if part == "paste-list" {
                self.ask_for_paste();
            } else if part == "flags" || part == "flags:red" {
                // Flags on three starter symbols, for screenshots (not saved).
                use crate::watchlists::{Flag, Flagged};
                let list = self.watchlist();
                for (k, flag) in [(0, Flag::Red), (2, Flag::Blue), (4, Flag::Red)] {
                    if let Some(symbol) = list.get(k).cloned() {
                        self.flags.push(Flagged { flag, symbol });
                    }
                }
                if part == "flags:red" {
                    self.flag_view = Some(Flag::Red);
                }
            } else if [
                "position",
                "position:sizing",
                "position:drag",
                "rect",
                "rect:visibility",
                "rect:under",
                "hline",
                "trend",
                "trend:coords",
            ]
            .contains(&part)
            {
                let tool = match part {
                    "rect" | "rect:visibility" | "rect:under" => Tool::Rectangle,
                    "hline" => Tool::HorizontalLine,
                    "trend" | "trend:coords" => Tool::TrendLine,
                    _ => Tool::LongPosition,
                };
                // `position:drag` shows it mid-drag, not a panel.
                self.still_drag = part == "position:drag";
                self.still_under = part == "rect:under";
                let panel = part.contains(':') && !self.still_drag && !self.still_under;
                self.still_tool = Some((tool, panel));
            } else if part == "groups" {
                self.still_groups = true;
                self.layout.widget = Some(crate::shell::Widget::ObjectTree);
            } else if part == "favbar" || part == "favbar:vertical" {
                self.layout.fav_toolbar = true;
                self.layout.fav_toolbar_vertical = part == "favbar:vertical";
            } else if part == "replay:play" {
                self.still_replay = true;
            } else if part == "replay:sync" || part == "replay:solo" {
                self.still_replays = Some(part == "replay:sync");
                self.set_grid(crate::multi::Grid::TwoCols);
                let (sym, five) = (self.chart.symbol.clone(), Timeframe::parse("5m"));
                self.set_interval(five.unwrap_or(self.chart.tf));
                self.with_slot(1, |a| {
                    let hour = Timeframe::parse("1h").unwrap_or(a.chart.tf);
                    a.chart.reset_series(sym, hour);
                    a.open_chart();
                });
            } else if part == "replay" {
                self.chart.toggle_replay();
            } else if let Some(kind) = part.strip_prefix("kind:") {
                let want = kind.to_lowercase().replace(['-', '_', ' '], "");
                if let Some(k) = crate::chart::style::SeriesKind::ALL
                    .into_iter()
                    .find(|k| k.name().to_lowercase().replace(['-', ' ', '&'], "") == want)
                {
                    let mut s = self.chart.style.clone();
                    s.kind = k;
                    self.set_chart_style(s);
                }
            } else if part == "rename" {
                // The Script Editor's explorer renaming its first script.
                if let Some(f) = self.script_files().into_iter().find(|f| !f.contains('/')) {
                    self.editor.renaming = Some((f.clone(), f));
                }
            } else if let Some(f) = part.strip_prefix("open:") {
                // A file of the scripts folder open in the Script Editor.
                self.open_in_editor(f);
                self.editor.started = true;
                self.layout.tab = Some(crate::shell::Tab::Editor);
            } else if let Some(r) = part.strip_prefix("pick:") {
                // Text picked in the open note: `pick:40-90`, or the cursor at `pick:40`.
                let (a, b) = r.split_once('-').unwrap_or((r, r));
                self.editor.live.still = a.parse().ok().zip(b.parse().ok());
            } else if let Some(tab) = part.strip_prefix("tab:") {
                self.layout.tab = crate::shell::Tab::ALL
                    .into_iter()
                    .find(|t| t.title().to_lowercase().starts_with(&tab.to_lowercase()));
            } else if part == "scroll-end" || part.starts_with("scroll:") || part.starts_with("theme:") {
                // Read where they scroll (Settings, Strategy settings) and at launch.
            } else {
                rest.push(part);
            }
        }
        let what = rest.join(",");
        if what.is_empty() {
            return;
        }
        self.modal = match what.as_str() {
            "indicators" => Some(Modal::Indicators(crate::dialogs::Indicators::new(false))),
            "symbol" => Some(Modal::Symbol(crate::dialogs::SymbolSearch::new(""))),
            // `search:<query>`: symbol search with something typed.
            w if w.starts_with("search:") => Some(Modal::Symbol(crate::dialogs::SymbolSearch::new(
                &w["search:".len()..].to_uppercase(),
            ))),
            "python-notice" => Some(Modal::PythonNotice),
            "add-agent" => {
                self.open_agent_setup(None);
                return;
            }
            // `add-agent:<agent>`: the dialog on that agent's steps;
            // `add-agent-ready:<agent>`: as it shows the agent was added.
            w if w.starts_with("add-agent:") || w.starts_with("add-agent-ready:") => {
                let (ready, name) = w
                    .split_once(':')
                    .map(|(k, n)| (k.ends_with("ready"), n))
                    .unwrap_or_default();
                let a = crate::claude::agent::Agent::ALL
                    .into_iter()
                    .find(|a| a.name().to_lowercase().starts_with(name));
                self.open_agent_setup(a);
                if ready && let Some(Modal::AddAgent(d)) = &mut self.modal {
                    d.hold_ready();
                }
                return;
            }
            // A strategy's Properties (put one on with `script:<file>` first).
            "strategy-props" => {
                if let Some(uid) = self.scripts.iter().find_map(|r| r.uid) {
                    self.open_strategy_props(uid);
                }
                return;
            }
            "paper-account" => {
                self.open_paper_account(true);
                self.modal.take()
            }
            "whatsnew" => Some(Modal::WhatsNew(Box::new(crate::whatsnew::Card::current()))),
            // In its Christmas look, or without it, whatever the day.
            "whatsnew:christmas" | "whatsnew:plain" => {
                let mut c = crate::whatsnew::Card::current();
                c.christmas = what.ends_with("christmas");
                Some(Modal::WhatsNew(Box::new(c)))
            }
            "chart-settings" => Some(Modal::ChartSettings(crate::dialogs::ChartSettings::new(self))),
            w if w.starts_with("chart-settings:") => {
                let d = crate::dialogs::ChartSettings::new(self);
                Some(Modal::ChartSettings(d.on_tab(&w["chart-settings:".len()..])))
            }
            "providers" => {
                self.open_settings(crate::settings::Cat::Providers);
                return;
            }
            "alert" => {
                self.open_alert_dialog(None);
                return;
            }
            // The past versions of the file open (sample ones); with `:menu`
            // its row's right-click menu.
            "versions" | "versions:menu" => {
                self.still_past(what.ends_with("menu"));
                return;
            }
            // RSI's settings with the Defaults menu open on sample presets
            // (`:none`, `:many`), or asking for one's name (`:name`).
            "presets" | "presets:none" | "presets:many" | "presets:name" => {
                self.still_presets(what.strip_prefix("presets:").unwrap_or_default());
                return;
            }
            "delete-script" => {
                self.editor.confirm_delete = Some("ideas/alpha.pine".into());
                self.layout.tab = Some(crate::shell::Tab::Editor);
                return;
            }
            "new-file" | "unsaved" | "unsaved:app" | "picture-edges" => {
                self.layout.tab = Some(crate::shell::Tab::Editor);
                self.editor.still(&what);
                return;
            }
            "save-template" => Some(Modal::SaveTemplate {
                kind: TemplateKind::Indicators,
                name: String::new(),
                keep_text: false,
                look: None,
            }),
            s => s.strip_prefix("study:").and_then(|id| {
                // `study:<id>:style` opens on the Style tab.
                let (id, style) = id.strip_suffix(":style").map_or((id, false), |id| (id, true));
                let uid = self.chart.studies.iter().find(|x| x.meta().id == id)?.uid;
                let mut d = crate::dialogs::StudySettings::new(self, uid)?;
                if style {
                    d.show_style();
                }
                Some(Modal::Study(d))
            }),
        };
    }

    /// Opens the menu under `resp` once, if it's the one a screenshot asked
    /// for.
    pub(crate) fn still_open(&mut self, ui: &egui::Ui, resp: &egui::Response, name: &str) {
        if self.still_menu.as_deref() == Some(name) {
            self.still_menu = None;
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(resp));
        }
    }

    pub fn t(&self) -> Theme {
        Theme {
            red_up: self.store.settings().red_up,
            ..self.theme.current
        }
    }

    /// (Re)opens the chart's data. Each opening gets a new session id, so
    /// late events from the previous symbol or interval are ignored.
    /// On a desk without charts it only takes note: `tend_charts` loads it
    /// once something reads it.
    fn open_chart(&mut self) {
        if !self.desk_has_charts() && !self.chart.symbol.id.is_empty() {
            return self.rest_chart();
        }
        self.load_chart();
    }

    pub(crate) fn load_chart(&mut self) {
        self.chart.asleep = false;
        // A new workspace's blank chart: nothing to load until a symbol is
        // picked.
        if self.chart.symbol.id.is_empty() {
            self.hub.send(Request::Close { chart: self.chart.id });
            self.chart.status = opentern_data::hub::Status::Live;
            return;
        }
        self.chart.extended = self.extended.get(&self.chart.symbol.id).copied();
        self.hub.send(Request::Close { chart: self.chart.id });
        self.chart.id = crate::chart::new_session_id();
        self.chart.status = opentern_data::hub::Status::Loading;
        self.hub.send(Request::Open {
            chart: self.chart.id,
            symbol: self.chart.symbol.clone(),
            tf: self.chart.tf,
            ext: self.chart.shows_ext(),
        });
        for i in 0..self.chart.compares.len() {
            self.open_compare(i);
        }
    }

    pub fn toggle_dark(&mut self, ctx: &egui::Context) {
        // The other one of the theme's pair.
        let name = self.t().pair;
        self.set_theme(ctx, name);
    }

    /// Switches theme (with the crossfade) and remembers it.
    pub fn set_theme(&mut self, ctx: &egui::Context, name: &str) {
        self.theme.switch(ctx, name);
        let s = Settings {
            theme: name.into(),
            ..self.store.settings().clone()
        };
        if let Err(e) = self.store.set_settings(s) {
            crate::diag::crumb(format!("couldn't save theme: {e}"));
        }
    }

    pub fn update_action(&mut self, ctx: &egui::Context) {
        match &self.updater.phase {
            Phase::Available(_) | Phase::Retry(..) => self.updater.install(ctx),
            Phase::Manual(r, _) => open_url(&r.page),
            Phase::Ready(_) => self.updater.restart(ctx),
            _ => {}
        }
    }

    // ------------------------------------------------------------ chart

    /// Symbols picked in symbol search, newest first.
    pub(crate) fn recent_symbols(&mut self) -> &[Symbol] {
        let store = &self.store;
        self.recents.get_or_insert_with(|| {
            store
                .value(RECENTS_KEY)
                .and_then(|j| serde_json::from_str(&j).ok())
                .unwrap_or_default()
        })
    }

    /// Puts `s` first among the recent symbols.
    pub(crate) fn remember_symbol(&mut self, s: &Symbol) {
        let mut list = self.recent_symbols().to_vec();
        list.retain(|x| x.id != s.id);
        list.insert(0, s.clone());
        list.truncate(RECENTS_MAX);
        if let Ok(j) = serde_json::to_string(&list) {
            self.save_value(RECENTS_KEY, &j);
        }
        self.recents = Some(list);
    }

    pub fn search(&mut self, seq: u64, query: &str, filter: &opentern_core::SearchFilter) {
        self.search_seq = seq;
        self.hub.send(Request::Search {
            seq,
            query: query.to_string(),
            filter: filter.clone(),
        });
    }

    /// Symbol search's filter as last left.
    pub(crate) fn search_filter(&self) -> opentern_core::SearchFilter {
        self.store
            .value(SEARCH_FILTER_KEY)
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default()
    }

    pub(crate) fn set_search_filter(&mut self, f: &opentern_core::SearchFilter) {
        if let Ok(j) = serde_json::to_string(f) {
            self.save_value(SEARCH_FILTER_KEY, &j);
        }
    }

    pub fn open_symbol(&mut self, symbol: Symbol) {
        crate::diag::crumb(format!("symbol {}", symbol.id));
        self.save_drawings(true);
        self.last_style_edit = None;
        // Undo's steps are about the symbol that goes. (One the user
        // changed keeps them: `App::change_symbol_by_hand`.)
        if self.chart.symbol.id != symbol.id {
            self.chart.take_history();
        }
        let tf = self.chart.tf;
        self.chart.reset_series(symbol, tf);
        self.chart_ui.draw = Default::default();
        self.load_drawings();
        self.open_chart();
    }

    // --------------------------------------------------------- drawings

    pub fn save_drawing_default(&mut self, tool: Tool, style: &DrawStyle) {
        if let Ok(j) = serde_json::to_string(style)
            && self.store.save_template("drawing", &tool.key(), &j).is_ok()
        {
            self.draw_styles.insert(tool, style.clone());
        }
        self.styles_unsaved.remove(&tool);
    }

    /// A drawing of this tool was set up like this: the next one starts so
    /// too (issue #167). The look only, so not how far a text is turned.
    /// Dragging in the colour picker changes it every frame: it's saved
    /// once that rests (`save_drawing_styles`).
    pub(crate) fn remember_drawing_style(&mut self, tool: Tool, style: &DrawStyle) {
        let was = self
            .draw_styles
            .get(&tool)
            .cloned()
            .unwrap_or_else(|| DrawStyle::for_tool(tool));
        let style = DrawStyle {
            angle: was.angle,
            ..style.clone()
        };
        if style == was {
            return;
        }
        if style == DrawStyle::for_tool(tool) {
            self.reset_drawing_default(tool);
        } else {
            self.draw_styles.insert(tool, style);
            self.styles_unsaved.insert(tool, Instant::now());
        }
    }

    pub(crate) fn save_drawing_styles(&mut self, force: bool) {
        let rested = |at: &Instant| force || at.elapsed() > Duration::from_millis(500);
        let ready: Vec<Tool> = self
            .styles_unsaved
            .iter()
            .filter_map(|(tool, at)| rested(at).then_some(*tool))
            .collect();
        for tool in ready {
            self.styles_unsaved.remove(&tool);
            if let Some(style) = self.draw_styles.get(&tool).cloned() {
                self.save_drawing_default(tool, &style);
            }
        }
    }

    /// The selected drawing of this tool, which a template of it is saved from.
    fn drawing_for_template(&self, tool: Tool) -> Option<&Drawing> {
        self.chart_ui
            .draw
            .selected
            .and_then(|id| self.chart.drawings.iter().find(|d| d.id == id && d.tool == tool))
    }

    /// The text a drawing template of this tool could keep, if there is any.
    pub(crate) fn drawing_text_now(&self, tool: Tool) -> Option<&str> {
        self.drawing_for_template(tool)
            .map(|d| d.text.as_str())
            .filter(|t| !t.trim().is_empty())
    }

    /// What a drawing template of this tool saves: the selected drawing's
    /// look (and its text, when asked), else the look new drawings get.
    fn drawing_template_now(&self, tool: Tool, keep_text: bool) -> DrawingTemplate {
        self.drawing_for_template(tool)
            .map(|d| DrawingTemplate::of(d, keep_text))
            .unwrap_or_else(|| DrawingTemplate {
                style: self
                    .draw_styles
                    .get(&tool)
                    .cloned()
                    .unwrap_or_else(|| DrawStyle::for_tool(tool)),
                text: String::new(),
            })
    }

    /// A saved drawing template, if it's still there and readable.
    pub(crate) fn drawing_template(&self, tool: Tool, name: &str) -> Option<DrawingTemplate> {
        let t = self
            .store
            .templates(&TemplateKind::Drawing(tool).key())
            .iter()
            .find(|t| t.name == name)?;
        serde_json::from_str(&t.json).ok()
    }

    /// Back to TradingView's style for this tool: new drawings forget the
    /// last one's look. Named templates are kept.
    pub(crate) fn reset_drawing_default(&mut self, tool: Tool) {
        self.styles_unsaved.remove(&tool);
        if self.draw_styles.remove(&tool).is_some() {
            let _ = self.store.delete_template("drawing", &tool.key());
        }
    }

    /// The intervals new drawings show on, whatever the tool. Kept with
    /// the tools' default looks, so it's exported and imported with them.
    pub(crate) fn set_draw_shows(&mut self, shows: Shows) {
        self.draw_shows = shows;
        let saved = match serde_json::to_string(&shows) {
            Ok(j) if shows != Shows::All => self.store.save_template("drawing", DRAW_SHOWS, &j),
            _ => self.store.delete_template("drawing", DRAW_SHOWS),
        };
        if let Err(e) = saved {
            self.couldnt_save(e);
        }
    }

    pub(crate) fn reload_drawings(&mut self) {
        self.load_drawings();
    }

    pub(crate) fn save_drawings_now(&mut self) {
        self.save_drawings(true);
    }

    pub(crate) fn open_chart_data(&mut self) {
        self.open_chart();
    }

    /// (Re)opens a compared symbol's data on the chart's interval.
    pub(crate) fn open_compare(&mut self, i: usize) {
        let tf = self.chart.tf;
        let Some(c) = self.chart.compares.get_mut(i) else {
            return;
        };
        if c.session != 0 {
            self.hub.send(Request::Close { chart: c.session });
        }
        c.session = crate::chart::new_session_id();
        c.bars.clear();
        c.status = opentern_data::hub::Status::Loading;
        self.hub.send(Request::Open {
            chart: c.session,
            symbol: c.symbol.clone(),
            tf,
            ext: false,
        });
    }

    pub fn add_compare(&mut self, symbol: Symbol, mode: crate::chart::CompareMode) {
        if symbol.id == self.chart.symbol.id || self.chart.compares.iter().any(|c| c.symbol.id == symbol.id) {
            return;
        }
        crate::diag::crumb(format!("compare {}", symbol.id));
        let i = self.chart.add_compare(symbol, mode);
        self.open_compare(i);
    }

    pub fn remove_compare(&mut self, i: usize) {
        if let Some(session) = self.chart.remove_compare(i) {
            self.hub.send(Request::Close { chart: session });
        }
    }

    /// Stops the chart's data (it's leaving the layout).
    pub(crate) fn close_chart_data(&mut self) {
        self.hub.send(Request::Close { chart: self.chart.id });
        for c in &self.chart.compares {
            self.hub.send(Request::Close { chart: c.session });
        }
    }

    /// The chart's drawings, from the open layout.
    fn load_drawings(&mut self) {
        let list = self
            .layout_drawings
            .get(&self.chart.symbol.id)
            .cloned()
            .unwrap_or_default();
        self.chart.set_drawings(list);
        self.drawings_saved = self.chart.drawings_changed;
    }

    /// The drawings every layout showed before drawings belonged to
    /// layouts (by symbol); a layout saved back then starts with them.
    pub(crate) fn legacy_drawings(&self) -> std::collections::BTreeMap<String, Vec<Drawing>> {
        self.store
            .all_drawings()
            .filter_map(|(sym, j)| Some((sym.to_string(), crate::saving::read_each::<Drawing>(j)?)))
            .filter(|(_, list)| !list.is_empty())
            .collect()
    }

    pub(crate) fn save_drawings(&mut self, force: bool) {
        if self.chart.drawings_changed == self.drawings_saved || self.chart.symbol.id.is_empty() {
            return;
        }
        // While a drawing is being dragged, wait for the drop.
        if !force && self.chart_ui.draw.selected.is_some() && self.last_save.elapsed() < Duration::from_secs(2) {
            return;
        }
        // Into the layout: saved with it (`layout_state`).
        if self.chart.drawings.is_empty() {
            self.layout_drawings.remove(&self.chart.symbol.id);
        } else {
            self.layout_drawings
                .insert(self.chart.symbol.id.clone(), self.chart.drawings.clone());
        }
        self.drawings_saved = self.chart.drawings_changed;
        // Other charts on this symbol show the same drawings.
        let (id, list) = (self.chart.symbol.id.clone(), self.chart.drawings.clone());
        for s in self.slots.iter_mut().flatten() {
            if s.chart.symbol.id == id && s.chart.drawings != list {
                s.chart.set_drawings(list.clone());
                s.drawings_saved = s.chart.drawings_changed;
            }
        }
    }

    /// Changes the selected drawing (from its floating toolbar). Edits in
    /// quick succession, like dragging in the colour picker, are one undo step.
    pub fn edit_drawing(&mut self, id: u64, f: impl FnOnce(&mut Drawing)) {
        let fresh = self
            .last_style_edit
            .is_none_or(|(d, at)| d != id || at.elapsed() > Duration::from_secs(1));
        if fresh {
            self.chart.push_undo();
        }
        self.last_style_edit = Some((id, Instant::now()));
        if let Some(d) = self.chart.drawings.iter_mut().find(|d| d.id == id) {
            f(d);
            self.chart.drawings_changed += 1;
        }
    }

    /// The selected drawings kept to these intervals, about the chart's (the
    /// eye's panel, from the keyboard): one undo, and none when they were.
    pub(crate) fn show_selected_on(&mut self, shows: Shows) {
        let ids = self.chart_ui.draw.all_selected();
        self.set_visible_on(&ids, shows.on(self.chart.tf));
    }

    pub(crate) fn set_visible_on(&mut self, ids: &[u64], v: Option<Visibility>) {
        let changes = |d: &Drawing| ids.contains(&d.id) && d.visible_on != v;
        if !self.chart.drawings.iter().any(changes) {
            return;
        }
        self.chart.push_undo();
        // (An edit in the bar right after is a step of its own.)
        self.last_style_edit = None;
        for d in self.chart.drawings.iter_mut().filter(|d| changes(d)) {
            d.visible_on = v.clone();
        }
        self.chart.drawings_changed += 1;
    }

    /// Deletes every selected drawing (one undo brings them all back).
    pub fn delete_selected_drawing(&mut self) {
        let ids = self.chart_ui.draw.all_selected();
        self.chart_ui.draw.select(None);
        if !ids.is_empty() {
            self.chart.push_undo();
            self.chart.drawings.retain(|d| !ids.contains(&d.id));
            self.chart.drawings_changed += 1;
        }
    }

    /// Makes the selected drawings one group ("Group 1", "Group 2", …),
    /// still selected.
    pub(crate) fn group_selected(&mut self) {
        let ids = self.chart_ui.draw.all_selected();
        if ids.len() < 2 {
            return;
        }
        self.chart.push_undo();
        let n = crate::chart::groups::next_id(&self.chart.drawings);
        crate::chart::groups::group(&mut self.chart.drawings, &ids, trf!("Group {n}"));
        self.chart.drawings_changed += 1;
    }

    pub(crate) fn ungroup(&mut self, group: u64) {
        self.chart.push_undo();
        crate::chart::groups::ungroup(&mut self.chart.drawings, group);
        self.chart.drawings_changed += 1;
    }

    /// The selected drawings to the front or back, or one step.
    pub(crate) fn order_selected(&mut self, order: crate::chart::groups::Order) {
        let ids = self.chart_ui.draw.all_selected();
        let before: Vec<u64> = self.chart.drawings.iter().map(|d| d.id).collect();
        let mut list = self.chart.drawings.clone();
        crate::chart::groups::reorder(&mut list, &ids, order);
        if list.iter().map(|d| d.id).ne(before) {
            self.chart.push_undo();
            self.chart.drawings = list;
            self.chart.drawings_changed += 1;
        }
    }

    pub fn set_interval(&mut self, tf: Timeframe) {
        if tf == self.chart.tf {
            return;
        }
        crate::diag::crumb(format!("interval {}", tf.label()));
        let sym = self.chart.symbol.clone();
        self.chart.reset_series(sym, tf);
        self.open_chart();
    }

    /// EXT on or off for the active chart (reloads it only if it changes).
    pub fn set_ext(&mut self, on: bool) {
        if self.chart.ext != on {
            self.toggle_ext();
        }
    }

    /// Pre- and after-hours bars on or off (EXT): the chart loads again.
    pub fn toggle_ext(&mut self) {
        self.chart.ext = !self.chart.ext;
        let (sym, tf) = (self.chart.symbol.clone(), self.chart.tf);
        self.chart.reset_series(sym, tf);
        self.open_chart();
    }

    /// The intervals starred into the top bar, shortest first: the six
    /// defaults until someone stars or unstars one, then theirs (none at
    /// all once they've unstarred every one: the bar shows the current
    /// interval beside the menu, as the bars styles).
    pub fn intervals(&self) -> Vec<Timeframe> {
        let favs = self.store.favorites("interval");
        let customised = match self.intervals_set.get() {
            Some(v) => v,
            None => {
                let v = self.store.value(INTERVALS_SET).is_some_and(|v| v == "1");
                self.intervals_set.set(Some(v));
                v
            }
        };
        let list: Vec<&str> = if favs.is_empty() && !customised {
            DEFAULT_INTERVALS.to_vec()
        } else {
            favs.iter().map(|s| s.as_str()).collect()
        };
        let mut v: Vec<Timeframe> = list.iter().filter_map(|s| Timeframe::parse(s)).collect();
        v.sort_by_key(|t| t.millis().unwrap_or(i64::MAX));
        v
    }

    pub fn toggle_interval_favorite(&mut self, tf: Timeframe) {
        let mut list: Vec<String> = self.intervals().iter().map(|t| t.label()).collect();
        let key = tf.label();
        if let Some(i) = list.iter().position(|k| *k == key) {
            list.remove(i);
        } else {
            list.push(key);
        }
        if let Err(e) = self
            .store
            .set_favorites("interval", &list)
            .and_then(|_| self.store.set_value(INTERVALS_SET, "1"))
        {
            self.couldnt_save(e);
        }
        self.intervals_set.set(None);
    }

    /// The intervals of the menu, shortest first in each unit: the standard
    /// ones, and theirs (typed there: `true`), such as 24 hours or 3 months.
    pub fn menu_intervals(&self) -> Vec<(Timeframe, bool)> {
        let own = self.store.favorites(OWN_INTERVALS);
        let mut v: Vec<(Timeframe, bool)> = Timeframe::STANDARD.iter().map(|t| (*t, false)).collect();
        for tf in own.iter().filter_map(|s| Timeframe::parse(s)) {
            if !v.iter().any(|(t, _)| *t == tf) {
                v.push((tf, true));
            }
        }
        v.sort_by_key(|(t, _)| (t.unit, t.count));
        v
    }

    /// The interval typed text stands for, in the menu or over the chart.
    /// Whole hours typed as minutes are hours ("60", "240"), not rows of
    /// minutes beside them.
    pub fn typed_interval(text: &str) -> Option<Timeframe> {
        use opentern_core::Unit;
        let tf = Timeframe::parse(text).filter(|_| !text.trim().is_empty())?;
        Some(match (tf.unit, tf.count) {
            (Unit::Minute, n) if n % 60 == 0 => Timeframe::new(n / 60, Unit::Hour),
            _ => tf,
        })
    }

    /// Goes to an interval that was typed, and keeps a row for it in the
    /// menu, where it can be starred.
    pub fn go_to_typed(&mut self, tf: Timeframe) {
        self.add_interval(tf);
        self.set_interval_synced(tf);
    }

    /// Gives a typed interval a row of its own in the menu.
    pub fn add_interval(&mut self, tf: Timeframe) {
        if self.menu_intervals().iter().any(|(t, _)| *t == tf) {
            return;
        }
        let mut own = self.store.favorites(OWN_INTERVALS).to_vec();
        own.push(tf.label());
        if let Err(e) = self.store.set_favorites(OWN_INTERVALS, &own) {
            self.couldnt_save(e);
        }
    }

    /// Takes one of their own intervals out of the menu, and off the bar.
    pub fn remove_interval(&mut self, tf: Timeframe) {
        if self.intervals().contains(&tf) {
            self.toggle_interval_favorite(tf);
        }
        let mut own = self.store.favorites(OWN_INTERVALS).to_vec();
        own.retain(|s| Timeframe::parse(s) != Some(tf));
        if let Err(e) = self.store.set_favorites(OWN_INTERVALS, &own) {
            self.couldnt_save(e);
        }
    }

    /// The bars styles starred to sit in the top bar, in the order they
    /// were starred (none until someone stars one: the bar shows just the
    /// style button).
    pub fn bars_styles(&self) -> Vec<crate::chart::style::SeriesKind> {
        use crate::chart::style::SeriesKind;
        let mut v: Vec<SeriesKind> = Vec::new();
        for f in self.store.favorites(BARS_STYLE_FAVS) {
            if let Some(k) = SeriesKind::ALL.into_iter().find(|k| k.key() == f)
                && !v.contains(&k)
            {
                v.push(k);
            }
        }
        v
    }

    pub fn toggle_bars_style_favorite(&mut self, kind: crate::chart::style::SeriesKind) {
        self.toggle_favorite(BARS_STYLE_FAVS, kind.key());
    }

    /// Switches the active chart to another bars style.
    pub fn set_bars_style(&mut self, kind: crate::chart::style::SeriesKind) {
        if self.chart.style.kind != kind {
            let mut s = self.chart.style.clone();
            s.kind = kind;
            self.set_chart_style(s);
        }
    }

    pub fn toggle_favorite(&mut self, kind: &str, key: &str) {
        let mut list = self.store.favorites(kind).to_vec();
        if let Some(i) = list.iter().position(|k| k == key) {
            list.remove(i);
        } else {
            list.push(key.to_string());
        }
        if let Err(e) = self.store.set_favorites(kind, &list) {
            self.couldnt_save(e);
        }
    }

    /// The inputs and look a newly added indicator gets: the saved default
    /// if there is one, else TradingView's.
    pub fn study_defaults(&self, meta: &'static Meta) -> (Inputs, StudyLook) {
        match self
            .store
            .indicator_default(meta.id)
            .and_then(|j| serde_json::from_str::<StudyDefault>(j).ok())
        {
            Some(d) => {
                let inputs = d.inputs.normalized(meta);
                let look = d.look.fitted(meta, &inputs);
                (inputs, look)
            }
            None => (meta.default_inputs(), StudyLook::defaults(meta)),
        }
    }

    pub fn add_study(&mut self, meta: &'static Meta) {
        crate::diag::crumb(format!("add {}", meta.id));
        let (inputs, look) = self.study_defaults(meta);
        self.chart.add_study(meta, &inputs, look, None);
    }

    pub fn save_study_default(&mut self, meta: &'static Meta, inputs: &Inputs, look: &StudyLook) {
        let d = StudyDefault {
            inputs: inputs.clone(),
            look: look.clone(),
        };
        if let Ok(j) = serde_json::to_string(&d)
            && let Err(e) = self.store.set_indicator_default(meta.id, Some(&j))
        {
            self.couldnt_save(e);
        }
    }

    pub fn clear_study_default(&mut self, meta: &'static Meta) {
        let _ = self.store.set_indicator_default(meta.id, None);
    }

    /// The active chart's plot width in points (a guess before it's drawn).
    pub(crate) fn plot_width(&self) -> f32 {
        let w = self.chart_ui.main_rect.width();
        if w > 50.0 { w } else { 900.0 }
    }

    pub fn set_chart_style(&mut self, style: ChartStyle) {
        if self.chart.style != style {
            let right_changed = self.chart.style.right_margin != style.right_margin;
            let was = std::mem::replace(&mut self.chart.style, style).kind;
            self.chart.zoom_for_kind(was);
            if right_changed {
                self.chart.view.right = self.chart.latest_right();
            }
            self.chart.apply_timezone();
            self.chart.style_changed();
            self.chart.touch();
        }
    }

    /// `keep_text`: a drawing template keeps the drawing's text too.
    /// `look`: a chart template's look, else the chart's.
    pub fn save_template(&mut self, kind: TemplateKind, name: &str, keep_text: bool, look: Option<&ChartStyle>) {
        let json = match kind {
            TemplateKind::Chart => serde_json::to_string(look.unwrap_or(&self.chart.style)),
            TemplateKind::Indicators => serde_json::to_string(&StudyTemplate {
                version: 1,
                studies: self.chart.saved_studies(),
                panes: self.chart.panes.clone(),
            }),
            // The selected drawing's look (and text, if kept), else what new ones would get.
            TemplateKind::Drawing(tool) => serde_json::to_string(&self.drawing_template_now(tool, keep_text)),
            TemplateKind::Screener => serde_json::to_string(&self.screener.setup.template()),
        };
        if let Ok(j) = json
            && let Err(e) = self.store.save_template(&kind.key(), name, &j)
        {
            self.couldnt_save(e);
        }
    }

    pub fn delete_template(&mut self, kind: TemplateKind, name: &str) {
        if let Err(e) = self.store.delete_template(&kind.key(), name) {
            self.couldnt_save(e);
        }
    }

    /// Sets the app's chart look (Settings → Chart). Its timezone is every
    /// chart's.
    pub(crate) fn set_app_chart_look(&mut self, style: &ChartStyle) {
        self.timezone = style.timezone.clone();
        if let Ok(json) = serde_json::to_string(style) {
            self.save_value(NEW_CHART_LOOK, &json);
        }
    }

    /// The app's chart look (`app_chart_look`).
    pub(crate) fn app_chart_look(&self) -> Option<ChartStyle> {
        app_chart_look(&self.store)
    }

    /// Sets whether new charts show extended hours (Settings → Chart).
    pub(crate) fn set_app_chart_ext(&mut self, on: bool) {
        self.save_value(NEW_CHART_EXT, if on { "1" } else { "0" });
    }

    pub(crate) fn app_chart_ext(&self) -> bool {
        app_chart_ext(&self.store)
    }

    pub fn apply_indicator_template(&mut self, name: &str) {
        let Some(t) = self.store.templates("indicators").iter().find(|t| t.name == name) else {
            return;
        };
        if let Ok(tpl) = serde_json::from_str::<StudyTemplate>(&t.json) {
            self.chart.apply_study_template(&tpl);
            // Their runs go with them, also those that had only started and
            // those whose id the template uses again.
            self.scripts.clear();
        }
    }

    pub(crate) fn chart_actions(&mut self, actions: Vec<Action>) {
        for a in actions {
            match a {
                Action::StudySettings(uid) => {
                    self.chart_ui.input_markers.select(Some(uid));
                    if let Some(s) = crate::dialogs::StudySettings::new(self, uid) {
                        self.modal = Some(Modal::Study(s));
                    }
                }
                Action::RemoveStudy(uid) => self.chart.remove_study(uid),
                Action::SelectStudy(uid) => self.chart_ui.input_markers.select(Some(uid)),
                Action::StudyMenu(uid, pos) => {
                    self.chart_ui.input_markers.select(Some(uid));
                    self.study_menu = Some((uid, pos));
                }
                Action::ConfirmStudyInputs => {
                    if let Some(dialog) = self.chart_ui.input_markers.confirmed() {
                        self.modal = Some(Modal::ConfirmInputs(dialog));
                    }
                }
                Action::StudySource(uid) => self.open_study_source(uid),
                Action::CompareMenu(i, pos) => self.compare_menu = Some((i, pos)),
                Action::MoreHistory => self.hub.send(Request::More { chart: self.chart.id }),
                Action::RemoveCompare(i) => self.remove_compare(i),
                Action::PaperMove(id, price) => self.paper_move(id, price),
                Action::PaperCancel(id) => self.paper_cancel(id),
                Action::PaperClose => {
                    let id = self.chart.symbol.id.clone();
                    self.paper_close(&id);
                }
                Action::AlertMenu(id, pos) => self.alert_menu = Some((self.chart.id, id, pos)),
                Action::PickSymbol => {
                    self.modal = Some(Modal::Symbol(crate::dialogs::SymbolSearch::new("")));
                }
                Action::ChartMenu { pos, price } => self.chart_menu = Some((self.chart.id, pos, price)),
                Action::DrawingMenu { id, pos, inside, price } => {
                    self.open_drawing_menu(&[id], pos, inside.then_some(price));
                }
                Action::ScaleMenu(pane, pos) => self.scale_menu = Some((self.chart.id, pane, pos)),
                Action::MoveAlert(id, price) => self.move_alert(id, price),
                Action::EditAlert(id) => {
                    if let Some((a, _)) = self.alerts.list.iter().find(|(a, _)| a.id == id) {
                        let a = a.clone();
                        self.open_alert_dialog(Some(a));
                    }
                }
                Action::ObjectTree => self.layout.widget = Some(crate::shell::Widget::ObjectTree),
                // A second click on the interval closes its menu.
                Action::IntervalMenu(at) => {
                    let open = self.interval_menu.is_some_and(|(c, _)| c == self.chart.id);
                    self.interval_menu = (!open).then_some((self.chart.id, at));
                }
                Action::PriceMenu { price, text, pos } => {
                    self.price_menu = Some(PriceMenu {
                        chart: self.chart.id,
                        price,
                        text,
                        pos,
                    })
                }
            }
        }
    }

    /// The "+" menu: an alert or a horizontal line at the crosshair's price.
    fn price_menu(&mut self, ctx: &egui::Context) {
        // Its price stays marked on the chart while it's open.
        self.chart_ui.pinned_price = self
            .price_menu
            .as_ref()
            .filter(|m| m.chart == self.chart.id)
            .map(|m| m.price);
        let Some(m) = self.price_menu.clone() else { return };
        if m.chart != self.chart.id {
            self.price_menu = None;
            return;
        }
        let t = self.t();
        let ticker = self.chart.symbol.ticker().to_string();
        let mut close = false;
        let area = egui::Area::new(egui::Id::new("price-menu"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(m.pos)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    use crate::icons::ph;
                    use crate::widgets as w;
                    let alert = trf!("Add alert on {ticker} at {}", m.text);
                    let line = trf!("Draw horizontal line at {}", m.text);
                    // As wide as its longer row: at the scale, it would
                    // otherwise stretch across the chart.
                    let width =
                        w::menu_row_width(ui, true, &alert, "", 0.0).max(w::menu_row_width(ui, true, &line, "", 0.0));
                    ui.set_width(width.max(200.0));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if w::menu_item(ui, &t, Some(ph::ALARM), &alert, "", false).clicked() {
                        self.open_alert_at(m.price);
                        close = true;
                    }
                    if w::menu_item(ui, &t, Some(ph::MINUS), &line, "", false).clicked() {
                        self.add_horizontal_line(m.price);
                        close = true;
                    }
                });
            });
        let clicked_outside = ctx.input(|i| i.pointer.any_pressed())
            && !area.response.contains_pointer()
            && !ctx.input(|i| i.pointer.any_down() && area.response.hovered());
        if close || clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.price_menu = None;
        }
    }

    /// The chart's right-click menu, in the dialogs' look (a smaller card):
    /// reset the view, copy the price, add an alert there, remove the
    /// drawings (undo brings them back) or the indicators (asks once:
    /// there's no undo for those), and Chart settings.
    /// The price scale's right-click menu, as on TradingView: auto, scale
    /// the price chart only, log and percent (the A, L and % under the
    /// scale), then Scale settings. An indicator pane's has its own auto
    /// and log (issue #170). Toggles keep it open.
    fn scale_menu(&mut self, ctx: &egui::Context) {
        let Some((chart, pane, pos)) = self.scale_menu else {
            return;
        };
        let shown = self.chart.panes.iter().find(|p| p.id == pane);
        let Some(shown) = shown.filter(|_| chart == self.chart.id) else {
            self.scale_menu = None;
            return;
        };
        let main = pane == 0;
        let was_auto = shown.scale.auto;
        let was_log = if main { self.chart.log } else { shown.log };
        use crate::icons::ph;
        use crate::widgets as w;
        let t = self.t();
        let mut auto = was_auto;
        let mut price_only = self.chart.style.price_only;
        let mut log = was_log;
        let mut percent = self.chart.percent;
        let mut invert = self.chart.invert;
        let mut settings = false;
        // Opened by the pointer at the scale: it opens to the left, so it
        // stays on the window.
        let area = egui::Area::new(egui::Id::new("scale-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos + egui::vec2(2.0, 2.0))
            .pivot(egui::Align2::RIGHT_TOP)
            .constrain(true)
            .show(ctx, |ui| {
                let frame = egui::Frame::new()
                    .fill(t.popup())
                    .stroke(crate::dialogs::border_stroke(&t))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(6))
                    .shadow(egui::Shadow {
                        offset: [0, 10],
                        blur: 28,
                        spread: 0,
                        color: t.shadow(),
                    });
                frame.show(ui, |ui| {
                    let slots = crate::dialogs::sheen_slots(ui);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.set_width(w::menu_row_width(ui, true, tr("Auto (fits data to screen)"), "", 0.0).max(220.0));
                    w::checkbox(ui, &mut auto, tr("Auto (fits data to screen)"));
                    if main {
                        w::checkbox(ui, &mut price_only, tr("Scale price chart only"))
                            .tip(tr("Auto fits the candles; indicators far from the price go off screen"));
                    }
                    w::checkbox(ui, &mut log, tr("Log scale"));
                    if main {
                        w::checkbox(ui, &mut percent, tr("Percent scale"));
                        w::checkbox(ui, &mut invert, tr("Invert scale"));
                        w::menu_rule(ui, &t);
                        if w::menu_item(ui, &t, Some(ph::GEAR_SIX), tr("Scale settings"), "", false).clicked() {
                            settings = true;
                        }
                    }
                    let inside = ui.min_rect().expand(6.0);
                    crate::dialogs::sheen(ui, &t, &slots[..slots.len() - 1], inside, 11);
                    let border = crate::dialogs::border_stroke(&t);
                    ui.painter().set(
                        slots[slots.len() - 1],
                        egui::Shape::Rect(egui::epaint::RectShape::new(
                            inside.expand(border.width),
                            egui::CornerRadius::same(12),
                            egui::Color32::TRANSPARENT,
                            border,
                            egui::StrokeKind::Inside,
                        )),
                    );
                });
            });
        if auto != was_auto {
            self.chart.toggle_auto(pane);
        }
        if price_only != self.chart.style.price_only {
            let mut s = self.chart.style.clone();
            s.price_only = price_only;
            if price_only && let Some(p) = self.chart.panes.first_mut() {
                // Turning it on means "fit the candles": auto again.
                p.scale.auto = true;
            }
            self.set_chart_style(s);
        }
        if log != was_log && main {
            self.toggle_log_scale();
        } else if log != was_log {
            self.chart.toggle_pane_log(pane);
        }
        if percent != self.chart.percent {
            self.toggle_percent_scale();
        }
        if invert != self.chart.invert {
            self.toggle_invert_scale();
        }
        if settings {
            self.scale_menu = None;
            self.modal = Some(Modal::ChartSettings(crate::dialogs::ChartSettings::scales(self)));
            return;
        }
        let outside = ctx
            .input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten())
            .is_some_and(|p| !area.response.rect.contains(p));
        if outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.scale_menu = None;
        }
    }

    fn chart_menu(&mut self, ctx: &egui::Context) {
        let Some((chart, pos, price)) = self.chart_menu else {
            return;
        };
        if chart != self.chart.id {
            self.chart_menu = None;
            return;
        }
        use crate::icons::ph;
        use crate::widgets as w;
        let t = self.t();
        let armed_id = egui::Id::new("chart-menu-remove-indicators");
        let armed = ctx.data(|d| d.get_temp::<bool>(armed_id)).unwrap_or(false);
        let prec = self.chart.precision();
        let price_text = price.map(|p| crate::format::price(p, prec));
        let drawings = self.chart.drawings.len();
        let studies = self.chart.studies.len();
        let remove_n = if studies == 1 {
            tr("Remove 1 indicator").to_string()
        } else {
            trf!("Remove {} indicators", studies)
        };
        let (reset_key, alert_key) = (
            self.keys.label(crate::keys::Action::ResetView),
            self.keys.label(crate::keys::Action::Alert),
        );
        // Only once drawings were copied.
        let paste = self.clip.is_some();
        let can_paste = self.can_paste();
        enum Pick {
            Reset,
            Copy(String),
            Paste,
            Alert(f64),
            Drawings,
            Studies,
            Window,
            Bar(crate::desk::Piece),
            Settings,
        }
        let mut pick = None;
        let bars = self.active_window().map(|k| self.multi.windows[k].bars);
        let area = egui::Area::new(egui::Id::new("chart-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos + egui::vec2(2.0, 2.0))
            .constrain(true)
            .show(ctx, |ui| {
                let frame = egui::Frame::new()
                    .fill(t.popup())
                    .stroke(crate::dialogs::border_stroke(&t))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(6))
                    .shadow(egui::Shadow {
                        offset: [0, 10],
                        blur: 28,
                        spread: 0,
                        color: t.shadow(),
                    });
                frame.show(ui, |ui| {
                    let slots = crate::dialogs::sheen_slots(ui);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let alert = price_text
                        .as_ref()
                        .map(|p| trf!("Add alert at {}", p))
                        .unwrap_or_default();
                    let copy = price_text
                        .as_ref()
                        .map(|p| trf!("Copy price {}", p))
                        .unwrap_or_default();
                    let width = [
                        w::menu_row_width(ui, true, tr("Reset chart view"), &reset_key, 0.0),
                        w::menu_row_width(ui, true, &alert, &alert_key, 0.0),
                        w::menu_row_width(ui, true, &copy, "", 0.0),
                        w::menu_row_width(ui, true, &remove_n, "", 0.0),
                    ]
                    .into_iter()
                    .fold(220.0f32, f32::max);
                    ui.set_width(width);
                    if w::menu_item(
                        ui,
                        &t,
                        Some(ph::ARROWS_COUNTER_CLOCKWISE),
                        tr("Reset chart view"),
                        &reset_key,
                        false,
                    )
                    .clicked()
                    {
                        pick = Some(Pick::Reset);
                    }
                    if let Some(text) = price_text.clone()
                        && w::menu_item(ui, &t, Some(ph::COPY), &copy, "", false).clicked()
                    {
                        pick = Some(Pick::Copy(text));
                    }
                    if paste
                        && w::menu_row(
                            ui,
                            &t,
                            Some(ph::CLIPBOARD_TEXT),
                            tr("Paste"),
                            crate::drawmenu::PASTE,
                            false,
                            can_paste,
                        )
                        .clicked()
                    {
                        pick = Some(Pick::Paste);
                    }
                    if let Some(p) = price
                        && w::menu_item(ui, &t, Some(ph::ALARM), &alert, &alert_key, false).clicked()
                    {
                        pick = Some(Pick::Alert(p));
                    }
                    w::menu_rule(ui, &t);
                    if w::menu_row(
                        ui,
                        &t,
                        Some(ph::PENCIL_SIMPLE_SLASH),
                        tr("Remove drawings"),
                        "",
                        false,
                        drawings > 0,
                    )
                    .clicked()
                    {
                        pick = Some(Pick::Drawings);
                    }
                    let resp = if armed {
                        w::menu_danger(ui, &t, Some(ph::TRASH), &remove_n)
                    } else {
                        w::menu_row(
                            ui,
                            &t,
                            Some(ph::FUNCTION),
                            tr("Remove indicators"),
                            "",
                            false,
                            studies > 0,
                        )
                    };
                    if resp.clicked() {
                        pick = Some(Pick::Studies);
                    }
                    w::menu_rule(ui, &t);
                    // What a chart in its own window has round it.
                    if let Some(p) = bars.and_then(|b| crate::windows::bar_rows(ui, &t, b)) {
                        pick = Some(Pick::Bar(p));
                    }
                    if w::menu_item(ui, &t, Some(ph::ARROW_SQUARE_OUT), tr("Open in new window"), "", false).clicked() {
                        pick = Some(Pick::Window);
                    }
                    if w::menu_item(ui, &t, Some(ph::GEAR_SIX), tr("Chart settings"), "", false).clicked() {
                        pick = Some(Pick::Settings);
                    }
                    let inside = ui.min_rect().expand(6.0);
                    crate::dialogs::sheen(ui, &t, &slots[..slots.len() - 1], inside, 11);
                    let border = crate::dialogs::border_stroke(&t);
                    ui.painter().set(
                        slots[slots.len() - 1],
                        egui::Shape::Rect(egui::epaint::RectShape::new(
                            inside.expand(border.width),
                            egui::CornerRadius::same(12),
                            egui::Color32::TRANSPARENT,
                            border,
                            egui::StrokeKind::Inside,
                        )),
                    );
                });
            });
        let mut close = true;
        match pick {
            Some(Pick::Reset) => self.chart.reset_view(),
            Some(Pick::Copy(text)) => ctx.copy_text(text),
            Some(Pick::Paste) => self.paste_drawings(),
            Some(Pick::Alert(p)) => self.open_alert_at(p),
            Some(Pick::Drawings) => {
                self.chart.push_undo();
                self.chart.drawings.clear();
                self.chart.drawings_changed += 1;
                self.chart_ui.draw.select(None);
            }
            Some(Pick::Studies) if !armed => {
                ctx.data_mut(|d| d.insert_temp(armed_id, true));
                close = false;
            }
            Some(Pick::Studies) => {
                let uids: Vec<u64> = self.chart.studies.iter().map(|s| s.uid).collect();
                for uid in uids {
                    self.chart.remove_study(uid);
                }
            }
            Some(Pick::Window) => self.open_chart_window(),
            Some(Pick::Bar(p)) => {
                if let Some(k) = self.active_window() {
                    self.toggle_window_bar(k, p);
                }
            }
            Some(Pick::Settings) => {
                self.modal = Some(Modal::ChartSettings(crate::dialogs::ChartSettings::new(self)));
            }
            None => {
                let outside = ctx
                    .input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten())
                    .is_some_and(|p| !area.response.rect.contains(p));
                close = outside || ctx.input(|i| i.key_pressed(egui::Key::Escape));
            }
        }
        if close {
            self.chart_menu = None;
            ctx.data_mut(|d| d.remove::<bool>(armed_id));
        }
    }

    /// An alert line's menu: edit or delete the alert, and the look of
    /// every alert line (colour, width, style; saved with the chart).
    fn alert_line_menu(&mut self, ctx: &egui::Context) {
        let Some((chart, id, pos)) = self.alert_menu else {
            return;
        };
        let alert = self
            .alerts
            .list
            .iter()
            .find(|(a, _)| a.id == id)
            .map(|(a, _)| a.clone());
        let (Some(alert), true) = (alert, chart == self.chart.id) else {
            self.alert_menu = None;
            return;
        };
        let t = self.t();
        let mut style = self.chart.style.clone();
        let (mut close, mut edit, mut delete) = (false, false, false);
        let area = egui::Area::new(egui::Id::new("alert-line-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    use crate::icons::ph;
                    use crate::widgets as w;
                    ui.set_width(220.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if w::menu_item(ui, &t, Some(ph::PENCIL_SIMPLE), tr("Edit alert"), "", false).clicked() {
                        edit = true;
                    }
                    if w::menu_item(ui, &t, Some(ph::TRASH), tr("Delete alert"), "", false).clicked() {
                        delete = true;
                    }
                    w::menu_rule(ui, &t);
                    ui.add_space(4.0);
                    // The look, in a row as on the drawing bar (no lists here:
                    // the colour picker is this menu's one popup).
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.add_space(6.0);
                        crate::dialogs::color::color_button(ui, &t, &mut style.alert_color);
                        w::vdivider(ui, &t);
                        for (s, glyph, tip) in [
                            (LineStyle::Solid, ph::MINUS, tr("Solid")),
                            (LineStyle::Dashed, ph::DOTS_THREE, tr("Dashed")),
                            (LineStyle::Dotted, ph::DOTS_SIX, tr("Dotted")),
                        ] {
                            if w::tool_button(ui, &t, glyph, tip, style.alert_style == s, 28.0).clicked() {
                                style.alert_style = s;
                            }
                        }
                        w::vdivider(ui, &t);
                        // The width as text, at the menu's size (a tool
                        // button's glyph size is for icons).
                        let (_, resp) = ui.allocate_exact_size(egui::vec2(40.0, 28.0), egui::Sense::click());
                        let resp = w::tool_button_look(ui, &t, resp, "", tr("Line width"), false);
                        ui.painter().text(
                            resp.rect.center(),
                            egui::Align2::CENTER_CENTER,
                            trf!("{}px", style.alert_width),
                            crate::theme::regular(12.5),
                            crate::motion::lerp_color(t.text2, t.text, crate::motion::hover(&resp)),
                        );
                        if resp.clicked() {
                            style.alert_width = style.alert_width % 4 + 1;
                        }
                    });
                    ui.add_space(4.0);
                });
            });
        if style != self.chart.style {
            self.chart.style = style;
        }
        if edit {
            self.open_alert_dialog(Some(alert));
            close = true;
        } else if delete {
            self.delete_alert(id);
            close = true;
        }
        // A press closes it only when it lands on a layer under the menu
        // (the chart, a panel). The menu's own buttons, the colour picker
        // and any tooltip are layers at its order or above, so a press there
        // (even in the frame a popup opens or a tooltip fades) keeps it.
        let clicked_outside = ctx
            .input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten())
            .is_some_and(|p| {
                !area.response.rect.contains(p)
                    && ctx
                        .layer_id_at(p)
                        .is_none_or(|l| l != area.response.layer_id && l.order < egui::Order::Foreground)
            })
            && !egui::Popup::is_any_open(ctx);
        if close || clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.alert_menu = None;
        }
    }

    /// `drawings:<set>`: the newer tools placed on the chart's swings.
    fn still_new_drawings(&mut self, spec: &str) {
        use crate::chart::draw::Anchor;
        let bars = &self.chart.bars;
        let n = bars.len();
        // Swing highs and lows over the last 120 bars, alternating.
        let from = n.saturating_sub(120);
        let mut piv: Vec<(usize, f64, bool)> = Vec::new();
        for i in from + 3..n - 3 {
            let win = &bars[i - 3..=i + 3];
            let hi = win.iter().all(|b| b.high <= bars[i].high);
            let lo = win.iter().all(|b| b.low >= bars[i].low);
            for (is, p, high) in [(hi, bars[i].high, true), (lo, bars[i].low, false)] {
                if !is {
                    continue;
                }
                match piv.last_mut() {
                    Some(l) if l.2 == high => {
                        if (high && p > l.1) || (!high && p < l.1) {
                            *l = (i, p, high);
                        }
                    }
                    _ => piv.push((i, p, high)),
                }
            }
        }
        let at = |k: usize| Anchor {
            t: bars[n - k].time,
            p: bars[n - k].close,
        };
        let pv = |k: usize| {
            let (i, p, _) = piv[piv.len().saturating_sub(k).min(piv.len() - 1)];
            Anchor { t: bars[i].time, p }
        };
        let mk = |tool: Tool, pts: Vec<Anchor>| Drawing {
            id: 0,
            tool,
            pts,
            style: DrawStyle::for_tool(tool),
            text: String::new(),
            locked: false,
            hidden: false,
            visible_on: None,
            group: None,
        };
        let (set, select) = spec.split_once(':').map_or((spec, false), |(s, m)| (s, m == "select"));
        let mut list = match set {
            "lines" => {
                let mut trend = mk(Tool::TrendLine, vec![pv(6), pv(2)]);
                trend.style.stats = true;
                let (a, b) = (pv(5), pv(3));
                let flat = mk(Tool::FlatTopBottom, vec![a, b, Anchor { t: a.t, p: pv(4).p }]);
                vec![mk(Tool::RegressionTrend, vec![at(110), at(30)]), flat, trend]
            }
            "fork" if piv.len() >= 3 => {
                // As a new one is drawn: TradingView's look.
                let f = mk(Tool::Pitchfork, vec![pv(5), pv(4), pv(3)]);
                let tz = mk(Tool::FibTimeZone, vec![at(118), at(112)]);
                vec![tz, f]
            }
            "patterns" if piv.len() >= 7 => vec![
                mk(Tool::ElliottImpulse, (1..=6).rev().map(pv).collect()),
                mk(Tool::Abcd, (1..=4).rev().map(|k| pv(k + 8)).collect()),
                mk(Tool::HeadShoulders, (1..=7).rev().map(|k| pv(k + 3)).collect()),
            ],
            // An impulse and the correction that follows it.
            "elliott" if piv.len() >= 10 => vec![
                mk(Tool::ElliottImpulse, (5..=10).rev().map(pv).collect()),
                mk(Tool::ElliottCorrection, (2..=5).rev().map(pv).collect()),
            ],
            // A harmonic pattern, then an Elliott triangle.
            "harmonic" if piv.len() >= 10 => vec![
                mk(Tool::Xabcd, (6..=10).rev().map(pv).collect()),
                mk(Tool::ElliottTriangle, (1..=6).rev().map(pv).collect()),
            ],
            "notes" => {
                let mut c = mk(
                    Tool::Callout,
                    vec![
                        pv(2),
                        Anchor {
                            t: at(30).t,
                            p: pv(2).p * 1.02,
                        },
                    ],
                );
                c.text = "Failed breakout".into();
                let hl = mk(
                    Tool::Highlighter,
                    (60..=90)
                        .rev()
                        .step_by(3)
                        .map(|k| Anchor {
                            t: at(k).t,
                            p: bars[n - k].high,
                        })
                        .collect(),
                );
                vec![hl, c, mk(Tool::PriceLabel, vec![pv(1)])]
            }
            _ => Vec::new(),
        };
        if set == "patterns" && list.len() == 3 {
            list[0].style.color = opentern_series::Rgba::hex(0xFF9800);
        }
        for mut d in list {
            d.id = self.chart.next_drawing_id();
            self.chart.drawings.push(d);
        }
        self.chart.drawings_changed += 1;
        if select {
            self.chart_ui.draw.select(self.chart.drawings.last().map(|d| d.id));
        }
    }

    /// Screenshot samples, once bars are in: drawings with text, alerts as
    /// lines.
    /// The stills of the alert dialog's change in % and watchlist, the
    /// editor's completions, Find and table, and the Debug tab.
    fn still_feature_now(&mut self, what: &str) {
        const SAMPLE: &str = "//@version=6\nindicator(\"Momentum\")\nfastLen = input.int(9)\nslowLen = input.int(21)\nfast = ta.ema(close, fastLen)\nslow = ta.ema(close, slowLen)\nvar int crosses = 0\nif ta.cross(fast, slow)\n    crosses += 1\nspread = fast - slow\nrising = spread > spread[1]\nplot(spread)\nplot(ta.sm";
        match what {
            "complete:focus" => self.still_complete_focus(),
            "find:now" | "find:replace:now" | "find:line:now" => self.still_find(what),
            t if t.starts_with("table") => {
                if self.still_table(t) {
                    self.still_feature = Some(t.to_string());
                }
            }
            "alert:move" | "alert:list" => {
                self.open_alert_dialog(None);
                if let Some(crate::dialogs::Modal::Alert(f)) = &mut self.modal {
                    f.still_move(what == "alert:list");
                }
            }
            "alert:intervals" | "alert:intervals:price" => {
                self.open_alert_dialog(None);
                if let Some(crate::dialogs::Modal::Alert(f)) = &mut self.modal {
                    f.still_intervals(what.ends_with(":price"));
                }
            }
            w if w.starts_with("alert:conditions:") => {
                let last = self.chart.bars.last().map_or(0.0, |b| b.close);
                self.add_horizontal_line((last * 101.0).round() / 100.0);
                self.chart_ui.draw.select(None);
                self.open_alert_dialog(None);
                if let Some(crate::dialogs::Modal::Alert(f)) = &mut self.modal {
                    f.still_rows(w["alert:conditions:".len()..].parse().unwrap_or(2));
                }
            }
            // The Alerts panel with alerts on one and on three conditions,
            // their prices on the scale.
            "alerts:several" => {
                let last = self.chart.bars.last().map_or(0.0, |b| b.close);
                self.add_horizontal_line((last * 101.0).round() / 100.0);
                self.chart_ui.draw.select(None);
                self.layout.widget = Some(crate::shell::Widget::Alerts);
                for (n, message) in [(1, ""), (3, ""), (4, "Breakout with room to run")] {
                    self.open_alert_dialog(None);
                    if let Some(crate::dialogs::Modal::Alert(mut f)) = self.modal.take() {
                        f.still_rows(n);
                        if let Ok(mut a) = f.build(self) {
                            a.message = message.into();
                            if let Some(opentern_engine::alerts::Condition::Plot { value, .. }) = a.part_mut(0) {
                                *value = Some(90.0);
                            }
                            for k in 0..a.parts() {
                                if let Some(opentern_engine::alerts::Condition::Price { value, .. }) = a.part_mut(k) {
                                    *value = (last * 100.3).round() / 100.0;
                                }
                            }
                            self.save_alert(a);
                        }
                    }
                }
            }
            _ => {
                let dir = self.scripts_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(dir.join("momentum.pine"), SAMPLE.trim_end_matches("\nplot(ta.sm"));
                self.open_in_editor("momentum.pine");
                self.layout.tab = Some(crate::shell::Tab::Editor);
                self.layout.panel_h = self.layout.panel_h.max(430.0);
                if what == "debug" {
                    self.debug_script();
                } else if what.starts_with("find") {
                    self.still_feature = Some(format!("{what}:now"));
                } else if let Some(d) = self.editor.docs.get_mut(self.editor.active) {
                    d.text = SAMPLE.into();
                    // Into the code once it's on screen (a few frames on).
                    self.still_feature = Some("complete:focus".into());
                }
            }
        }
    }

    /// The completions still, once the code is on screen: the cursor at
    /// the end, the code focused, the list open (asked every frame: it's
    /// for a screenshot).
    fn still_complete_focus(&mut self) {
        if let Some(d) = self.editor.docs.get_mut(self.editor.active) {
            let id = egui::Id::new(("code", d.key.as_str()));
            let end = d.text.chars().count();
            let mut state = egui::TextEdit::load_state(&self.egui_ctx, id).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(end))));
            state.store(&self.egui_ctx, id);
            self.egui_ctx.memory_mut(|m| m.request_focus(id));
            if self.editor.complete.is_none() {
                self.editor.complete = crate::complete::suggest(&d.text, end, crate::scripting::Lang::Pine, false)
                    .map(|p| (d.key.clone(), p));
            }
        }
        self.still_feature = Some("complete:focus".into());
    }

    /// `OPENTERN_STILL=ext-hours:<pre|after|night>`: every chart on a US stock
    /// in those hours, whatever the time. `:off` without their name, `:colors`
    /// with both colours picked, `:black` on a black canvas with black behind
    /// the bars (issue #187), `:ext` with their bars.
    fn still_ext_hours(&mut self, spec: &str) {
        use opentern_core::calendar::Extended;
        use opentern_series::Rgba;
        let has = |p: &str| spec.split(':').any(|x| x == p);
        let session = if has("pre") {
            Extended::Pre
        } else if has("after") {
            Extended::Post
        } else {
            Extended::Night
        };
        let ids = ["NASDAQ:AAPL", "NASDAQ:NVDA", "AMEX:SPY", "NASDAQ:QQQ"];
        let mut k = 0;
        let theme = self.theme.current;
        self.each_chart(|a| {
            a.open_symbol(Symbol::bare(ids[k % ids.len()]));
            k += 1;
            a.chart.still_session = Some(session);
            let mut s = a.chart.style.clone();
            s.follow_theme(&theme);
            s.show_session = !has("off");
            if has("colors") {
                s.pre_market_color = Some(Rgba::hex(0x26C6DA));
                s.after_hours_color = Some(Rgba::hex(0xE91E63));
                s.overnight_color = Some(Rgba::hex(0x7CB342));
                s.pre_market_label_color = Some(Rgba::hex(0xFFEB3B));
                s.after_hours_label_color = Some(Rgba::hex(0x00897B));
                s.overnight_label_color = Some(Rgba::hex(0xFF7043));
            }
            if has("black") {
                let black = Some(Rgba::hex(0x000000));
                s.background = black;
                s.pre_market_color = black;
                s.after_hours_color = black;
                s.overnight_color = black;
            }
            a.set_chart_style(s);
            a.set_ext(has("ext"));
        });
    }

    fn still_samples(&mut self) {
        use crate::chart::draw::{Along, Anchor, Side, TextAt};
        if let Some(what) = self.still_feature.take() {
            self.still_feature_now(&what);
        }
        if let Some(spec) = self.still_drawings.take() {
            self.still_new_drawings(&spec);
        }
        if let Some(mode) = self.still_text.take() {
            let n = self.chart.bars.len();
            let b = |k: usize| &self.chart.bars[n - k];
            let (lo, hi) = (b(70).low, b(10).high);
            let mk = |tool: Tool, pts: Vec<Anchor>, text: &str| Drawing {
                id: 0,
                tool,
                pts,
                style: DrawStyle::for_tool(tool),
                text: if mode == "emoji" {
                    format!("🟢 {text} 🚀")
                } else {
                    text.into()
                },
                locked: false,
                hidden: false,
                visible_on: None,
                group: None,
            };
            let mut list = vec![
                mk(
                    Tool::TrendLine,
                    vec![Anchor { t: b(70).time, p: lo }, Anchor { t: b(20).time, p: hi }],
                    "Support",
                ),
                mk(Tool::HorizontalLine, vec![Anchor { t: b(5).time, p: hi }], "Resistance"),
                mk(Tool::VerticalLine, vec![Anchor { t: b(40).time, p: lo }], "FOMC"),
                mk(
                    Tool::Rectangle,
                    vec![
                        Anchor {
                            t: b(60).time,
                            p: lo + (hi - lo) * 0.3,
                        },
                        Anchor { t: b(45).time, p: lo },
                    ],
                    "Demand",
                ),
                mk(
                    Tool::Text,
                    vec![Anchor {
                        t: b(35).time,
                        p: lo + (hi - lo) * 0.45,
                    }],
                    "Breakout",
                ),
            ];
            list[2].style.text_at = Some(TextAt {
                along: Along::End,
                side: Side::On,
            });
            list[3].style.text_at = Some(TextAt {
                along: Along::Middle,
                side: Side::On,
            });
            // Each its own colour, as a trader marks up a chart.
            use opentern_series::Rgba;
            for (d, c) in list.iter_mut().zip([0x00C389, 0xFF4D6A, 0x9B7BFF, 0xFFB020, 0x4DA3FF]) {
                d.style.color = Rgba::hex(c);
                d.style.fill = Rgba::hex(c).transp(85);
            }
            list[3].style.italic = true;
            list[3].style.text_color = Some(Rgba::hex(0xFFB020));
            list[4].style.font = 22;
            list[4].style.bold = true;
            list[4].style.angle = -28.0;
            // Several lines, and text kept to a width.
            if mode.starts_with("wrap") {
                let long = "Swept the lows, then closed back above. Watching for a retest before adding.";
                let mut call = mk(
                    Tool::Callout,
                    vec![
                        Anchor {
                            t: b(62).time,
                            p: b(62).low,
                        },
                        Anchor {
                            t: b(44).time,
                            p: lo + (hi - lo) * 0.1,
                        },
                    ],
                    long,
                );
                call.style.wrap = Some(13.0);
                let mut note = mk(
                    Tool::Text,
                    vec![Anchor {
                        t: b(34).time,
                        p: lo + (hi - lo) * 0.42,
                    }],
                    "Plan\nEntry on the retest\nStop under the low",
                );
                note.style.font = 16;
                let mut line = list.swap_remove(0);
                line.text = "Support\nheld twice".into();
                list = vec![line, note, call];
                if mode == "wrap:text" {
                    list.swap(1, 2);
                }
            }
            for mut d in list {
                d.id = self.chart.next_drawing_id();
                self.chart.drawings.push(d);
            }
            self.chart.drawings_changed += 1;
            let ids: Vec<u64> = self.chart.drawings.iter().map(|d| d.id).collect();
            match mode.as_str() {
                "select" | "wrap" | "wrap:text" => self.chart_ui.draw.select(ids.last().copied()),
                "several" => {
                    self.chart_ui.draw.select(Some(ids[0]));
                    self.chart_ui.draw.also = ids[1..3].to_vec();
                }
                "panel" | "box" => {
                    let k = if mode == "box" { 3 } else { 0 };
                    if mode == "box" {
                        let d = &mut self.chart.drawings[k];
                        d.set_color(d.style.color.transp(100));
                    }
                    self.chart_ui.draw.select(Some(ids[k]));
                    self.egui_ctx
                        .data_mut(|m| m.insert_temp(egui::Id::new("drawing-text-open"), ids[k]));
                }
                _ => {}
            }
        }
        if let Some(mode) = self.still_workspaces.take() {
            let starter = opentern_core::starter_watchlist();
            let pick = |t: &str| starter.iter().find(|s| s.ticker() == t).cloned();
            for (ticker, name) in [("ETHUSDT", None), ("NIFTY", None), ("AAPL", Some("Swing ideas"))] {
                let Some(sym) = pick(ticker) else { continue };
                let mut st = self.chart.state();
                st.symbol = sym;
                self.ws.list.push(crate::workspaces::Ws {
                    name: name.map(str::to_string),
                    saved: Some(crate::multi::LayoutState {
                        version: 2,
                        grid: crate::multi::Grid::One,
                        sync: Default::default(),
                        active: 0,
                        cells: None,
                        charts: vec![st],
                        windows: Vec::new(),
                        drawings: None,
                    }),
                    layout_id: self.layout_id,
                    layout_name: self.layout_name.clone(),
                    clean: None,
                    work: None,
                });
            }
            if mode == "many" {
                // A row too long for the window: it scrolls.
                for _ in 0..9 {
                    let st = self.chart.state();
                    self.ws.list.push(crate::workspaces::Ws {
                        name: None,
                        saved: Some(crate::multi::LayoutState {
                            version: 2,
                            grid: crate::multi::Grid::One,
                            sync: Default::default(),
                            active: 0,
                            cells: None,
                            charts: vec![st],
                            windows: Vec::new(),
                            drawings: None,
                        }),
                        layout_id: self.layout_id,
                        layout_name: self.layout_name.clone(),
                        clean: None,
                        work: None,
                    });
                }
                self.switch_workspace(self.ws.list.len() - 1);
            }
            match mode.as_str() {
                "rename" => self.start_rename(0),
                "new" => self.new_workspace(),
                "blank" => self.add_blank_workspace(),
                _ => {}
            }
        }
        if let Some(own) = self.still_scale_menu
            && !self.chart.bars.is_empty()
            && let Some(pane) = self.chart.panes.get(usize::from(own)).map(|p| p.id)
        {
            self.still_scale_menu = None;
            // (An indicator's, already on log.)
            let y = if own {
                self.chart.toggle_pane_log(pane);
                self.chart_ui.main_rect.bottom() + 20.0
            } else {
                self.grid_rect.top() + 160.0
            };
            self.scale_menu = Some((self.chart.id, pane, egui::pos2(self.grid_rect.right() - 30.0, y)));
        }
        if self.still_paper && self.last_price(&self.chart.symbol.id.clone()).is_some() && !self.chart.bars.is_empty() {
            self.still_paper = false;
            match self.paper.clock {
                Some(_) => self.still_paper_waits(),
                None => self.still_paper_lines(),
            }
        }
        if self.still_legend_interval
            && !self.chart.bars.is_empty()
            && let Some(r) = self.egui_ctx.read_response(egui::Id::new(("legend-tf", self.chart.id)))
        {
            self.still_legend_interval = false;
            self.interval_menu = Some((self.chart.id, r.rect));
        }
        if self.still_chart_menu
            && let Some(b) = self.chart.bars.last()
        {
            self.still_chart_menu = false;
            let at = self.grid_rect.center() - egui::vec2(120.0, 120.0);
            self.chart_menu = Some((self.chart.id, at, Some(b.close)));
        }
        if self.still_alert_menu
            && let Some(a) = self.chart.alerts.first()
        {
            self.still_alert_menu = false;
            self.alert_menu = Some((self.chart.id, a.id.0, self.grid_rect.center()));
        }
        if let Some(id) = &self.still_select
            && let Some(uid) = self
                .chart
                .studies
                .iter()
                .find(|s| s.meta().id == id.as_str())
                .map(|s| s.uid)
        {
            self.still_select = None;
            self.chart_ui.input_markers.select(Some(uid));
        }
        if std::mem::take(&mut self.still_alerts) {
            use opentern_engine::alerts::{Alert, Condition, Op};
            if std::mem::take(&mut self.still_alert_lines) {
                self.chart.style.alert_lines = true;
            }
            let last = self.chart.bars.last().map_or(0.0, |b| b.close);
            for (name, k) in [("", 1.04), ("Take profit", 0.95)] {
                self.save_alert(Alert {
                    name: name.into(),
                    symbol: self.chart.symbol.id.clone(),
                    condition: Condition::Price {
                        op: Op::Crossing,
                        value: (last * k).round(),
                    },
                    active: true,
                    ..Alert::default()
                });
            }
        }
    }

    /// A horizontal line at `price` on the active chart, in the style new
    /// ones get, selected (as if drawn with the tool).
    pub(crate) fn add_horizontal_line(&mut self, price: f64) {
        let tool = Tool::HorizontalLine;
        let Some(t) = self.chart.bars.last().map(|b| b.time) else {
            return;
        };
        let style = self
            .draw_styles
            .get(&tool)
            .cloned()
            .unwrap_or_else(|| DrawStyle::for_tool(tool));
        let id = self.chart.next_drawing_id();
        self.chart.push_undo();
        self.chart.drawings.push(Drawing {
            id,
            tool,
            pts: vec![crate::chart::draw::Anchor { t, p: price }],
            style,
            text: String::new(),
            locked: false,
            hidden: false,
            visible_on: None,
            group: None,
        });
        self.chart.drawings_changed += 1;
        self.chart_ui.draw.select(Some(id));
    }

    /// A compared symbol's options: where it goes, hide, remove.
    fn compare_menu(&mut self, ctx: &egui::Context) {
        let Some((i, pos)) = self.compare_menu else { return };
        let Some(c) = self.chart.compares.get(i) else {
            self.compare_menu = None;
            return;
        };
        let (mode, visible) = (c.mode, c.visible);
        let t = self.t();
        let mut close = false;
        let area = egui::Area::new(egui::Id::new("compare-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(210.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    use crate::chart::CompareMode as M;
                    use crate::icons::ph;
                    use crate::widgets as w;
                    w::menu_heading(ui, &t, tr("SCALE"));
                    for (m, icon) in [
                        (M::Percent, ph::PERCENT),
                        (M::Scale, ph::ARROWS_DOWN_UP),
                        (M::Pane, ph::ROWS),
                    ] {
                        if w::menu_item(ui, &t, Some(icon), tr(m.label()), "", mode == m).clicked() {
                            self.chart.set_compare_mode(i, m);
                            close = true;
                        }
                    }
                    w::menu_rule(ui, &t);
                    let (icon, label) = if visible {
                        (ph::EYE_SLASH, tr("Hide"))
                    } else {
                        (ph::EYE, tr("Show"))
                    };
                    if w::menu_item(ui, &t, Some(icon), label, "", false).clicked() {
                        self.chart.compares[i].visible = !visible;
                        self.chart.touch();
                        close = true;
                    }
                    if w::menu_danger(ui, &t, Some(ph::TRASH), tr("Remove")).clicked() {
                        self.remove_compare(i);
                        close = true;
                    }
                });
            });
        let clicked_outside = ctx.input(|i| i.pointer.any_pressed())
            && !area.response.contains_pointer()
            && !ctx.input(|i| i.pointer.any_down() && area.response.hovered());
        if close || clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.compare_menu = None;
        }
    }

    /// The small menu from a legend row's "…" button.
    fn study_menu(&mut self, ctx: &egui::Context) {
        let Some((uid, pos)) = self.study_menu else { return };
        let Some(meta) = self.chart.studies.iter().find(|s| s.uid == uid).map(|s| s.meta()) else {
            self.study_menu = None;
            return;
        };
        let t = self.t();
        let mut close = false;
        let mut sub_rect: Option<egui::Rect> = None;
        // A menu popup, so Move to's nested menu stays open while the
        // pointer goes into it (under a plain area it closed).
        let area = egui::Popup::new(
            egui::Id::new("study-menu"),
            ctx.clone(),
            pos,
            egui::LayerId::background(),
        )
        .kind(egui::PopupKind::Menu)
        .open(true)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(0.0)
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .frame(egui::Frame::NONE)
        .show(|ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_width(210.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                use crate::icons::ph;
                use crate::widgets as w;
                if w::menu_item(ui, &t, Some(ph::GEAR_SIX), tr("Settings"), "", false).clicked() {
                    self.chart_actions(vec![Action::StudySettings(uid)]);
                    close = true;
                }
                if w::menu_item(ui, &t, Some(ph::FLOPPY_DISK), tr("Save as default"), "", false).clicked() {
                    if let Some(s) = self.chart.studies.iter().find(|s| s.uid == uid) {
                        let (i, l) = (s.inst.inputs.clone(), s.look.clone());
                        self.save_study_default(meta, &i, &l);
                    }
                    close = true;
                }
                if w::menu_item(
                    ui,
                    &t,
                    Some(ph::ARROW_COUNTER_CLOCKWISE),
                    tr("Reset settings"),
                    "",
                    false,
                )
                .clicked()
                {
                    let (i, l) = self.study_defaults(meta);
                    self.chart.set_inputs(uid, &i);
                    if let Some(s) = self.chart.study_mut(uid) {
                        s.look = l;
                    }
                    close = true;
                }
                if crate::chart::input_markers::has_markers(meta)
                    && w::menu_item(ui, &t, Some(ph::CROSSHAIR), tr("Reset points"), "", false).clicked()
                    && let Some(study) = self.chart.studies.iter().find(|s| s.uid == uid)
                {
                    self.chart_ui.input_markers.reset(study);
                    close = true;
                }
                if Self::has_source(meta.id)
                    && w::menu_item(ui, &t, Some(ph::CODE), tr("Source code"), "", false).clicked()
                {
                    self.open_study_source(uid);
                    close = true;
                }
                // Move to: another pane, a new one, or the price chart.
                let moves = self.chart.moves(uid);
                if !moves.is_empty() {
                    use crate::chart::MoveTo;
                    let above_main = self
                        .chart
                        .studies
                        .iter()
                        .find(|s| s.uid == uid)
                        .and_then(|s| self.chart.panes.iter().position(|p| p.id == s.pane))
                        == Some(1);
                    let picked = w::submenu(ui, &t, Some(ph::ROWS), tr("Move to"), 180.0, |ui| {
                        let mut pick = None;
                        for m in &moves {
                            let label = match m {
                                MoveTo::Above if above_main => tr("Main chart"),
                                MoveTo::Above => tr("Pane above"),
                                MoveTo::Below => tr("Pane below"),
                                MoveTo::NewAbove => tr("New pane above"),
                                MoveTo::NewBelow => tr("New pane below"),
                            };
                            if w::menu_item(ui, &t, None, label, "", false).clicked() {
                                pick = Some(*m);
                            }
                        }
                        sub_rect = Some(ui.min_rect().expand(8.0));
                        pick
                    });
                    if let Some(Some(to)) = picked {
                        self.chart.move_study(uid, to);
                        close = true;
                    }
                }
                w::menu_rule(ui, &t);
                if w::menu_danger(ui, &t, Some(ph::TRASH), tr("Remove")).clicked() {
                    self.chart.remove_study(uid);
                    close = true;
                }
            });
        });
        // A press in the open Move to menu isn't outside.
        let in_sub = ctx
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|p| sub_rect.is_some_and(|r| r.contains(p)));
        let (on_menu, hovered) = area.as_ref().map_or((false, false), |a| {
            (a.response.contains_pointer(), a.response.hovered())
        });
        let clicked_outside = ctx.input(|i| i.pointer.any_pressed())
            && !on_menu
            && !in_sub
            && !ctx.input(|i| i.pointer.any_down() && hovered);
        if close || clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.study_menu = None;
        }
    }

    fn poll_data(&mut self) {
        self.poll_events();
        if self.demo {
            return;
        }
        // A symbol on a chart shows the chart's price in the watchlist too
        // (`chart_price`). Only once the chart is live: a chart just opened
        // shows the cached bars first, and their last close is old (it
        // flashed in the watchlist).
        let mut moved = Vec::new();
        for c in crate::desk::charts(&self.chart, &self.slots, &self.desks)
            .filter(|c| c.status == opentern_data::hub::Status::Live)
        {
            if let (Some(p), Some(q)) = (c.last_price(), self.quotes.get_mut(&c.symbol.id))
                && q.0 != p
            {
                q.0 = p;
                moved.push((c.symbol.id.clone(), p, q.1));
            }
        }
        for (id, last, prev) in moved {
            self.spread_quote(&id, last, prev);
        }
    }

    /// Whether a paper order, a position or an alert goes by prices.
    fn watches_prices(&self) -> bool {
        let paper = std::iter::once(&self.paper.account).chain(&self.paper.others);
        self.alerts.goes_by_price()
            || paper
                .into_iter()
                .any(|a| !a.orders.is_empty() || !a.positions.is_empty())
    }

    /// The prices so far, to the paper accounts and the price alerts.
    fn feed_prices(&mut self) {
        let symbols = self.paper_symbols();
        if self.feed_paper(&symbols) {
            self.save_paper();
        }
        self.check_alerts(true);
    }

    /// A symbol's latest price and previous close from the quote feed.
    pub(crate) fn on_quote(&mut self, id: String, last: f64, prev: f64) {
        self.quote_at.insert(id.clone(), std::time::Instant::now());
        if self.demo {
            self.quotes.insert(id, (last, prev));
            return;
        }
        // A symbol on a live chart has one price, the chart's: its own
        // feed is never behind the quotes, and the two arrive in no set
        // order. A late quote used to move the chart back and fire its
        // alerts (issue #46).
        let last = self.chart_price(&id).unwrap_or(last);
        self.indices_quote(&id, last, prev);
        self.spread_quote(&id, last, prev);
        self.quotes.insert(id, (last, prev));
    }

    fn poll_events(&mut self) {
        let events = self.hub.poll();
        self.take_events(events);
    }

    fn take_events(&mut self, events: Vec<Event>) {
        // Several prices of one symbol in a batch: paper orders and price
        // alerts see each, not only the newest (that one, once the batch is
        // in, in `run_logic`).
        let watched = self.watches_prices();
        let mut seen = crate::watcher::Priced::default();
        for e in events {
            if watched && seen.again(&e) {
                self.feed_prices();
            }
            // Sessions the alert watcher opened for itself.
            let Some(e) = self.alerts.watcher.apply(e) else {
                continue;
            };
            match e {
                Event::Extended { id, ext } => {
                    for c in crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks) {
                        if c.symbol.id == id {
                            c.extended = ext;
                        }
                    }
                    match ext {
                        Some(e) => self.extended.insert(id, e),
                        None => self.extended.remove(&id),
                    };
                }
                Event::Quote { id, last, prev, traded } => {
                    // (A session that hasn't begun yet: a daily bar dated
                    // today before the open says nothing.)
                    let traded = traded.filter(|t| *t <= self.paper.now());
                    self.paper.quoted.insert(id.clone(), (last, traded));
                    self.on_quote(id, last, prev)
                }
                Event::Replaced { from, to } => self.pair_replaced(from, to),
                // The legend reads `hub::is_delisted`; this only redraws it.
                Event::Delisted { .. } => self.egui_ctx.request_repaint(),
                Event::Funding { id, result } => {
                    for c in crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks) {
                        if c.symbol.id == id {
                            c.funding = result.as_ref().ok().map(|(r, t)| (id.clone(), *r, *t));
                        }
                    }
                }
                Event::Fetched {
                    seq,
                    symbol,
                    tf,
                    result,
                } => self.fetched(seq, &symbol, tf, result),
                e @ (Event::Hotlist { .. } | Event::News { .. }) => self.lists_event(e),
                Event::Overview { seq, market, result } => self.overview_event(seq, market, result),
                Event::OverviewPrices { seq, market, result } => self.overview_prices(seq, market, result),
                Event::Fundamentals { symbol, result, .. } => self.indices_fundamentals(&symbol, result),
                Event::Peek { quotes, .. } => {
                    if let Some(s) = self.modal.as_mut().and_then(Modal::search_mut) {
                        for (id, last, prev) in quotes {
                            s.peek.insert(id, (last, prev));
                        }
                    }
                }
                Event::Search { seq, results, done } if seq >= crate::listimport::IMPORT_BASE => {
                    if done {
                        self.import_found(seq, &results)
                    }
                }
                Event::Search { seq, results, done } if seq >= crate::claude::tools::SEARCH_BASE => {
                    if done {
                        self.claude_search_done(seq, results)
                    }
                }
                // What's known shows at once; the full answer replaces it.
                // Enter waits for the full one (`got`).
                Event::Search { seq, results, done } if seq == self.search_seq => match &mut self.modal {
                    Some(Modal::Index(e)) => e.results = results,
                    Some(m) => {
                        if let Some(s) = m.search_mut() {
                            s.results = results;
                            s.quick = seq;
                            if done {
                                s.got = seq;
                            }
                        }
                    }
                    None => {}
                },
                Event::Search { .. } => {}
                e @ (Event::Bars { chart, .. }
                | Event::Tick { chart, .. }
                | Event::Status { chart, .. }
                | Event::Loaded { chart, .. }
                | Event::Lot { chart, .. }
                | Event::Corporate { chart, .. }) => {
                    let mut charts = crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks);
                    if let Some(c) = charts.find(|c| c.id == chart || c.owns_compare(chart)) {
                        if c.id == chart {
                            c.apply_deferred(e);
                        } else {
                            c.apply_compare(e);
                        }
                    }
                }
            }
        }
        // The batch's ticks step each chart's studies once, and scripts'
        // runs that are back go up.
        for c in crate::desk::charts_mut(&mut self.chart, &mut self.slots, &mut self.desks) {
            c.settle();
            c.poll_jobs();
        }
    }

    /// One-off history arrived: for the screener, or a backtest over other
    /// symbols.
    fn fetched(&mut self, seq: u64, symbol: &str, _tf: Timeframe, result: Result<Vec<opentern_core::Bar>, String>) {
        if self.replay_fetched(seq, &result) {
        } else if seq >= crate::claude::analyst::FETCH_BASE {
            self.claude_fetched(seq, result);
        } else if seq >= crate::indices::SEQ_BASE {
            self.indices_fetched(symbol, result);
        } else if seq >= crate::seasonal::SEQ_BASE {
            self.each_desk(|a| a.seasonal_fetched(seq, symbol, result.clone()));
        } else if seq >= crate::onboarding::SEQ_BASE {
            self.onboarding_fetched(symbol, result);
        } else if seq >= crate::feeds::SEQ_BASE {
            self.feed_fetched(seq, result);
        } else if seq >= 1 << 41 {
            self.lab_fetched(seq, symbol, result);
        } else {
            self.each_desk(|a| a.screener_fetched(seq, symbol, result.clone()));
        }
    }

    /// The layout has to be written, though nothing changed since (saving it
    /// failed): tried again in a couple of seconds.
    pub(crate) fn save_due(&mut self) {
        self.saved = u64::MAX;
        self.last_save = Instant::now();
    }

    /// Saves the chart when it changed, at most every couple of seconds, and
    /// tries again what couldn't be saved.
    pub(crate) fn autosave(&mut self, force: bool) {
        self.saves.quiet = true;
        self.retry_saves(force);
        self.autosave_layout(force);
        self.saves.quiet = false;
    }

    fn autosave_layout(&mut self, force: bool) {
        let version = self.layout_version();
        if version == self.saved || (!force && self.last_save.elapsed() < Duration::from_secs(2)) {
            self.save_rows(force);
            return;
        }
        // What it's looking at is kept with the row, and an Untitled
        // workspace's charts whole.
        self.save_rows(true);
        if !self.layout_autosave || self.untitled() {
            self.saved = version;
            self.last_save = Instant::now();
            return;
        }
        if let Ok(j) = serde_json::to_string(&self.layout_state()) {
            let (id, name, json) = &self.saved_layout;
            if *id != self.layout_id || *name != self.layout_name || *json != j {
                let result = self.store.save_layout(self.layout_id, &self.layout_name, &j);
                if !self.saving(crate::saving::Unsaved::Layout, result.map_err(|e| e.to_string())) {
                    self.save_due();
                    return;
                }
                self.saved_layout = (self.layout_id, self.layout_name.clone(), j);
            }
            self.nothing_unsaved(crate::saving::Unsaved::Layout);
        }
        self.saved = version;
        self.last_save = Instant::now();
    }

    /// TradingView's keys: start typing for symbol search, `/` for
    /// indicators, Alt+R to reset the chart.
    pub(crate) fn shortcuts(&mut self, ctx: &egui::Context) {
        let pasted = self.paste_keys.follow(ctx);
        // A mouse button clicked on the chart (last frame), a text field
        // with the keyboard or not.
        if let Some(c) = self.chart_ui.click.take()
            && self.modal.is_none()
            && self.settings.is_none()
            && !self.asks_to_leave()
            && !self.desks.building
            && let Some(a) = self.keys.click_action(c, self.chart.replaying())
        {
            self.run_shortcut(ctx, a);
            return;
        }
        if self.modal.is_none()
            && self.study_menu.is_none()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && self.chart_ui.input_markers.cancel_placement()
        {
            return;
        }
        if self.modal.is_some() || self.asks_to_leave() || self.desks.building || ctx.egui_wants_keyboard_input() {
            return;
        }
        // Settings has the chart's place: Esc closes it, nothing else
        // applies; while a shortcut waits for its keys, they're its.
        if let Some(page) = &self.settings {
            if page.recording.is_some() {
                return;
            }
            // Esc that left a field (a rename, a key being typed) is the
            // field's: Settings stays.
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !self.typing_last {
                self.settings = None;
            }
            return;
        }
        // After a click in the agent panel (on a message, selecting its
        // text), typing goes on in its prompt box, not to symbol search.
        if self.claude.typing_home
            && self.claude.prompt_shown
            && self.widget_shows(crate::shell::Widget::Claude)
            && self.claude_type_on(ctx)
        {
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        // Text typed with Alt/Ctrl/Cmd held belongs to a shortcut (Alt+A,
        // Alt+T, …), not to symbol search.
        let chord = ctx.input(|i| i.modifiers.alt || i.modifiers.command || i.modifiers.ctrl);
        // While Claude waits for an answer, 1-3 answer it (claude/mod.rs).
        let asking = self.widget_shows(crate::shell::Widget::Claude) && self.claude.waiting();
        let mut events = events.into_iter();
        // Once a key opens a dialog, the rest of the frame's keys are the
        // dialog's: what was typed goes into it (several keys share a frame
        // when one runs slow), and none of them acts on the chart behind.
        let rest = |events: &mut std::vec::IntoIter<egui::Event>| -> String {
            events
                .filter_map(|e| match e {
                    egui::Event::Text(t) => Some(t),
                    _ => None,
                })
                .collect()
        };
        // (Not into a list that has the keyboard and pastes by itself.)
        if pasted && !crate::listnav::claims(ctx, &egui::Event::Paste(String::new())) {
            self.paste_key(ctx, None);
        }
        // A shortcut on a letter with only Shift (Shift F) also sends that
        // letter as text right after the key: it belongs to the shortcut, not
        // to symbol search. Keys that type nothing (F1 to F12) don't count, or
        // the next letter typed in the same frame would be lost.
        let mut shortcut_texts = 0u32;
        while let Some(e) = events.next() {
            // Keys for the list that has the keyboard (`listnav`).
            if crate::listnav::claims(ctx, &e) {
                continue;
            }
            match e {
                egui::Event::Text(_) if shortcut_texts > 0 => shortcut_texts -= 1,
                egui::Event::Text(_) if chord => {}
                egui::Event::Text(s) if asking && matches!(s.as_str(), "1" | "2" | "3") => {}
                egui::Event::Text(s) if s == "/" => {
                    let has = !self.store.favorites("indicator").is_empty();
                    let typed = rest(&mut events);
                    self.modal = Some(Modal::Indicators(crate::dialogs::Indicators::new(has).typed(&typed)));
                    break;
                }
                egui::Event::Text(s) if s.chars().all(|c| c.is_alphanumeric()) && !s.is_empty() => {
                    let first_digit = s.chars().next().is_some_and(|c| c.is_ascii_digit());
                    let typed = s + &rest(&mut events);
                    if first_digit {
                        // A number changes the interval, as on TradingView.
                        self.modal = Some(Modal::Interval(typed));
                    } else {
                        self.modal = Some(Modal::Symbol(crate::dialogs::SymbolSearch::new(&typed.to_uppercase())));
                    }
                    break;
                }
                // The shortcuts that can be changed (`keys.rs`).
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if self.editor_has_keys(crate::keys::Chord::new(key, modifiers)) => {}
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if self
                    .keys
                    .action(crate::keys::Chord::new(key, modifiers))
                    .is_some_and(|a| self.chart.replaying() || !crate::keys::Action::REPLAY.contains(&a)) =>
                {
                    let types = key.name().chars().count() == 1;
                    if types && !modifiers.command && !modifiers.alt && !modifiers.ctrl {
                        shortcut_texts += 1;
                    }
                    if let Some(a) = self.keys.action(crate::keys::Chord::new(key, modifiers)) {
                        self.run_shortcut(ctx, a);
                    }
                }
                egui::Event::Copy => {
                    self.copy_key(ctx, false);
                }
                egui::Event::Cut => {
                    self.copy_key(ctx, true);
                }
                egui::Event::Paste(text) => self.paste_key(ctx, Some(&text)),
                // Redo's second key, as in most apps, unless it's been
                // given to something.
                egui::Event::Key {
                    key: egui::Key::Z,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.command && modifiers.shift => {
                    self.run_shortcut(ctx, crate::keys::Action::Redo);
                }
                egui::Event::Key {
                    key: egui::Key::Delete | egui::Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    if self.chart_in_sight(ctx) {
                        self.drawing_menu = None;
                        self.delete_selected_drawing();
                    }
                }
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } if self.drawing_menu.is_some() => self.drawing_menu = None,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => {
                    self.chart_ui.draw.cancel();
                    self.pick_tool(Tool::Cross);
                }
                egui::Event::Key {
                    key: egui::Key::ArrowLeft,
                    pressed: true,
                    ..
                } => {
                    self.chart.view.right -= 1.0;
                    self.chart.moved_by_hand();
                }
                egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    pressed: true,
                    ..
                } => {
                    self.chart.view.right += 1.0;
                    self.chart.moved_by_hand();
                }
                _ => {}
            }
        }
    }

    /// Does what a changeable shortcut is for.
    fn run_shortcut(&mut self, ctx: &egui::Context, a: crate::keys::Action) {
        use crate::keys::Action;
        match a {
            Action::Alert => self.open_alert_dialog(None),
            Action::ResetView => self.chart.reset_view(),
            Action::GoToDate => self.go_to_open = true,
            Action::ReplayPlay => self.chart.replay_play(),
            Action::ReplayBack => {
                self.chart.replay_back();
            }
            Action::ReplayForward => {
                self.chart.replay_step();
            }
            Action::Snapshot => self.take_snapshot(crate::snapshot::Snap::Save),
            Action::Watch => self.watch_chart_symbol(),
            Action::Overview => {
                let open = self.overview_open();
                self.set_overview(!open);
            }
            Action::FullScreen => crate::titlebar::toggle_fullscreen(ctx, self.own_titlebar),
            // Not on a chart that's out of sight: nobody would see it change.
            Action::Undo | Action::Redo if !self.chart_in_sight(ctx) => {}
            Action::Undo => self.undo_step(),
            Action::Redo => self.redo_step(),
            Action::HideDrawings => self.layout.hide_drawings = !self.layout.hide_drawings,
            Action::Magnet => self.layout.magnet = !self.layout.magnet,
            Action::Show(shows) if self.chart_in_sight(ctx) => self.show_selected_on(shows),
            Action::Show(_) => {}
            Action::Duplicate if self.chart_in_sight(ctx) => self.duplicate_selected(),
            Action::Duplicate => {}
            Action::Hold(_) | Action::Editor(_) => {}
            Action::LogScale => self.toggle_log_scale(),
            Action::PercentScale => self.toggle_percent_scale(),
            Action::InvertScale => self.toggle_invert_scale(),
            Action::AutoScale => self.toggle_auto_scale(),
            Action::NextWorkspace => self.step_workspace(1),
            Action::PrevWorkspace => self.step_workspace(-1),
            Action::NewWorkspace => self.new_workspace(),
            Action::NextDesk => self.step_desk(1),
            Action::PrevDesk => self.step_desk(-1),
            Action::DeskWindow => self.open_desk_window(self.desks.current),
            Action::CloseWorkspace => self.close_workspace(self.ws.current),
            Action::ReopenWorkspace => self.reopen_workspace(),
            Action::Workspace(n) => self.switch_workspace(n as usize - 1),
            Action::NextLayout => self.step_layout(1),
            Action::PrevLayout => self.step_layout(-1),
            Action::ChartLeft => self.step_chart(-1, 0),
            Action::ChartRight => self.step_chart(1, 0),
            Action::ChartUp => self.step_chart(0, -1),
            Action::ChartDown => self.step_chart(0, 1),
            Action::MaximizeChart => self.toggle_maximized(),
            Action::Tool(tool) => {
                self.pick_tool(tool);
                // A one-point tool draws at the pointer straight away.
                self.chart_ui.draw.place_now = tool.points() == 1;
            }
        }
    }

    pub(crate) fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // No list has the keys while a dialog is up (`listnav`).
        crate::listnav::block(&ctx, self.modal.is_some());
        self.theme.tick(&ctx);
        theme::tick_scrollbars(&ctx);
        theme::fonts_made(&ctx);
        // The computer's fallback fonts were found: put them behind ours.
        if crate::sysfonts::take_ready() {
            theme::install_fonts(&ctx, &self.store.settings().font);
        }
        self.logos.poll(&ctx);
        self.follow_timezone();
        let now = ctx.input(|i| i.time);
        // The titlebar moves the window unless the workspace row (drawn
        // below, not during onboarding) has a pill or button there.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.titlebar_drag = true;
        }
        if self.onboarding.as_ref().is_some_and(|o| o.covers(now)) {
            self.onboarding(ui);
            return;
        }
        if self.chart.bars.len() > 100
            && let Some(m) = self.still_claude.take()
        {
            self.claude_load();
            self.claude.input = m;
            self.claude_send();
        }
        // (Once the window has the size it keeps.)
        if self.still_fade.is_some() && now < 3.0 {
            ctx.request_repaint();
        } else if let Some(name) = self.still_fade.take() {
            let (name, play) = match name.strip_suffix(":play") {
                Some(n) => (n, true),
                None => (&*name, false),
            };
            self.theme.hold = !play;
            self.theme.switch(&ctx, name);
        }
        if self.still_replay && self.chart.bars.len() > 1200 {
            self.still_replay = false;
            let n = self.chart.bars.len();
            self.chart.toggle_replay();
            self.chart.replay_from(n - 1161);
        }
        if let Some(on) = self.still_replays
            && self.chart.bars.len() > 300
            && self.with_slot(1, |a| a.chart.bars.len() > 300) == Some(true)
        {
            self.still_replays = None;
            self.replay_sync = on;
            // The demo's intervals are apart: the hours of these 5 minutes.
            let hour = self.with_slot(1, |a| a.chart.tf).unwrap_or(self.chart.tf);
            let hours = opentern_data::resample::resample_on(
                &self.chart.bars,
                hour,
                &jiff::tz::TimeZone::UTC,
                opentern_data::resample::Day::Midnight,
            );
            self.with_slot(1, |a| {
                a.chart.apply_deferred(opentern_data::Event::Bars {
                    chart: a.chart.id,
                    bars: hours,
                    complete: true,
                });
            });
            let n = self.chart.bars.len();
            self.chart.replay_from(n - 40);
            if !on {
                self.with_slot(1, |a| a.chart.replay_from(a.chart.bars.len() - 20));
            }
        }
        if self.still_price_menu
            && let Some(b) = self.chart.bars.last().copied()
            && self.chart_ui.main_rect.width() > 100.0
        {
            self.still_price_menu = false;
            let r = self.chart_ui.main_rect;
            self.price_menu = Some(PriceMenu {
                chart: self.chart.id,
                price: b.close,
                text: crate::format::price(b.close, self.chart.precision()),
                pos: egui::pos2(r.right(), r.center().y),
            });
        }
        if let Some(levels) = self.still_fib
            && self.chart.bars.len() > 80
        {
            self.still_fib = None;
            let n = self.chart.bars.len();
            let (a, b) = (self.chart.bars[n - 60], self.chart.bars[n - 12]);
            let id = self.chart.next_drawing_id();
            self.chart.drawings.push(Drawing {
                id,
                tool: Tool::FibRetracement,
                pts: vec![
                    crate::chart::draw::Anchor { t: a.time, p: a.low },
                    crate::chart::draw::Anchor { t: b.time, p: b.high },
                ],
                style: DrawStyle::for_tool(Tool::FibRetracement),
                text: String::new(),
                locked: false,
                hidden: false,
                visible_on: None,
                group: None,
            });
            self.chart_ui.draw.selected = Some(id);
            if levels {
                ctx.data_mut(|m| m.insert_temp(egui::Id::new("fib-levels-open"), id));
            }
        }
        if let Some((tool, panel)) = self.still_tool
            && self.chart.bars.len() > 80
        {
            self.still_tool = None;
            use crate::chart::draw::Anchor;
            let n = self.chart.bars.len();
            let (a, b) = (self.chart.bars[n - 45], self.chart.bars[n - 12]);
            let e = a.close;
            let pts = if tool == Tool::Rectangle {
                vec![
                    Anchor { t: a.time, p: e * 1.01 },
                    Anchor {
                        t: b.time,
                        p: e * 0.985,
                    },
                ]
            } else if tool == Tool::HorizontalLine {
                vec![Anchor { t: a.time, p: e }]
            } else if tool == Tool::TrendLine {
                vec![Anchor { t: a.time, p: e }, Anchor { t: b.time, p: b.close }]
            } else {
                vec![
                    Anchor { t: a.time, p: e },
                    Anchor { t: b.time, p: e * 1.03 },
                    Anchor {
                        t: b.time,
                        p: e * 0.985,
                    },
                ]
            };
            if std::mem::take(&mut self.still_under) {
                let id = self.chart.next_drawing_id();
                self.chart.drawings.push(Drawing {
                    id,
                    tool: Tool::HorizontalLine,
                    pts: vec![Anchor { t: a.time, p: e }],
                    style: DrawStyle::for_tool(Tool::HorizontalLine),
                    text: String::new(),
                    locked: false,
                    hidden: false,
                    visible_on: None,
                    group: None,
                });
            }
            let id = self.chart.next_drawing_id();
            self.chart.drawings.push(Drawing {
                id,
                tool,
                pts,
                style: DrawStyle::for_tool(tool),
                text: String::new(),
                locked: false,
                hidden: false,
                visible_on: None,
                group: None,
            });
            self.chart_ui.draw.selected = Some(id);
            if std::mem::take(&mut self.still_drag) {
                self.chart_ui.draw.hold_for_still(id);
            }
            if panel {
                let key = match tool {
                    Tool::TrendLine => "drawing-coords-open",
                    Tool::Rectangle => {
                        // Kept to this interval and below, its panel open.
                        let tf = self.chart.tf;
                        if let Some(d) = self.chart.drawings.last_mut() {
                            d.visible_on = crate::chart::draw::Visibility::and_below(tf).or_all();
                        }
                        ctx.data_mut(|m| m.insert_temp(egui::Id::new("drawing-visibility-tf"), tf));
                        "drawing-visibility-open"
                    }
                    _ => "fib-levels-open",
                };
                ctx.data_mut(|m| m.insert_temp(egui::Id::new(key), id));
            }
        }
        if self.still_groups && self.chart.bars.len() > 80 {
            self.still_groups = false;
            let n = self.chart.bars.len();
            let mut ids = Vec::new();
            for (k, tool) in [
                Tool::VerticalLine,
                Tool::VerticalLine,
                Tool::VerticalLine,
                Tool::HorizontalLine,
            ]
            .into_iter()
            .enumerate()
            {
                let b = self.chart.bars[n - 50 + k * 13];
                let id = self.chart.next_drawing_id();
                self.chart.drawings.push(Drawing {
                    id,
                    tool,
                    pts: vec![crate::chart::draw::Anchor { t: b.time, p: b.close }],
                    style: DrawStyle::for_tool(tool),
                    text: String::new(),
                    locked: false,
                    hidden: false,
                    visible_on: None,
                    group: None,
                });
                ids.push(id);
            }
            self.chart_ui.draw.select_with(ids[0], [ids[1], ids[2]]);
            self.group_selected();
        }
        self.still_clip_step();
        if self.chart.bars.len() > 80 {
            self.still_samples();
        }
        if let Some((step, sent)) = self.still_type {
            self.still_type_step(step, sent);
        }
        if self.still_agent
            && self.chart.bars.len() > 80
            && self.chart_ui.main_rect.width() > 50.0
            && self.egui_ctx.input(|i| i.time) > 2.5
        {
            self.still_agent = false;
            let b = &self.chart.bars;
            let n = b.len();
            let hi = b[n - 60..].iter().map(|x| x.high).fold(f64::MIN, f64::max);
            let lo = b[n - 60..].iter().map(|x| x.low).fold(f64::MAX, f64::min);
            let (gt, gb) = (b[n - 30].high, b[n - 28].low.min(b[n - 30].high - (hi - lo) * 0.04));
            let entry = b[n - 12].close;
            let r = (hi - lo) * 0.08;
            let a = serde_json::json!({"action": "add", "drawings": [
                {"tool": "trend_line", "text": "Buyside liquidity", "points": [{"bars_ago": 58, "price": hi}, {"bars_ago": 1, "price": hi}]},
                {"tool": "trend_line", "text": "Sellside liquidity", "points": [{"bars_ago": 55, "price": lo}, {"bars_ago": 1, "price": lo}]},
                {"tool": "rectangle", "text": "FVG", "points": [{"bars_ago": 30, "price": gt}, {"bars_ago": 3, "price": gb}]},
                {"tool": "long_position", "points": [{"bars_ago": 12, "price": entry}, {"bars_ago": 0, "price": entry + 2.0 * r}, {"bars_ago": 0, "price": entry - r}]},
            ]});
            let _ = self.tool_drawings((0, "", &serde_json::Value::Null), &a);
            self.agent_adds_study();
            if let Some(m) = opentern_series::builtins::all()
                .iter()
                .find(|m| m.name.starts_with("Bollinger Bands"))
            {
                self.add_study(m);
            }
        }
        if self.chart.bars.len() > 80
            && self.egui_ctx.input(|i| i.time) > 2.5
            && let Some(what) = self.still_use.take()
        {
            self.still_agent_uses(&what);
        }
        if self.still_measure && self.chart.bars.len() > 80 {
            self.still_measure = false;
            let n = self.chart.bars.len();
            let (a, b) = (&self.chart.bars[n - 40], &self.chart.bars[n - 8]);
            self.chart_ui.draw.set_measure(
                crate::chart::draw::Anchor { t: a.time, p: a.low },
                crate::chart::draw::Anchor { t: b.time, p: b.high },
            );
        }
        let was_prompt = self.updater.prompt();
        if let Some(note) = self.updater.poll(&ctx) {
            let (title, body) = match note {
                Ok(m) => (nt!("Update installed"), m),
                Err(m) => (nt!("Update failed"), m),
            };
            self.notify(crate::icons::ph::ARROW_CIRCLE_UP, title, &body, None);
        }
        if !was_prompt && let crate::updater::Phase::Available(r) = &self.updater.phase {
            let body = msg!("Opentern {} is ready to install.", r.version);
            self.notify_update(nt!("Update available"), &body);
        }
        self.updater.background_check(&ctx, self.store.settings().check_updates);
        self.claude_note_click(&ctx);
        self.editor_note_click(&ctx);
        // Menus and dialogs show in the window they were opened from (this
        // one, or a chart's own window).
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.desks.main_in_front();
        }
        let had = self.overlay_open();
        self.shortcuts(&ctx);
        self.cursor.begin(&ctx);
        // One cursor at a time: drawings wait until it's done here.
        self.chart.agent.hold(self.cursor.playing());
        self.shell(ui);
        self.typing_last = ctx.egui_wants_keyboard_input();
        if !had && self.overlay_open() {
            self.multi.overlay_in = egui::ViewportId::ROOT;
        }
        let here = self.overlays_here(egui::ViewportId::ROOT) || !self.overlay_open();
        if !self.active_in_window() {
            self.drawing_bar(&ctx);
        }
        self.favorite_toolbar(&ctx);
        self.tools_pen(&ctx);
        if here {
            self.modal(&ctx);
        }
        let t = self.theme.current;
        let drawing = self.chart.agent.drawing(ctx.input(|i| i.time));
        self.cursor.end(&ctx, &t, self.chart.agent.on_screen(), drawing);
        // Over any dialog: a device is waiting for an answer.
        self.nearby_popup(&ctx);
        if let Some((custom, mut c)) = self.still_colors {
            let t = self.t();
            egui::Area::new(egui::Id::new("still-colors"))
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.data_mut(|d| d.insert_temp(egui::Id::new("color-picker-custom"), custom));
                        crate::dialogs::color::show_picker(ui, &t, &mut c);
                    });
                });
            self.still_colors = Some((custom, c));
        }
        self.proxy_notice();
        self.note_toasts(&ctx);
        self.poll_snapshot(&ctx);
        if here {
            self.menus(&ctx);
        }
        self.onboarding_overlay(&ctx);
        let t = self.t();
        self.leaving_prompt(&ctx, &t);
        self.chart_windows(&ctx);
        self.desk_windows(&ctx);
    }

    /// The menus that open on a chart (its right-click menu, a study's,
    /// the price scale's and the like).
    fn menus(&mut self, ctx: &egui::Context) {
        self.study_menu(ctx);
        self.compare_menu(ctx);
        self.price_menu(ctx);
        self.alert_line_menu(ctx);
        self.chart_menu(ctx);
        self.drawing_menu(ctx);
        self.scale_menu(ctx);
        self.legend_interval_menu(ctx);
    }

    /// A chart window's dialogs and menus (see `windows.rs`).
    pub(crate) fn overlays(&mut self, ctx: &egui::Context) {
        self.modal(ctx);
        self.menus(ctx);
    }

    /// Screenshots: sample tool calls on one part of the app.
    fn still_agent_uses(&mut self, what: &str) {
        use serde_json::json;
        // Every input the strategy on the chart has, a few values each.
        let params = self
            .lab_inputs()
            .into_iter()
            .map(|id| json!({"input": id}))
            .collect::<Vec<_>>();
        let calls = match what {
            "screener" => vec![(
                "screener",
                json!({"action": "run", "timeframe": "1D",
                    "scripts": [{"builtin": "rsi"}, {"builtin": "macd"}],
                    "filters": [{"field": "rsi", "op": "above", "value": 30}, {"field": "change", "op": "above", "value": -20}]}),
            )],
            "lab" => vec![(
                "strategy_lab",
                json!({"action": "run", "mode": "optimize", "params": params, "method": "random", "trials": 60}),
            )],
            "walk" => vec![(
                "strategy_lab",
                json!({"action": "run", "mode": "walk_forward", "params": params, "method": "random", "trials": 30}),
            )],
            "report" => vec![("strategy_report", json!({})), ("open_panel", json!({"size": "half"}))],
            "indices" => vec![(
                "custom_index",
                json!({"action": "create", "name": "Majors", "symbols": ["BTCUSDT", "ETHUSDT", "SOLUSDT"], "weighting": "equal"}),
            )],
            "overview" => vec![("market_overview", json!({"action": "open", "market": "us"}))],
            "alert" => {
                let price = self.chart.bars.last().map_or(0.0, |b| b.close * 1.004);
                vec![("alerts", json!({"action": "create", "value": price}))]
            }
            "replay" => {
                let n = self.chart.bars.len();
                let at = crate::claude::control::iso(self.chart.bars[n.saturating_sub(45)].time);
                vec![
                    ("replay", json!({"action": "start", "time": at})),
                    ("replay", json!({"action": "step", "bars": 12})),
                    ("replay", json!({"action": "play", "speed": "0.3s"})),
                ]
            }
            "columns" => vec![
                ("screener", json!({"action": "run", "scripts": [{"builtin": "rsi"}]})),
                (
                    "screener",
                    json!({"action": "set", "columns": ["last", "change", "scripts"]}),
                ),
            ],
            "side" => vec![("open_panel", json!({"side_width": "max"}))],
            "paint" => vec![(
                "appearance",
                json!({"action": "set", "look": {"up": "#2962FF", "down": "#FF9800", "background": "#10141F"}}),
            )],
            "settings" => vec![(
                "settings",
                json!({"action": "set", "chart": {"show_volume": false, "countdown": false, "timezone": "America/New_York"}}),
            )],
            "hide" => vec![("indicator", json!({"action": "hide", "name": "Volume"}))],
            "bars" => vec![("chart_view", json!({"action": "chart_type", "type": "heikin_ashi"}))],
            "theme" => vec![("appearance", json!({"action": "theme", "name": "toggle"}))],
            "flags" => {
                let all = self.watchlist();
                let some: Vec<&str> = all.iter().skip(1).take(3).map(|s| s.id.as_str()).collect();
                vec![("watchlist", json!({"action": "flag", "symbols": some, "color": "red"}))]
            }
            "charts" => {
                // On the heatmap first, as far as the cursor knows.
                self.agent_anim = false;
                let open = json!({"action": "open", "market": "us", "period": "1M"});
                let _ = self.claude_tool(0, "", &serde_json::Value::Null, "market_overview", &open);
                self.agent_anim = true;
                let best = json!({"action": "open", "market": "crypto", "chart": "performance", "period": "1Y"});
                vec![
                    ("market_overview", best),
                    ("market_overview", json!({"action": "open", "best": 3})),
                ]
            }
            "remove" => {
                let p = self.chart.bars.last().map_or(0.0, |b| b.close);
                // Already there, as far as the cursor knows.
                self.agent_anim = false;
                let _ = self.claude_tool(0, "", &serde_json::Value::Null, "add_indicator", &json!({"id": "rsi"}));
                let add = json!({"action": "add", "drawings": [
                    {"tool": "trend_line", "points": [{"bars_ago": 60, "price": p * 0.97}, {"bars_ago": 20, "price": p}]},
                    {"tool": "rectangle", "points": [{"bars_ago": 50, "price": p * 0.94}, {"bars_ago": 10, "price": p * 0.95}]}]});
                let _ = self.claude_tool(0, "", &serde_json::Value::Null, "drawings", &add);
                self.agent_anim = true;
                vec![
                    ("drawings", json!({"action": "clear"})),
                    ("remove_from_chart", json!({"name": "RSI"})),
                ]
            }
            _ => vec![("open_panel", json!({"tab": "seasonality", "size": "large"}))],
        };
        for (name, args) in calls {
            let _ = self.claude_tool(0, "", &serde_json::Value::Null, name, &args);
        }
    }

    /// Everything that isn't drawing: data, scripts, strategies, alerts
    /// and saves. eframe runs it before each frame and, while the window is
    /// minimized or hidden (when it draws nothing), whenever something asks
    /// for a repaint: work never piles up behind a hidden window, and alerts
    /// fire on time.
    pub(crate) fn run_logic(&mut self, ctx: &egui::Context) {
        // Before anything can return: an unsaved file must not be lost.
        self.tend_past();
        self.hold_for_unsaved(ctx);
        self.autosave_files(ctx);
        self.mind_keychain(ctx.input(|i| i.focused));
        self.poll_keychain();
        self.poll_data();
        self.tend_replays();
        self.poll_debugger(ctx.cumulative_pass_nr());
        let now = ctx.input(|i| i.time);
        if self.onboarding.as_ref().is_some_and(|o| o.covers(now)) {
            return;
        }
        self.poll_ranges();
        self.poll_scripts();
        self.python_notice();
        self.refresh_strategies();
        self.poll_paper();
        self.dom_tick();
        self.poll_funding();
        self.alert_lines();
        self.poll_other_charts();
        self.poll_going();
        self.each_desk(App::poll_screener);
        self.poll_list_import();
        self.tend_indices();
        self.poll_lab();
        self.poll_alerts();
        self.poll_nearby(ctx);
        self.poll_backup(ctx);
        self.poll_desk_windows(ctx);
        self.with_front(App::poll_claude);
        // (The agent may have worked one.)
        self.tend_replays();
        self.poll_visit();
        self.each_desk(|a| a.poll_overview(ctx));
        self.tend_charts();
        self.tend_quotes();
        self.autosave(false);
        self.save_drawings(false);
        self.save_drawing_styles(false);
    }

    /// Everything unsaved, in every window, on the way out.
    pub(crate) fn save_all_desks(&mut self) {
        self.back_from_asking();
        self.finish_keychain(std::time::Duration::from_secs(3));
        self.save_drawing_styles(true);
        self.each_desk(|a| {
            a.autosave(true);
            a.each_chart(|a| a.save_drawings(true));
        });
        if !self.desks.windows.is_empty() {
            self.save_desks();
        }
    }

    /// Scripts, strategy marks, paper lines and drawing saves for the charts
    /// that aren't active.
    pub(crate) fn poll_other_charts(&mut self) {
        for i in 0..self.slots.len() {
            if i == self.active {
                continue;
            }
            self.with_slot(i, |a| {
                a.poll_scripts();
                a.refresh_strategies();
                a.paper_lines();
                a.alert_lines();
                a.save_drawings(false);
            });
        }
    }

    /// After a panic in a frame: note it, and put the arrangement back to a
    /// known-good state. Gives up resetting after a few in a row so a bug
    /// that fires every frame doesn't spin.
    fn recover(&mut self) {
        self.panics += 1;
        crate::diag::note("RECOVERED", &format!("A frame panicked ({} so far).", self.panics));
        self.modal = None;
        self.study_menu = None;
        self.compare_menu = None;
        self.price_menu = None;
        self.alert_menu = None;
        self.chart_menu = None;
        self.drawing_menu = None;
        self.scale_menu = None;
        self.interval_menu = None;
        if self.panics <= 3 {
            self.layout = Arrangement::default();
        }
    }
}

#[cfg(test)]
impl App {
    /// What closing the window does, for tests (they can't build a Frame).
    pub(crate) fn on_exit_for_tests(&mut self) {
        self.save_all_desks();
    }
}

impl eframe::App for App {
    /// `OPENTERN_STILL_NOINPUT=1` (screenshots): mouse and keyboard are
    /// ignored, so a resting pointer leaves no crosshair and keys typed
    /// elsewhere while the window has focus never reach it.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(p) = self.still_hover {
            raw.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::PointerMoved(_) | egui::Event::PointerGone | egui::Event::MouseMoved(_)
                )
            });
            // (Told again and again, it would never be still enough for a tip.)
            if ctx.input(|i| i.pointer.latest_pos()) != Some(p) {
                raw.events.push(egui::Event::PointerMoved(p));
            }
        }
        if std::env::var_os("OPENTERN_STILL_NOINPUT").is_some() {
            raw.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::PointerMoved(_)
                        | egui::Event::PointerButton { .. }
                        | egui::Event::MouseWheel { .. }
                        | egui::Event::MouseMoved(_)
                        | egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                )
            });
            raw.events.push(egui::Event::PointerGone);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        {
            crate::win::cloak_until_painted(ctx, _frame);
            // A frame after leaving fullscreen, once winit's own restore has
            // landed: put the window back where it was before fullscreen.
            crate::win::settle(ctx);
        }
        // Crash shield, as for frames.
        crate::diag::frame_begin();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run_logic(ctx)));
        crate::diag::frame_end("logic pass");
        if result.is_err() {
            self.recover();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.theme.renderer(_frame);
        // Frame pacing (vsync is off, see main.rs): while animating, don't
        // render faster than FRAME_CAP. Idle frames aren't affected.
        if let Some(last) = self.last_frame {
            let min = Duration::from_secs_f32(1.0 / FRAME_CAP);
            let since = last.elapsed();
            if since < min {
                std::thread::sleep(min - since);
            }
        }
        self.last_frame = Some(Instant::now());
        // Opened again while open: come forward instead.
        if crate::instance::poll(ui.ctx()) {
            let ctx = ui.ctx();
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        crate::diag::frame_begin();
        // Crash shield: a bug in one frame must never take the app down.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.frame(ui)));
        self.theme.finish(ui.ctx());
        // Without the system's frame, the edges resize the window.
        if self.own_titlebar {
            crate::titlebar::resize_edges(ui.ctx());
        }
        #[cfg(target_os = "macos")]
        if self.titlebar_set != Some(self.titlebar_drag) {
            self.titlebar_set = Some(self.titlebar_drag);
            crate::set_window_movable(_frame, self.titlebar_drag);
        }
        crate::diag::frame_end("frame");
        if result.is_err() {
            self.recover();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Stops any Claude Code sessions.
        self.claude.clients.clear();
        self.save_all_desks();
        self.updater.on_exit();
        self.alerts_on_exit();
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "layout", &self.layout);
        self.each_desk(|a| a.autosave(true));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.theme.current.bg.to_normalized_gamma_f32()
    }
}

/// True in tests: no file dialogs, no network, no launching other apps.
pub fn headless() -> bool {
    std::env::var_os("OPENTERN_HEADLESS").is_some()
}

/// Opens a file or folder with the system's default app.
pub fn open_path(path: &std::path::Path) {
    if headless() {
        return;
    }
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(path));
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(e) = r {
        crate::diag::crumb(format!("couldn't open {}: {e}", path.display()));
    }
}

/// macOS's page for apps on the local network: the one link that isn't a web page.
pub const MACOS_LOCAL_NETWORK: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_LocalNetwork";

/// Whether a link may be handed to the system. Links come from news feeds and
/// the like, and the system opens whatever it's given: `file:` or a path could
/// start a program, and a custom scheme could reach any app that registered one.
fn may_open(url: &str) -> bool {
    if url == MACOS_LOCAL_NETWORK {
        return true;
    }
    let lower = url.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"));
    let host = rest.and_then(|r| r.split(['/', '?', '#']).next()).unwrap_or("");
    !host.is_empty() && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    if !may_open(url) {
        crate::diag::crumb("a link that isn't a web page: not opened");
        return;
    }
    if headless() {
        return;
    }
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    // Not `explorer <url>`: it opens Documents for links it can't parse
    // (long news links with `?` and `&`). The URL protocol handler takes
    // any link or file and hands it to its default app.
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = r {
        crate::diag::crumb(format!("couldn't open link: {e}"));
    }
}

#[cfg(test)]
mod link_tests {
    use super::{MACOS_LOCAL_NETWORK, may_open};

    #[test]
    fn only_web_pages_are_handed_to_the_system() {
        for good in [
            "https://github.com/ahaan-shah/opentern",
            "HTTPS://Example.com",
            "http://example.com/a?b=c&d=e#f",
            MACOS_LOCAL_NETWORK,
        ] {
            assert!(may_open(good), "{good}");
        }
        for bad in [
            "",
            "file:///C:/Windows/System32/calc.exe",
            r"C:\Windows\System32\calc.exe",
            r"\\attacker\share\evil.exe",
            "/usr/bin/xcalc",
            "--help",
            "javascript:alert(1)",
            "ms-msdt:/id",
            "search-ms:query=x",
            "x-apple.systempreferences:com.apple.other",
            "smb://attacker/share",
            "https://",
            "https:///path",
            "https://example.com/a b",
            "https://example.com/\nfile:///x",
        ] {
            assert!(!may_open(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    type Asked = Arc<Mutex<Vec<(egui::ViewportId, u128)>>>;

    fn ms(d: Duration) -> u128 {
        (d + Duration::from_micros(500)).as_millis()
    }

    /// A context that notes each frame asked of the window system.
    fn noted() -> (egui::Context, Asked) {
        let ctx = egui::Context::default();
        let asked = Asked::default();
        let to = asked.clone();
        ctx.set_request_repaint_callback(move |r| to.lock().unwrap().push((r.viewport_id, ms(r.delay))));
        // egui's first frames ask for more by themselves.
        for _ in 0..4 {
            draw(&ctx, |_| {});
        }
        asked.lock().unwrap().clear();
        (ctx, asked)
    }

    fn draw(ctx: &egui::Context, f: impl FnMut(&mut egui::Ui)) -> Duration {
        let mut out = ctx.run_ui(Default::default(), f);
        out.textures_delta.clear();
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }

    /// From the data's threads.
    fn ticks(ctx: &egui::Context, n: usize) {
        let ctx = ctx.clone();
        std::thread::spawn(move || (0..n).for_each(|_| stream_frame(&ctx)))
            .join()
            .unwrap();
    }

    fn take(asked: &Asked) -> Vec<(egui::ViewportId, u128)> {
        std::mem::take(&mut *asked.lock().unwrap())
    }

    const ROOT: egui::ViewportId = egui::ViewportId::ROOT;

    /// The first tick's frame stands however many follow, something quicker
    /// (the mouse, a key) goes first, and after a frame the next tick gets
    /// its own.
    #[test]
    fn a_stream_never_puts_its_frame_off() {
        let (ctx, asked) = noted();
        ticks(&ctx, 100);
        assert_eq!(take(&asked), [(ROOT, 33)]);
        ctx.request_repaint();
        assert_eq!(take(&asked), [(ROOT, 0)]);
        draw(&ctx, |_| {});
        draw(&ctx, |_| {});
        take(&asked);
        // Something due later doesn't hold it up either.
        ctx.request_repaint_after(Duration::from_secs(1));
        take(&asked);
        ticks(&ctx, 3);
        assert_eq!(take(&asked), [(ROOT, 33)]);
    }

    /// A tick that comes while a frame is drawn, after that frame read the
    /// data, gets a frame of its own; nor does its thread wait for the one
    /// being drawn. The same while another window of ours is drawn: the
    /// frame is still the main window's, which reads the data.
    #[test]
    fn a_tick_during_a_frame_gets_the_next_one() {
        let (ctx, asked) = noted();
        let next = draw(&ctx, |ui| ticks(ui.ctx(), 5));
        assert_eq!((ms(next), take(&asked)), (33, vec![(ROOT, 33)]));

        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, mut vp| {
            let mut raw = egui::RawInput {
                viewport_id: vp.ids.this,
                ..Default::default()
            };
            for id in [vp.ids.parent, vp.ids.this] {
                raw.viewports.insert(id, Default::default());
            }
            let mut out = ctx.run_ui(raw, |ui| (vp.viewport_ui_cb)(ui));
            out.textures_delta.clear();
        });
        let child = egui::ViewportId::from_hash_of("desk");
        let next = draw(&ctx, |ui| {
            take(&asked);
            ui.ctx().show_viewport_immediate(child, Default::default(), |ui, _| {
                assert_eq!(ui.ctx().viewport_id(), child);
                ticks(ui.ctx(), 5);
            });
        });
        assert_eq!(ms(next), 33);
        assert!(take(&asked).contains(&(ROOT, 33)));
    }

    /// Prices that come between two frames: the newest is what's on the
    /// chart, and a paper order and an alert only one before it reached
    /// still go off.
    #[test]
    fn every_price_of_a_batch_counts() {
        use opentern_engine::alerts::{Alert, Condition, Op};
        use opentern_engine::paper::{Kind, Ticket};
        let mut d = crate::drive::Driver::new("price-batch");
        d.wait(|a| a.chart.status == opentern_data::hub::Status::Live);
        let sym = d.app.chart.symbol.id.clone();
        let now = d.app.chart.bars.last().copied().unwrap();
        let (last, top) = (now.close, now.close * 1.2);
        let ticket = Ticket {
            currency: String::new(),
            symbol: sym.clone(),
            buy: false,
            qty: 0.01,
            kind: Kind::Limit(last * 1.1),
            take_profit: None,
            stop_loss: None,
        };
        d.app.paper.account.place(ticket, Some(last), 0).unwrap();
        d.app.save_alert(Alert {
            symbol: sym.clone(),
            condition: Condition::Price {
                op: Op::Crossing,
                value: last * 1.1,
            },
            sound: false,
            notify: false,
            ..Default::default()
        });
        d.frame(vec![]);
        assert_eq!(d.app.alerts.list[0].0.fired, 0);
        let chart = d.app.chart.id;
        let tick = |close: f64, volume: f64| Event::Tick {
            chart,
            bar: opentern_core::Bar {
                close,
                volume,
                high: now.high.max(top),
                ..now
            },
        };
        d.app
            .take_events(vec![tick(last, 1.0), tick(top, 2.0), tick(last * 1.001, 3.0)]);
        let b = d.app.chart.bars.last().unwrap();
        assert_eq!((b.close, b.volume, b.high), (last * 1.001, 3.0, now.high.max(top)));
        assert!(d.app.paper.account.orders.is_empty(), "the order filled");
        assert!(d.app.paper.account.position(&sym).is_some_and(|p| p.qty < 0.0));
        assert_eq!(d.app.alerts.list[0].0.fired, 1);
    }
}
