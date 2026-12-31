//! The app's own tools for the agents: an MCP server that lives in the app
//! and answers over the Claude Code pipe (`mcp__opentern__*`), and the same
//! tools as Codex's dynamic tools (`codex.rs`). Each call runs on
//! the UI thread against the active chart. Symbol searches answer later,
//! when the hub's results come back.

use super::process::SERVER;
use crate::app::App;
use crate::scripting::Lang;
use opentern_core::Timeframe;
use serde_json::{Value, json};

/// Hub search numbers for the agent's lookups (clear of the symbol
/// dialog's, and at or past `SEARCH_ALL` so a batch isn't coalesced).
pub const SEARCH_BASE: u64 = 1 << 43;
const _: () = assert!(SEARCH_BASE >= opentern_data::hub::SEARCH_ALL);

/// What to do with a symbol search's best match.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    /// Answer with the matches.
    List,
    /// Show it on the active chart.
    Open,
    Compare(crate::chart::CompareMode),
    /// Add it to watchlist `list` (one of a batch of lookups).
    Watch {
        batch: u64,
        list: i64,
    },
    /// Its headlines.
    News {
        top: usize,
    },
    /// A member for a custom index (one of a batch of lookups).
    Index {
        batch: u64,
    },
    /// A data call (`analyst.rs`) with this number.
    Data {
        req: u64,
    },
}

/// A tool call waiting for search results.
pub struct Pending {
    pub chat: u64,
    pub request: String,
    pub id: Value,
    pub seq: u64,
    pub query: String,
    pub then: Then,
}

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": props, "required": required},
    })
}

/// The app's tools: name, description and input schema.
pub fn specs() -> Value {
    let s = |d: &str| json!({"type": "string", "description": d});
    let t = |ty: &str| json!({"type": ty});
    json!([
        tool(
            "get_chart",
            "What the active chart shows: symbol, timeframe, chart type, the last bars' prices, every indicator and script on it with its latest values and any errors, a US stock's pre-market, after-hours or overnight price while those are on (extended_hours; its change is from the last close), and the script open in the editor.",
            json!({}),
            &[]
        ),
        tool(
            "get_bars",
            "Bars as CSV (time in UTC, open, high, low, close, volume): the active chart's, or any symbol's and interval's without changing the chart. The latest ones, or a date range (older history loads as needed).",
            json!({
                "symbol": s("Optional: another symbol, e.g. NASDAQ:AAPL or ETHUSDT (default: the chart's)."),
                "timeframe": s("Optional: another interval, e.g. 15, 60, 1D, 1W (default: the chart's)."),
                "count": {"type": "integer", "description": "How many bars (default 100, at most 1000)."},
                "from": s("Optional start, e.g. 2024-03-01 or 2024-03-01T14:00Z (UTC)."),
                "to": s("Optional end."),
            }),
            &[]
        ),
        tool(
            "symbol_info",
            "A symbol's facts: description, exchange, kind, currency, tick size, minimum quantity, timezone, today's or the next session (open now, opens, closes), a US stock's pre-market, after-hours or overnight price while those are on, and how many minutes its data is delayed. Default: the chart's symbol.",
            json!({"symbol": s("Optional, e.g. NSE:RELIANCE.")}),
            &[]
        ),
        tool(
            "export",
            "Writes data straight to a CSV file in the scripts folder (it never passes through the chat, so it can be large): bars {symbol?, timeframe?, from?, to?, count?} (any symbol or interval; up to 20000), indicator {name, from?, to?, count?} (an indicator's or script's values on the chart's bars, every plot), trades {file of the strategy script?} (the Strategy Report's list of trades), screener (the screener's rows and columns). The user sees the file in the Editor's explorer.",
            json!({
                "what": s("bars, indicator, trades or screener."),
                "file": s("A path in the scripts folder, e.g. exports/btc-daily.csv."),
                "symbol": s("For bars."), "timeframe": s("For bars."),
                "name": s("For indicator: its title from get_chart."),
                "script": s("For trades: the strategy's file, when there are several."),
                "from": s("Optional start (UTC)."), "to": s("Optional end."),
                "count": t("integer"),
            }),
            &["what", "file"]
        ),
        tool(
            "debug_script",
            "Runs a Pine script in the Editor's debugger over the active chart's bars (with its inputs on the chart) and answers with its top-level variables' values bar by bar, as CSV, and where it stopped if it hit an error. Use it to find why a script misbehaves. Opens the Debug tab.",
            json!({
                "file": s("The script, in the scripts folder (default: the one open in the editor)."),
                "vars": {"description": "Optional: only these variables (names)."},
                "count": {"type": "integer", "description": "The latest bars (default 20, at most 200)."},
                "from": s("Optional start (UTC)."), "to": s("Optional end."),
                "file_out": s("Optional: write every bar's values to this CSV file in the scripts folder instead."),
            }),
            &[]
        ),
        tool(
            "search_symbols",
            "Searches the symbols Opentern can chart (crypto exchanges, US and Indian stocks, forex, commodities). Returns ids like BINANCE:BTCUSDT.",
            json!({"query": s("A ticker or name, e.g. 'BTC', 'AAPL', 'RELIANCE'.")}),
            &["query"]
        ),
        tool(
            "open_symbol",
            "Shows a symbol on the active chart. Takes a full id (BINANCE:ETHUSDT, NASDAQ:AAPL) or a ticker to look up.",
            json!({"symbol": s("The symbol id or ticker.")}),
            &["symbol"]
        ),
        tool(
            "set_timeframe",
            "Changes the active chart's timeframe.",
            json!({"timeframe": s("e.g. 1m, 5m, 15m, 1h, 4h, 1D, 1W.")}),
            &["timeframe"]
        ),
        tool(
            "list_scripts",
            "The scripts in the user's scripts folder (the working directory), with their language and whether they're on the chart.",
            json!({}),
            &[]
        ),
        tool(
            "check_script",
            "Compiles a script (Pine, Luau, JavaScript or TypeScript) the way the chart would, and returns its errors with line numbers, or what it declares. Use it after every edit.",
            json!({"file": s("Path relative to the scripts folder, e.g. 'rsi.pine'.")}),
            &["file"]
        ),
        tool(
            "add_script_to_chart",
            "Puts a script from the scripts folder on the active chart. Scripts on the chart reload by themselves when their file is saved. desk: another desk's name puts it on the chart there, as Run on does, and the user stays where they are.",
            json!({"file": s("Path relative to the scripts folder."), "desk": s("Another desk, for its chart."),
                   "inputs": {"type": "object", "description": "Optional: as for a built-in."},
                   "style": {"type": "object", "description": "Optional: as indicator style takes it."}}),
            &["file"]
        ),
        tool(
            "remove_from_chart",
            "Removes an indicator or script from the active chart.",
            json!({"name": s("Its title as get_chart shows it, or the script's file.")}),
            &["name"]
        ),
        tool(
            "list_indicators",
            "Opentern's built-in indicators (TradingView's built-ins, ported exactly).",
            json!({"query": s("Optional filter, e.g. 'rsi' or 'volume'.")}),
            &[]
        ),
        tool(
            "add_indicator",
            "Adds a built-in indicator to the active chart, optionally with its inputs and style set at once (as indicator set and style take them).",
            json!({"id": s("Its id or name from list_indicators."),
                   "inputs": {"type": "object", "description": "Optional: input id or title → value, e.g. {\"Length\": 50}."},
                   "style": {"type": "object", "description": "Optional: as indicator style takes it."}}),
            &["id"]
        ),
        tool(
            "strategy_report",
            "The Strategy Report of a strategy on the active chart: TradingView's metrics (net profit, profit factor, drawdown, Sharpe, …) and the latest trades. Opens the Strategy Report tab.",
            json!({"file": s("Optional: the strategy's script file, when there's more than one on the chart.")}),
            &[]
        ),
        tool(
            "open_in_editor",
            "Opens a file in Opentern's Editor so the user can see it: a script, a note, a CSV, a picture.",
            json!({"file": s("Path relative to the scripts folder.")}),
            &["file"]
        ),
        tool(
            "editor",
            "The Editor's tabs in this workspace. Actions: list (the default: every open file, which is in front, unsaved, read-only); open {file} (brings the Editor into view); switch {file} (the front tab); close {file, or files}. Close the ones you opened once they're not needed (exported CSVs). A tab with unsaved changes stays open: ask the user what becomes of them first. Closing deletes nothing.",
            json!({
                "action": s("list, open, switch or close."),
                "file": s("Path relative to the scripts folder, or an open tab's name."),
                "files": {"type": "array", "items": {"type": "string"}, "description": "For close: several, or [\"all\"] or [\"others\"] (all but the front one)."},
                "unsaved": s("For close, only as the user said: save or discard."),
            }),
            &[]
        ),
        tool(
            "workspaces",
            "The workspaces: numbered pills above the top bar, each its own charts (symbol, interval, indicators, grid); only the shown one is live, and every other tool acts on it. Actions: list (number, name, symbol, interval, charts, shown); switch {number}; new (on the layout last used, shown: then open_symbol; layouts new there for a blank chart); close {number?} (the shown one without number; never the last); reopen (the last closed); rename {number?, name} (empty name: named after its symbol again); duplicate {number?}; move {number, to}. Numbers are 1-based, as on the pills.",
            json!({
                "action": s("list, switch, new, close, reopen, rename, duplicate or move."),
                "number": t("integer"), "to": t("integer"), "name": t("string"),
            }),
            &["action"]
        ),
        tool(
            "chart_view",
            "Changes how the active chart looks. Actions: chart_type {type: candles, hollow candles, bars, heikin ashi, line, area, baseline, renko, …}; go_to {from, to?} scrolls and zooms to a date range, loading older history; view (what's in view now: dates, bars, price range); pan {bars: negative = back in time, positive = forward}; zoom {bars: how many to show, or factor: 2 = closer, 0.5 = further}; price_range {low, high} fixes the price scale (neither = fit the bars again); reset (back to the latest bar); range {range: 1D, 5D, 1M, 3M, 6M, YTD, 1Y, 5Y or All}: the date ranges under the chart, each with its own interval (3M is 1h bars, 5Y weekly ones); scale {log?, percent?, auto?, invert?: upside down, high at the bottom, price_only?: auto fits the candles only, indicators may go off screen}; layout {charts: 1-8} splits the window into that many charts; activate {chart: 1-based number} picks which one the tools act on; maximize {on?} shows the active chart alone (or all again); reset_sizes evens out charts the user resized; compare {symbol, mode: percent|scale|pane}; remove_compare {symbol}; indicator_template {name}; alert_lines {on?, scale?, color?, width?, line_style?}: on shows the price alerts as lines on the chart (dragging one moves its alert); scale (on by default) shows each as a tag with its price on the price scale (the user clicks it to edit the alert, drags it to move it); sync {symbol?, interval?, crosshair?, time?, date_range?: true or false} what a multi-chart layout keeps in step (answers with all five); new_charts {mode: copy|blank} what a new chart in the grid starts as; drawings_visible {on} hides or shows every drawing (nothing is deleted); lock_drawings {on?} locks or unlocks every drawing; magnet {on?} snaps the user's drawing points to prices.",
            json!({
                "action": s("chart_type, go_to, view, pan, zoom, price_range, reset, range, scale, layout, activate, maximize, reset_sizes, compare, remove_compare, indicator_template, alert_lines, sync, new_charts, drawings_visible, lock_drawings or magnet."),
                "on": t("boolean"), "color": t("string"), "width": t("number"), "line_style": t("string"),
                "type": t("string"), "from": t("string"), "to": t("string"),
                "bars": t("number"), "factor": t("number"), "low": t("number"), "high": t("number"),
                "log": t("boolean"), "percent": t("boolean"), "auto": t("boolean"), "invert": t("boolean"), "price_only": t("boolean"),
                "charts": t("integer"), "chart": t("integer"),
                "interval": t("boolean"), "crosshair": t("boolean"), "time": t("boolean"), "date_range": t("boolean"),
                "symbol": t("string"), "mode": t("string"), "name": t("string"),
            }),
            &["action"]
        ),
        tool(
            "appearance",
            "How the app and the charts look. Actions: get (the theme, every theme's name, the font and the fonts there are, the active chart's look); set {look, scope?} changes only what look names; reset {scope?} puts the theme's own colours back; theme {name: a theme's name, light, dark or toggle; up_colour?: green or red (which colour means up, app-wide)}. font {name}: the app's font (get lists them). look: up, down (a candle's body, border and wick at once) or up_body, down_body, up_border, down_border, up_wick, down_wick; line (line and area charts); baseline_up, baseline_down; background, background_bottom (makes it a gradient); grid, grid_vertical, grid_horizontal (a colour, or false to hide); crosshair; scale_text; and true/false: bodies, borders, wicks, watermark, countdown, color_on_prev_close. Colours: #RRGGBB, #RRGGBBAA or a name (blue, orange, teal, …); \"theme\" gives the background, grid, crosshair or scale_text back to the theme. scope: workspace (default: every chart in this workspace), chart (the active one) or all (every workspace, and new charts). Colours are kept per theme, so set the theme first. For candles coloured by a rule (volume, a trend), write a script with barcolor() instead.",
            json!({
                "action": s("get, set, reset or theme."),
                "look": {"type": "object", "description": "For set, e.g. {\"up\": \"#2962FF\", \"down\": \"orange\", \"grid\": false}."},
                "scope": s("workspace, chart or all."),
                "name": t("string"), "up_colour": t("string"),
            }),
            &["action"]
        ),
        tool(
            "templates",
            "Saved templates, as in the app's Template menus. kind: chart (a look: chart type, colours, scales), indicators (the indicators on the active chart, with inputs and panes) or screener (its indicators, filters and hidden columns, not the list or the interval). Actions: list (every kind's); save {kind, name, replace?, look? (chart: as appearance's, saved without changing the charts), star? (indicators: a button in the top bar)} keeps what's set up now; apply {kind, name, scope? (chart: workspace, chart or all)} (indicators replaces the ones on the chart; screener also runs it); delete {kind, name}; star {name, on?}. To make one from scratch, set it up first (add_indicator, screener, appearance), then save. Drawing templates are in the drawings tool.",
            json!({
                "action": s("list, save, apply, delete or star."),
                "kind": s("chart, indicators or screener."),
                "name": t("string"), "look": t("object"), "scope": t("string"),
                "replace": t("boolean"), "star": t("boolean"), "on": t("boolean"),
            }),
            &["action"]
        ),
        tool(
            "layouts",
            "Saved layouts: a chart setup (grid, indicators, looks, drawings by symbol) under a name. Several workspaces can have the same one open: a change to it shows in all of them, while symbols, intervals and zoom are each workspace's own. To change one without the others, copy. Actions: list; save {name?} (the open one; an untitled one needs a name); save_as {name} (a new layout from what's shown, then open); open {name} (in this workspace); new (untitled, a blank chart); copy; rename {name?, new_name}; delete {name, confirm: true} (no undo: ask the user first); autosave {on?}. To make one: set up the charts (chart_view layout and activate, open_symbol, set_timeframe, add_indicator), then save_as.",
            json!({
                "action": s("list, save, save_as, open, new, copy, rename, delete or autosave."),
                "name": t("string"), "new_name": t("string"),
                "confirm": t("boolean"), "on": t("boolean"),
            }),
            &["action"]
        ),
        tool(
            "undo",
            "Takes back what you changed with these tools in this chat, newest first: indicators and their inputs, drawings, the symbol or interval, the look and theme, watchlists and flags, the screener's setup, alerts, panels, and templates you saved or deleted. Use it when the user says \"undo that\" or \"put it back\". Not covered: workspaces, layouts, paper orders, the Strategy Lab and files. Actions: undo {steps? (default 1), force?}; list. It refuses when the same thing changed since, unless force is true (ask the user first).",
            json!({
                "action": s("undo (default) or list."),
                "steps": t("integer"), "force": t("boolean"),
            }),
            &[]
        ),
        tool(
            "news",
            "The latest headlines about a symbol (title, publisher, time, link), from the News panel's sources: up to two weeks back. Use it for questions like \"why is NVDA down today?\", with get_bars for what the price did.",
            json!({
                "symbol": s("Its id or ticker (default: the active chart's)."),
                "count": {"type": "integer", "description": "How many (default 15, at most 50)."},
            }),
            &[]
        ),
        tool(
            "indicator",
            "Everything in one indicator's or script's settings dialog, on the active chart (by its title from get_chart). Actions: get (inputs, style, intervals, whether a default is saved); values {from?, to?, count? (default 100, at most 1000)} (its plots' values bar by bar, as CSV); set {inputs: {id or title: value}}; style {plots?: [{plot (index or title), visible?, color? or colors?, width? 1-4, style? (line, line_with_breaks, step_line, histogram, columns, area, circles, cross, …), line_style? solid|dashed|dotted (lines only)}], levels?: [{level, visible?, value?, color?, line_style? solid|dashed|dotted, width?}], fills?: [{fill, visible?, color? or colors?}], labels_on_scale?, precision? (\"default\" or 0-8)}; visibility {intervals: {seconds?, minutes?, hours?, days?, weeks?, months?: bool}}; defaults {do: reset|save|factory, presets (lists them), or save_preset|apply_preset|delete_preset {preset: name}} (the dialog's Defaults menu; a preset is the inputs, without the look); show; hide. Colours: #RRGGBB, #RRGGBBAA or a name.",
            json!({
                "action": s("get, values, set, style, visibility, defaults, show or hide."),
                "from": s("For values: start (UTC)."), "to": s("For values: end."),
                "count": t("integer"),
                "name": s("Its title or script file."),
                "inputs": {"type": "object", "description": "For set: input id or title → new value."},
                "plots": {"type": "array", "items": {"type": "object"}},
                "levels": {"type": "array", "items": {"type": "object"}},
                "fills": {"type": "array", "items": {"type": "object"}},
                "labels_on_scale": t("boolean"),
                "precision": {"description": "\"default\" or 0-8."},
                "intervals": {"type": "object"},
                "do": s("For defaults."),
                "preset": s("For defaults: a preset's name."),
            }),
            &["action", "name"]
        ),
        tool(
            "drawings",
            "Draws on the active chart, as the user would with the drawing tools (saved per symbol; the user can undo). Actions: add {drawings: [{tool, points: [{time | bars_ago, price}], text?, color?, width?, line_style?, fill?, extend_left?, extend_right?, font_size?}]}; list; remove {ids}; clear (every drawing on the symbol, the user's too). Tools: trend_line, ray, extended_line, arrow, horizontal_line, horizontal_ray, vertical_line, cross_line, parallel_channel, fib_retracement, fib_extension, pitchfork, path, triangle, long_position, short_position, price_range, date_range, date_price_range, rectangle, ellipse, brush, text, arrow_up, arrow_down, anchored_vwap, fixed_range_volume_profile, anchored_volume_profile, regression_trend, flat_top_bottom, fib_time_zone, abcd, xabcd, head_shoulders, elliott_impulse, elliott_correction, elliott_triangle, highlighter, callout, price_label. Points: 1 for horizontal/vertical lines, text, arrows, anchored tools, price_label; 3 for parallel_channel, fib_extension, pitchfork, triangle, flat_top_bottom (a trend line, then the flat line's price) and long/short_position (entry, target, stop; the last two at the box's end time); 4 for abcd (A, B, C, D) and elliott_correction (the start, then waves A, B, C); 5 for xabcd (X, A, B, C, D); 6 for elliott_impulse (the start, then waves 1-5) and elliott_triangle (the start, then waves A-E); 7 for head_shoulders (start, left shoulder, neckline low, head, neckline low, right shoulder, end); 2+ for path, brush and highlighter; else 2 (regression_trend: its start and end bars, prices ignored; callout: the spot it points at, then where its box sits). price may be a number or open/high/low/close of that bar; without time or bars_ago a point is on the latest bar. text labels any of them (\\n starts a new line). Colours: #RRGGBB or red, green, orange, purple, yellow, gray. Look: color, fill (a box's fill; a position's stop colour, color being its target; a volume profile's down volume, color its up), width 1-4, line_style solid|dashed|dotted, extend_left/right, font_size 8-120, bold, locked; text tool: angle (degrees, clockwise); text and callout: wrap (the width in points the text wraps to, 0 for none); lines and boxes with text: text_position {along: start|middle|end, side: above|on|below (inside for a rectangle)}; fib_retracement/fib_extension/fib_time_zone/pitchfork: levels [numbers or {value, color?, on?}] or \"standard\" (a pitchfork's are fractions of the median-to-tine distance, 1 being the tines; a time zone's are multiples of the bars between its points); pitchfork: pitchfork_style original|schiff|modified_schiff, background (bands between levels); regression_trend: deviation (standard deviations, default 2), labels (Pearson's R); trend_line/ray/extended_line/arrow: stats (a label with change, bars, time and angle); long/short_position: sizing {account, risk, risk_unit: percent|amount, lot} (list then gives qty, risk_amount, reward_amount), stats (always show the size box, not only while selected or pointed at). More actions: edit {id or ids, any of the above, text?, points? (all of them), hidden?}; defaults {tool?, …look, reset?, after_drawing?: keep|cursor} sets Settings → Drawings (the look new drawings of that tool get; whether the tool stays picked after a drawing) and lists it; templates {tool?} lists saved looks (a name, or {name, text} for one that also puts its text on the drawing); template {id, name, do: apply|save|delete, keep_text? (save: keep the drawing's text too; off by default)}. Groups, as in the Object tree (list gives each drawing's group {id, name}): group {ids, name?} makes one; group {ids, group: id or name} moves drawings into one; ungroup {ids} takes drawings out of theirs, ungroup {group} breaks one up; rename_group {group, name}. edit and remove take {group} for all its drawings.",
            json!({
                "action": s("add, list, edit, remove, clear, group, ungroup, rename_group, defaults, templates or template."),
                "group": {"description": "A group's id or name."},
                "id": t("integer"), "tool": t("string"), "name": t("string"), "do": t("string"),
                "after_drawing": t("string"), "reset": t("boolean"), "keep_text": t("boolean"),
                "text": t("string"), "color": t("string"), "fill": t("string"), "width": t("number"),
                "line_style": t("string"), "font_size": t("number"), "bold": t("boolean"),
                "angle": t("number"), "wrap": t("number"), "locked": t("boolean"), "hidden": t("boolean"),
                "text_position": {"type": "object", "description": "{along, side}"},
                "levels": {"description": "Fib levels: a list, or \"standard\"."},
                "sizing": {"type": "object", "description": "{account, risk, risk_unit, lot}"},
                "points": {"type": "array", "items": {"type": "object"}, "description": "For edit."},
                "drawings": {"type": "array", "items": {"type": "object"}, "description": "For add."},
                "ids": {"type": "array", "items": {"type": "integer"}, "description": "For edit, remove, group and ungroup."},
            }),
            &["action"]
        ),
        tool(
            "replay",
            "Bar replay on the active chart, as TradingView's: the chart cuts back to a bar and steps forward; indicators and strategies only see replayed bars. all_charts_together in the answer: the layout's other charts go along, at the same moment (the user's button in the replay controls). It stays when the interval changes and ends with another symbol. Actions: start {time} (the last bar shown), step {bars?}, back {bars?} (the same backwards), play {speed?: 10s, 3s, 1s, 0.3s, 0.1s or 0.03s per bar}, pause, stop (back to live), status. Use snapshot between steps to see the chart.",
            json!({
                "action": s("start, step, back, play, pause, stop or status."),
                "time": s("For start: a date or UTC time."),
                "bars": {"type": "integer", "description": "For step and back (default 1)."},
                "speed": s("For play."),
            }),
            &["action"]
        ),
        tool(
            "snapshot",
            "A picture of the charts as they are now (drawings, indicators, replay), for you to look at: to check your drawings or a pattern. The charts are what's in it even when the user has another panel over them or none on the desk; nothing moves for it, and the answer says when they can't see them. of: desk is the whole desk instead, just as the user sees it. to: file saves one for the user in their snapshots folder (they get a notification), clipboard copies it.",
            json!({"of": s("Optional: charts (the default) or desk."), "to": s("Optional: file or clipboard, for the user.")}),
            &[]
        ),
        tool(
            "watchlist",
            "The user's watchlists. Actions: list (every list, and the open one's symbols with prices), show {name}, create {name, symbols?}, switch {name}, rename {name, new_name}, delete {name}, add {symbols, name?}, remove {symbols, name?}, add_section {name, list?}, flag {symbols, color: red, blue, green, orange, purple, cyan, pink or none} (a flag beside a symbol the app knows: in a watchlist, the screener or on a chart; each colour is a list too: switch {name: \"red list\"} opens it). Without name, the open list.",
            json!({
                "action": s("list, show, create, switch, rename, delete, add, remove, add_section or flag."),
                "name": s("The list (or the new section's name for add_section)."),
                "symbols": {"type": "array", "items": {"type": "string"}, "description": "Tickers or ids, e.g. BTCUSDT, NASDAQ:AAPL."},
                "new_name": t("string"), "list": t("string"), "color": t("string"),
            }),
            &["action"]
        ),
        tool(
            "screener",
            "The Screener tab. Actions: get (setup, the lists there are, fields); set or run, either taking {universe?: a watchlist or custom index name, or a hotlist, whose symbols follow the market (crypto, us or india, then gainers, losers or volume, e.g. \"crypto volume\"; india has no volume) (for other symbols make a watchlist first), timeframe?, filters?: [{field, op: above|below|crossed_above|crossed_below, value or against (another field, e.g. rsi crossed_above script for its MA, last above sma50), within? (crosses: on any of the last N bars, 1-20, default 1), closed? (true: leave out the bar still forming)}] (crossed_above 60 = above 60 now and at or below it the bar before: a fresh cross, not already above), scripts?: [{builtin or file, plot?, inputs?: {input id: value}}] (up to 15 script columns, in order; replaces them all; [] clears), script?: one such (the same as a list of one), columns?: the only columns to show, as field names (the rest are hidden; \"scripts\" = every script column, \"all\" = everything), hide?: columns to hide, show?: hidden ones to bring back}; results; to_watchlist {name, top?, replace?} makes a watchlist of the symbols that match, in the table's order. To save the setup for later, use templates (kind screener). live (set or run) keeps the table up to date while it shows; only when the user wants to keep watching, as it uses up request limits. Without it, run again for fresh numbers. run waits for the results (filtered rows, best change first; for a custom index its members, \"index\" is the index itself, and members_up and members_down count its rising and falling members). Fields: last, change, perf_week, perf_month, volume, rel_volume, rsi, sma50, sma200, atr, then script, script_2, … for the script columns (get names them).",
            json!({
                "action": s("get, set, run, results or to_watchlist."),
                "name": t("string"), "replace": t("boolean"),
                "universe": t("string"), "timeframe": t("string"), "live": t("boolean"),
                "columns": {"type": "array", "items": {"type": "string"}, "description": "For set or run: the only columns the table shows, e.g. [\"last\", \"change\", \"scripts\"]. It only changes the table, not the results."},
                "hide": {"type": "array", "items": {"type": "string"}}, "show": {"type": "array", "items": {"type": "string"}},
                "filters": {"type": "array", "items": {"type": "object"}},
                "script": t("object"), "scripts": {"type": "array", "items": {"type": "object"}, "description": "Script columns: [{builtin or file, plot?, inputs?}]."},
                "top": {"type": "integer", "description": "For results: how many rows (default 50, no maximum). run answers with the first 50; when passing_filters is more, ask results for the rest with a higher top."},
            }),
            &["action"]
        ),
        tool(
            "strategy_settings",
            "The Strategy settings of a strategy on the chart (what strategy(...) declares, overridden as the user would in the dialog). Without set, shows them. set {initial_capital, default_qty_type: fixed|cash|percent_of_equity, default_qty_value, pyramiding, commission_type: percent|cash_per_contract|cash_per_order, commission_value, slippage, process_orders_on_close, margin_long, margin_short}; reset: true goes back to the script's. range sets the dates it trades in, loading their history: chart (the candles the chart has), 3m, 1y, 5y, all, or two dates like 2025-01-01..2025-12-31; strategy_report has loading: true until it's in.",
            json!({
                "file": s("Optional: the strategy's script file."),
                "set": {"type": "object"},
                "reset": {"type": "boolean"},
                "range": t("string"),
            }),
            &[]
        ),
        tool(
            "strategy_lab",
            "The Strategy Lab on the chart's strategy. Actions: get (setup and its inputs), set or run, either taking {mode: optimize|walk_forward|monte_carlo|portfolio, params?: [{input, on?, from?, to?, step?}], method?: grid|random|bayesian, trials?, objective?: net_profit|profit_factor|sharpe|sortino|percent_profitable|max_drawdown|return_over_drawdown|cagr, min_trades?, in_sample?, out_sample?, anchored?, mc_runs?, mc_method?: shuffle|bootstrap, ruin_pct?, universe? (portfolio: a watchlist or custom index name), bars?}; results; apply {rank?} puts an optimizer result's inputs on the chart; stop. run waits for the results.",
            json!({
                "action": s("get, set, run, results, apply or stop."),
                "mode": t("string"), "method": t("string"), "objective": t("string"),
                "params": {"type": "array", "items": {"type": "object"}},
                "trials": t("integer"), "min_trades": t("integer"),
                "in_sample": t("integer"), "out_sample": t("integer"), "anchored": t("boolean"),
                "mc_runs": t("integer"), "mc_method": t("string"), "ruin_pct": t("number"),
                "universe": t("string"), "bars": t("integer"), "rank": t("integer"),
            }),
            &["action"]
        ),
        tool(
            "paper_trading",
            "The paper trading accounts (simulated; never real money). Actions: account (the one in use: settings, balance, margin, positions, orders, fills; and the others' settings), order {symbol?, side: buy|sell, qty, type?: market|limit|stop|stop_limit|trailing, price?, limit?, offset?, take_profit?, stop_loss?}, cancel {order_id}, modify {order_id, price}, close {symbol?}; create_account {name?, capital?, currency?, commission?, slippage?, leverage?} (becomes the one in use; unset values copy the current account), account_settings {same, for the one in use; capital keeps the P&L made; currency only before it trades}, switch_account {name}, reset_account, delete_account (the one in use). currency: USD, INR, EUR… or \"\" for each symbol's own; commission and slippage in %; leverage 1 = cash. Orders fill in regular market hours only; placed outside them, a market order or a close waits for the open. symbol defaults to the chart's.",
            json!({
                "action": s("account, order, cancel, modify, close, create_account, account_settings, switch_account, reset_account or delete_account."),
                "name": t("string"), "capital": t("number"), "currency": t("string"),
                "commission": t("number"), "slippage": t("number"), "leverage": t("number"),
                "symbol": t("string"), "side": t("string"), "qty": t("number"), "type": t("string"),
                "price": t("number"), "limit": t("number"), "offset": t("number"),
                "take_profit": t("number"), "stop_loss": t("number"), "order_id": t("integer"),
            }),
            &["action"]
        ),
        tool(
            "alerts",
            "The user's alerts. Actions: list; create {one thing to watch, symbol? or watchlist?, op?: crossing|crossing_up|crossing_down|greater_than|less_than, freq?: once|once_per_bar|once_per_bar_close|every_time, timeframe?, extended_hours? (US stocks: also pre-market, after hours and overnight; default as the chart), expires_days?, message?, name?}. What to watch: value (a price); change_pct (a move in %, e.g. 5, with op up, down or either; over bars? bars of timeframe?, default 1 day); drawing (a line's id from drawings list: the price against it, following it if it moves); indicator with plot? (a plot of a study on the chart against value, or against the price without value); indicator with script_alert (a script's alertcondition title, or \"any\" for its alert() calls). watchlist: a list's name, every symbol in it watched on its own (for change_pct and indicators, not a price or a drawing); delete {id}; pause {id}; resume {id}; move {id, price, condition?} (a price alert's level, as dragging its line; condition: which of several, from 1); edit {id, name?, message?, freq?, expires_days? (0 = never), extended_hours?, conditions?}; quiet {on} (no sounds for any alert; they still fire, are logged and sent), snooze_all {on} (none is watched until on: false); delete_all {confirm: true} (every alert, no undo: ask the user first). conditions: 2 to 4 things to watch in one alert that rings when all are true at once, each an object with the fields above ({value, op}, {drawing, op}, {indicator, plot?, value?, op}, {indicator, script_alert}, {change_pct}), on one symbol and one timeframe (default the chart's); a cross or a script's alert stays true until its bar closes, and freq is once_per_bar_close unless told. tell_chat: true on create also notes it in this chat when it fires, and you're told with the user's next message (use it when the user wants to hear about it here).",
            json!({
                "action": s("list, create, edit, delete, pause, resume, move, quiet, snooze_all or delete_all."), "on": t("boolean"),
                "price": t("number"), "confirm": t("boolean"),
                "value": t("number"), "op": t("string"), "symbol": t("string"),
                "indicator": t("string"), "plot": t("string"), "freq": t("string"),
                "message": t("string"), "name": t("string"), "id": t("integer"),
                "change_pct": t("number"), "bars": t("integer"), "drawing": t("integer"), "script_alert": t("string"),
                "watchlist": t("string"), "timeframe": t("string"), "expires_days": t("integer"),
                "extended_hours": t("boolean"), "tell_chat": t("boolean"),
                "conditions": {"type": "array", "items": {"type": "object"}}, "condition": t("integer"),
            }),
            &["action"]
        ),
        tool(
            "open_panel",
            "Opens a bottom-panel tab so the user sees it, and sets how tall that panel and how wide the side panel (the one on the right: the watchlist, this chat, …) are: screener, seasonality, indices, editor, report (Strategy Report), lab (Strategy Lab), paper, alerts (log); none closes the panel. side opens a panel on the right: watchlist, alerts, object_tree, data_window, hotlists, order_flow, calendar, news, notifications or agent (this chat); none closes it. It takes this chat's place (the user gets back with the agent button on the right edge), so open one only when they ask to see it; to read what's in it, use its tool.",
            json!({
                "tab": s("The tab. Left out with a size: the tab that's open (or was last)."),
                "size": s("How tall the panel is: small, half (the chart and the panel share the window, e.g. to show the chart and the report at once), large, max (the panel alone, no chart), or the panel's share in percent, like 40. Left out: as it is."),
                "side": s("The panel on the right, as above. Left out: as it is."),
                "side_width": s("How wide the side panel is: narrow, normal, wide, max, or its share of the window's width in percent, like 30 (it goes from 220 to 560 points). On its own it leaves the bottom panel as it is."),
            }),
            &[]
        ),
        tool(
            "desk",
            "Desks: each is an arrangement of the app's panels with workspaces and layouts of its own. The main one has every panel, in two docks round the charts (its docks and charts can move to another side; nothing comes off); the others have the panels the user put on them. The context names the one the user is on, what's on it and the other desks; everything you do happens there. A tool whose panel isn't on the desk works in the background and answers the same: give the user the results, and offer to add the panel if they'd want it in view. Actions: get {desk?}: its panels, where they are and how big. add {panel, where?: left|right|top|bottom|tab, beside?, size?}: puts a panel on it: along that side of the desk, or of beside; tab makes it a tab of beside's (beside alone does too); without where it goes to its usual place. move takes the same. remove {panel}. resize {panel, size}. fold and unfold {panel} collapse it to its icons and open it (Drawing tools: hides the toolbar, leaving a button in the charts' corner, and brings it back). maximize {panel} gives it the whole desk for now, restore brings the rest back. switch {desk}: takes the user there to stay. visit {desk}: takes the user, this chat and a copy of the chart to a desk made for the job (e.g. one with the Strategy Lab, for optimizing); when you've answered they go back by themself, with what you changed on the chart; back returns sooner. new {name?, panels}: makes one and shows it; panels: names, or {panel, where, beside, size}, the first being the main one. rename {desk?, name}, duplicate {desk?, name?}, delete {desk} (asks for confirm), window {desk?} (a window of its own, for another monitor). A panel is named by its title, or by where it is: left, right, top, bottom, middle (that whole stack of tabs). size: its share of the desk in percent.",
            json!({
                "action": s("get, add, move, remove, resize, fold, unfold, maximize, restore, switch, visit, back, new, rename, duplicate, delete or window."),
                "desk": s("A desk's name (default: the one the user is on)."),
                "panel": s("Charts, Watchlist, Agent, Editor, Strategy Report, Strategy Lab, Paper Trading, Order flow, Alerts, Screener, Hotlists, Overview, Indices, Seasonality, News, Calendar or Object tree; or the charts' bars: Chart toolbar, Drawing tools, Date ranges."),
                "where": s("left, right, top, bottom or tab."),
                "beside": s("A panel on the desk, or a side."),
                "size": t("number"),
                "name": t("string"),
                "panels": {"type": "array", "description": "For new, e.g. [\"Charts\", {\"panel\": \"Editor\", \"where\": \"bottom\", \"size\": 40}]."},
                "confirm": t("boolean"),
            }),
            &["action"]
        ),
        tool(
            "calendar",
            "The Calendar panel (read only): market holidays, early closes and special sessions (e.g. Muhurat trading) in the next days, and the active chart symbol's dividends, splits and earnings (reported EPS against the estimate, and the next report). Without markets: the chart's exchange, the US and India.",
            json!({
                "markets": {"type": "array", "items": {"type": "string"}, "description": "us, india, all, or an exchange's city: london, frankfurt, paris, zurich, tokyo, hong kong, shanghai, seoul, taipei, singapore, sydney, toronto, sao paulo."},
                "days": {"type": "integer", "description": "How far ahead (default 120, at most 365)."},
            }),
            &[]
        ),
        tool(
            "order_flow",
            "The Order flow panel: the live order book and trades of the active chart's crypto symbol, from its exchange (stocks and forex have none). Actions: book {levels?, group?} what's waiting, grouped, with running totals (the Book tab); delta {window?: 5s|30s|1m|5m, levels?} per price around the last trade: bids and asks added or pulled, bought and sold, over the window (the Delta tab); traded {levels?} bought and sold at each price since the panel started or was reset (the DOM tab's Sold and Bought); trades {seconds?: at most 300} the tape a second at a time; open {tab?: book|delta|dom} shows the panel. levels: per side (default 20, at most 100); group: the price step, one of group_choices. Amounts are in the base asset. The feed starts if the panel is closed; the first read can wait a few seconds.",
            json!({
                "action": s("book, delta, traded, trades or open."),
                "levels": t("integer"), "group": t("number"), "window": t("string"),
                "seconds": t("integer"), "tab": t("string"),
            }),
            &["action"]
        ),
        tool(
            "seasonality",
            "The Seasonality tab: the active chart symbol's monthly returns (% each month vs the month before, whole_year vs last year's close), a row per year, and per column how many rises and falls and the average. Open another symbol first to see its. from_year/to_year pick the years (and move the tab's slider); without them, the years the tab shows.",
            json!({"from_year": t("integer"), "to_year": t("integer")}),
            &[]
        ),
        tool(
            "market_overview",
            "The market overview (the button beside the layout grid): every member of the S&P 500 (market us), the NIFTY 500 (india) or the largest coins (crypto), by sector. It shows a heatmap or a chart of the sectors (or of one sector's members). Actions: open {market?, period?, chart?, sector?, lines?, best?, worst?, show?, hide?} shows it in place of the charts, and changes it while it's open (only what you pass); close shows the charts again; get {market?, period?, sector?, chart?, top?, lines?, best?, worst?} answers with numbers without opening anything: without chart, each sector's share and size-weighted change, the largest members and the top gainers and losers (top of each, default 10); with chart, what that chart shows. chart: heatmap, all (every chart at once, small), performance (each one's % change as a line, from the same start), leaders (ranked, against the market), returns (every period at once), rotation (relative strength and its momentum: leading, weakening, lagging or improving), correlation, contribution (points each added to the market's move). sector zooms into one (\"all\": back to every sector). Performance's lines: best and worst show only the so many best and worst over the period (best: 5), lines only the named ones, show/hide turn some on or off; \"market\" is the dashed one. To analyse a chart, get it: you can't see the screen, but get gives every number behind it (the whole correlation matrix too) and findings, what stands out. chart all gives every chart at once: use it for \"what do these charts tell me\", and say what it means (who leads, what's turning, what moves together, what drove the market), not the numbers one by one. To show the user, open it too.",
            json!({
                "action": s("open, close or get."),
                "market": s("us, india or crypto (default: the one showing)."),
                "period": s("1D, 1W, 1M, 3M, 6M, YTD or 1Y (default: the one showing)."),
                "chart": s("heatmap, all, performance, leaders, returns, rotation, correlation or contribution."),
                "sector": t("string"),
                "lines": {"type": "array", "items": {"type": "string"}},
                "show": {"type": "array", "items": {"type": "string"}},
                "hide": {"type": "array", "items": {"type": "string"}},
                "best": t("integer"), "worst": t("integer"),
                "top": t("integer"),
            }),
            &["action"]
        ),
        tool(
            "custom_index",
            "The user's custom indices (Indices tab): baskets weighted like NSE's indices (free-float market cap by default, base 1000, rebalanced 1 April and 1 October keeping the level), charted as CUSTOM:<TICKER>. Actions: list; get {name} (value, day change, the index's metrics and every member's weight, price and metrics: returns, P/E, EV/EBITDA, growth, margins, RSI, vs 50/200 SMA); compare (every index's numbers side by side); get or compare with view (a chart, below) and period gives that chart's numbers and findings instead; create {name, symbols, weighting?: free_float|market_cap|equal, icon?, color?}; edit {name, new_name?, symbols? (replaces the members), add?, remove?, weighting?, icon?, color?} (a member change rebalances); icon is its logo: a word like bank, car or pill, or one emoji; color its colour: #RRGGBB or a name (auto for either, or left out of create: picked from the index's name); exclude/include {name, symbols} unticks or ticks members on the board: left-out members stay listed but don't count, and the index is rebuilt over its whole history from the ticked ones; The index reaches back as far as its oldest member's prices; a younger member joins the day after it lists (chain-linked, level kept), as NSE adds a stock. get shows each member's history_years and prices_since; rebalance {name} (fresh share counts, new weights, same level); delete {name}; open {name or \"compare\", view?: table, map or a chart of its members (all, performance, leaders, returns, rotation, correlation, valuation, contribution), period? (1D to 1Y), metric? (the map's colour, or valuation's measure)} shows it on the Indices tab and the chart. create, edit and rebalance answer with the board once the members' data is in.",
            json!({
                "action": s("list, get, compare, create, edit, include, exclude, rebalance, delete or open."),
                "name": s("The index's name or ticker."),
                "symbols": {"type": "array", "items": {"type": "string"}, "description": "Tickers or ids, e.g. NSE:MARUTI, NASDAQ:AAPL."},
                "add": {"type": "array", "items": {"type": "string"}},
                "remove": {"type": "array", "items": {"type": "string"}},
                "new_name": t("string"), "weighting": t("string"),
                "icon": t("string"), "color": t("string"),
                "view": t("string"), "period": t("string"), "metric": t("string"),
            }),
            &["action"]
        ),
        tool(
            "scripting_guide",
            "How to write Opentern scripts in Luau, JavaScript, TypeScript and Python (Pine follows TradingView's Pine Script v5/v6). Read it before writing a non-Pine script.",
            json!({}),
            &[]
        ),
        tool(
            "help",
            "How to use one of Opentern's tools: what each action does and every argument it takes. Without topic, every tool in a line. Topic scripting: the scripting API for Luau, JavaScript, TypeScript and Python scripts, and notes on Pine (bundled libraries, where others go).",
            json!({"topic": s("A tool's name (e.g. drawings), or scripting.")}),
            &[]
        ),
        tool(
            "settings",
            "Settings as the user changes them in Settings and the Chart settings dialog. get: every setting below with its value now and what it takes. set {chart?: {…}, scope?, app?: {…}}. chart (the Chart settings dialog; scope: chart = the active one, workspace = every chart in this workspace (default), all = every chart and new ones): line_width, baseline_level, box_size, atr_length, pnf_reversal, line_break, row_ticks, imbalance, precision, timezone (exchange, utc, local or e.g. Asia/Kolkata), extended_hours (pre-market, after-hours and overnight bars), show_body, show_borders, show_wick, color_on_prev_close; the status line: show_title, show_session (the extended hours' name beside their icon), show_ohlc, show_bar_change, show_volume (the figure only: the volume bars are the Volume indicator, so indicator hide), show_study_titles, show_study_inputs, show_study_values; scales and lines: last_price_line, last_price_label, countdown, ext_price_label, ext_price_line, pre_market_color, after_hours_color, overnight_color (US stocks' extended hours: the background behind the bars), pre_market_label_color, after_hours_label_color, overnight_label_color (their price label and line, icon and name); each #RRGGBB, a name, or null for the usual, study_labels, high_low_labels, price_only, alert_tags, alert_lines, alert_width, alert_style, event_marks (dividends, splits, earnings, rollovers), scale_font; the canvas: top_margin, bottom_margin, right_margin, gradient, show_grid_vert, show_grid_horz, crosshair_style, watermark. Other colours are appearance's and the chart type chart_view's. app: timezone (every chart's), hidden_files (bool: in the Editor's explorer), symbol_logos (bool), large_numbers {us?, india?, crypto?: millions or lakhs}, alert_sound {tone?, repeat?: until_stopped or a count, volume?: 0-100}, when_closed: pause, keep_checking or keep_checking_after_restart (alerts while Opentern is closed). The rest of Settings (shortcuts, data providers, agents, folders, language, the proxy, updates) is the user's to change.",
            json!({
                "action": s("get or set."),
                "chart": {"type": "object", "description": "For set: chart settings by name, e.g. {\"show_volume\": false, \"timezone\": \"utc\"}."},
                "scope": s("chart, workspace (default) or all."),
                "app": {"type": "object", "description": "For set: e.g. {\"symbol_logos\": false, \"alert_sound\": {\"tone\": \"harp\"}}."},
            }),
            &["action"]
        ),
    ])
}

pub(crate) fn text(t: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": t.into()}]})
}

pub(crate) fn error(t: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": t.into()}], "isError": true})
}

/// JSON for the agent: compact, as indentation is a fifth or more of a
/// big answer's tokens and models read it just as well.
pub(crate) fn json_text(v: &Value) -> Value {
    text(serde_json::to_string(v).unwrap_or_default())
}

pub(crate) fn pretty(v: &Value) -> Value {
    json_text(v)
}

/// A path an agent gave, as the scripts folder's own name for the file:
/// relative to it, with `/` between the parts. `None` when it's elsewhere.
pub(super) fn in_scripts(dir: &std::path::Path, raw: &str) -> Option<String> {
    use std::path::{Component, Path};
    let p = Path::new(raw.trim());
    let rel = if p.is_absolute() { p.strip_prefix(dir).ok()? } else { p };
    let rel = rel.to_string_lossy().replace('\\', "/");
    let mut parts = Vec::new();
    for c in Path::new(&rel).components() {
        match c {
            Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => return None,
        }
    }
    // (`C:\x` isn't a full path anywhere but on Windows.)
    let drive = parts.first().is_some_and(|p| p.len() == 2 && p.ends_with(':'));
    (!parts.is_empty() && !drive).then(|| parts.join("/"))
}

impl App {
    /// One MCP message from Claude. Returns the JSON-RPC reply, or `None`
    /// when it will come later (a symbol search).
    pub(crate) fn claude_mcp(&mut self, chat: u64, request: &str, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let reply = |result: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": result}));
        match msg["method"].as_str().unwrap_or("") {
            "initialize" => reply(json!({
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")},
            })),
            "tools/list" => reply(json!({"tools": super::surface::surface()})),
            "tools/call" => {
                let public = msg["params"]["name"].as_str().unwrap_or("").to_string();
                let args = msg["params"]["arguments"].clone();
                let args = if args.is_null() { json!({}) } else { args };
                crate::diag::crumb(format!("claude tool {public}"));
                let (name, args) = super::surface::route(&public, &args);
                if name == "help" {
                    return reply(self.tool_help(chat, &args));
                }
                match self.claude_tool(chat, request, &id, &name, &args) {
                    Some(r) => {
                        let r = self.with_usage(chat, &public, r);
                        reply(self.aside(chat, r))
                    }
                    None => None,
                }
            }
            // Notifications and anything else: an empty result.
            _ => reply(json!({})),
        }
    }

    /// Does what a tool call asks: its answer, or `None` when it comes
    /// later (`tool_answer`). Called through `claude_tool` (`cursor.rs`).
    pub(super) fn run_tool(&mut self, chat: u64, request: &str, id: &Value, name: &str, a: &Value) -> Option<Value> {
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        Some(match name {
            "get_chart" => {
                let mut o = self.chart_summary();
                if let Some(why) = self.covered(crate::desk::Piece::Charts) {
                    o["the_user_cant_see_it"] = json!(why);
                }
                pretty(&o)
            }
            "get_bars" => {
                if let Some(r) = self.bars_elsewhere((chat, request, id), a) {
                    return r;
                }
                let n = a.get("count").and_then(Value::as_u64).unwrap_or(100).clamp(1, 1000) as usize;
                let from = a.get("from").and_then(super::control::parse_time);
                let to = a.get("to").and_then(super::control::parse_time);
                if self
                    .wait_for_history((chat, request, id), from.unwrap_or(i64::MAX), name, a)
                    .is_some()
                {
                    return None;
                }
                let bars = &self.chart.bars;
                let hi = to.map_or(bars.len(), |t| bars.partition_point(|b| b.time <= t));
                let lo = match from {
                    Some(f) => bars.partition_point(|b| b.time < f).min(hi),
                    None => hi.saturating_sub(n),
                };
                // At most `count` bars, from the start of the range.
                let hi = hi.min(lo + n);
                let mut csv = String::from("time,open,high,low,close,volume\n");
                for b in &bars[lo..hi] {
                    csv.push_str(&format!(
                        "{},{},{},{},{},{}\n",
                        super::control::iso(b.time),
                        b.open,
                        b.high,
                        b.low,
                        b.close,
                        b.volume
                    ));
                }
                if bars.is_empty() {
                    return Some(error("The chart has no bars yet."));
                }
                if from.is_some_and(|f| bars[0].time > f) {
                    csv.push_str(&format!("# history starts at {}\n", super::control::iso(bars[0].time)));
                }
                text(csv)
            }
            "search_symbols" | "open_symbol" => {
                let open = name == "open_symbol";
                let q = s(if open { "symbol" } else { "query" });
                let then = if open { Then::Open } else { Then::List };
                return self.search_then((chat, request, id), &q, then);
            }
            // A deferred answer that was only waiting for bars.
            "_say" => text(s("text")),
            "set_timeframe" => match Timeframe::parse(&s("timeframe")) {
                Some(tf) => {
                    self.set_interval_synced(tf);
                    // Answer once the new bars are in.
                    let say = json!({"text": format!("The chart is on {} now.", tf.label())});
                    if self
                        .wait_for_history((chat, request, id), i64::MAX, "_say", &say)
                        .is_some()
                    {
                        return None;
                    }
                    text(format!("The chart is on {} now.", tf.label()))
                }
                None => error(format!(
                    "\"{}\" isn't a timeframe. Try 1m, 15m, 1h, 4h, 1D or 1W.",
                    s("timeframe")
                )),
            },
            "list_scripts" => {
                let on: Vec<&str> = self.scripts.iter().map(|r| r.file.as_str()).collect();
                let list: Vec<Value> = self
                    .script_files()
                    .iter()
                    .map(|f| {
                        json!({
                            "file": f,
                            "language": Lang::of(f).map(|l| format!("{l:?}")).unwrap_or_default(),
                            "on_chart": on.contains(&f.as_str()),
                        })
                    })
                    .collect();
                pretty(&json!({"folder": self.scripts_dir().to_string_lossy(), "scripts": list}))
            }
            "check_script" => {
                let f = self.script_arg(a);
                self.check_script(&f)
            }
            "add_script_to_chart" => {
                let f = self.script_arg(a);
                if !self.script_files().contains(&f) {
                    return Some(error(format!("There's no {f} in the scripts folder.")));
                }
                if !s("desk").is_empty() {
                    return Some(self.script_elsewhere(&f, &s("desk")));
                }
                self.agent_adds_study();
                if self.add_script(&f) {
                    let r = self.dress_added(None, format!("Confirm the inputs for {f} in Opentern."), a);
                    return Some(self.chart_pops_out(r));
                }
                match self.editor.broken.get(&f) {
                    Some(e) => error(format!("{f} doesn't compile, so it wasn't added: {e}")),
                    None => {
                        let uid = self.scripts.iter().rev().find(|r| r.file == f).and_then(|r| r.uid);
                        let r = self.dress_added(uid, format!("{f} is on the chart."), a);
                        self.chart_pops_out(r)
                    }
                }
            }
            "remove_from_chart" => {
                let uid = self.find_study(&s("name"));
                match uid {
                    Some(u) => {
                        let title = self
                            .chart
                            .studies
                            .iter()
                            .find(|st| st.uid == u)
                            .map(|st| st.title(true));
                        self.chart.remove_study(u);
                        self.sync_scripts();
                        text(format!("Removed {}.", title.unwrap_or_default()))
                    }
                    None => error(format!("Nothing called \"{}\" is on the chart.", s("name"))),
                }
            }
            "list_indicators" => {
                let q = s("query").to_lowercase();
                let list: Vec<Value> = opentern_series::builtins::all()
                    .iter()
                    .filter(|m| q.is_empty() || m.name.to_lowercase().contains(&q) || m.id.contains(&q))
                    .map(|m| json!({"id": m.id, "name": m.name}))
                    .collect();
                pretty(&json!(list))
            }
            "add_indicator" => {
                let q = s("id").to_lowercase();
                let all = opentern_series::builtins::all();
                let m = opentern_series::builtins::by_id(&q)
                    .or_else(|| all.iter().find(|m| m.name.to_lowercase() == q))
                    .or_else(|| all.iter().find(|m| m.name.to_lowercase().contains(&q)));
                match m {
                    Some(m) => {
                        self.agent_adds_study();
                        let had: Vec<u64> = self.chart.studies.iter().map(|s| s.uid).collect();
                        self.add_study(m);
                        let uid = self.chart.studies.iter().map(|s| s.uid).find(|u| !had.contains(u));
                        let r = self.dress_added(uid, format!("Added {} to the chart.", m.name), a);
                        self.chart_pops_out(r)
                    }
                    None => error(format!(
                        "There's no built-in called \"{}\". Try list_indicators.",
                        s("id")
                    )),
                }
            }
            "symbol_info" => return self.tool_symbol_info((chat, request, id), a),
            "export" => return self.tool_export((chat, request, id), a),
            "debug_script" => return self.tool_debug((chat, request, id), a),
            "strategy_report" => match self.strategy_for(a) {
                Some(run) => {
                    let csv = crate::strategy::trades_csv(&run.broker, &self.chart.tz);
                    let rows = opentern_engine::quant::export::rows(&csv);
                    let latest = &rows[rows.len().saturating_sub(20).max(1)..];
                    let trades = format!("{}{}", rows[0], latest.concat());
                    let (uid, report) = (
                        run.uid,
                        pretty(&json!({
                            "strategy": run.name,
                            "symbol": self.chart.symbol.id,
                            "timeframe": self.chart.tf.label(),
                            "bars": run.curves.len(),
                            "dates": self.range_json(run.uid),
                            "units": "Money is in the account currency. Fields ending in _pct are already percentages (12.5 means 12.5%); drawdown and run-up _pct are relative to the initial capital, as in TradingView.",
                            "report": run.report,
                            "latest_trades_csv": trades,
                            "trades_time_zone": super::analyst::zone_name(&self.chart.tz),
                        })),
                    );
                    // Shown to the user too, unless they're writing a script.
                    if !self.writing_script() {
                        self.strategies.selected = Some(uid);
                        self.agent_opens(chat, crate::desk::Piece::Tab(crate::shell::Tab::Report));
                    }
                    report
                }
                None => error("There's no strategy on the chart. Add a strategy script first."),
            },
            "open_in_editor" => self.tool_open_in_editor(a),
            "editor" => self.tool_editor(chat, a),
            "scripting_guide" => text(GUIDE),
            "help" => self.tool_help(chat, a),
            "settings" => self.tool_settings(a),
            "chart_view" => match self.tool_chart_view_more(a) {
                Some(v) => v,
                None => return self.tool_chart_view((chat, request, id), a),
            },
            "indicator" => self.tool_indicator(a),
            "drawings" => match self.tool_drawings_more(a) {
                Some(v) => v,
                None => return self.tool_drawings((chat, request, id), a),
            },
            "replay" => return self.tool_replay((chat, request, id), a),
            "snapshot" => return self.tool_snapshot((chat, request, id), a),
            "watchlist" => return self.tool_watchlist((chat, request, id), a),
            "screener" => return self.tool_screener((chat, request, id), a),
            "strategy_settings" => self.tool_strategy_settings(a),
            "strategy_lab" => return self.tool_strategy_lab((chat, request, id), a),
            "paper_trading" => self.tool_paper(a),
            "alerts" => {
                let before: Vec<i64> = self.alerts.list.iter().map(|(x, _)| x.id).collect();
                let r = match self.tool_alerts_more(a) {
                    Some(v) => v,
                    None => self.tool_alerts(a),
                };
                // A new alert that reports in this chat when it fires.
                if a.get("tell_chat").and_then(Value::as_bool) == Some(true) && !r["isError"].as_bool().unwrap_or(false)
                {
                    let new: Vec<i64> = self
                        .alerts
                        .list
                        .iter()
                        .map(|(x, _)| x.id)
                        .filter(|x| !before.contains(x))
                        .collect();
                    if let Some(c) = self.claude.chat_mut(chat) {
                        c.alerts.extend(new);
                        self.claude.dirty = true;
                    }
                }
                r
            }
            "workspaces" => self.tool_workspaces(a),
            "appearance" => self.tool_appearance(a),
            "templates" => return self.tool_templates((chat, request, id), a),
            "layouts" => self.tool_layouts(a),
            "news" => return self.tool_news((chat, request, id), a),
            "undo" => self.tool_undo(chat, a),
            "open_panel" => self.tool_open_panel(a),
            "desk" => return self.tool_desk((chat, request, id), a),
            "seasonality" => return self.tool_seasonality((chat, request, id), a),
            "calendar" => self.tool_calendar(a),
            "order_flow" => return self.tool_order_flow((chat, request, id), a),
            "custom_index" => return self.tool_custom_index((chat, request, id), a),
            "market_overview" => return self.tool_overview((chat, request, id), a),
            other => error(format!("Opentern has no tool called {other}.")),
        })
    }

    /// `help {topic}`: a tool's how-to, which this chat then has.
    pub(super) fn tool_help(&mut self, chat: u64, a: &Value) -> Value {
        let topic = ["topic", "tool", "name"]
            .iter()
            .find_map(|k| a.get(*k).and_then(Value::as_str))
            .unwrap_or("");
        match super::surface::help(topic) {
            Ok(t) => {
                if let Some(c) = self.claude.chat_mut(chat) {
                    c.helped.insert(super::control::norm(topic));
                }
                text(t)
            }
            Err(e) => error(e),
        }
    }

    /// A public tool's first failed call in a chat brings its how-to along,
    /// so a wrong guess at its arguments costs one round, not two.
    pub(super) fn with_usage(&mut self, chat: u64, public: &str, mut r: Value) -> Value {
        if !r["isError"].as_bool().unwrap_or(false) || !super::surface::is_public(public) {
            return r;
        }
        // (Nothing was wrong with how it was called.)
        if (r["content"][0]["text"].as_str()).is_some_and(|t| t.starts_with(crate::desk::NOT_DONE)) {
            return r;
        }
        let key = super::control::norm(public);
        let Some(c) = self.claude.chat_mut(chat) else { return r };
        if !c.helped.insert(key) {
            return r;
        }
        let Ok(how) = super::surface::help(public) else {
            return r;
        };
        if let Some(t) = r["content"][0]["text"].as_str() {
            r["content"][0]["text"] = json!(format!("{t}\n\nHow to use {public}:\n{how}"));
        }
        r
    }

    /// A script argument, however Claude names it (`file`, `path`,
    /// `file_path`), relative to the scripts folder.
    pub(crate) fn script_arg(&self, a: &Value) -> String {
        let raw = ["file", "path", "file_path", "name"]
            .iter()
            .find_map(|k| a.get(*k).and_then(Value::as_str))
            .unwrap_or("")
            .trim();
        in_scripts(&self.scripts_dir(), raw).unwrap_or_else(|| raw.to_string())
    }

    /// The scripts folder's file `file` (as `script_arg` gives it), by the
    /// name it has there: one key per file, or the Editor opens it twice.
    /// `None`: there's no such file, or it's outside the folder.
    pub(crate) fn script_at(&self, file: &str) -> Option<String> {
        let root = self.scripts_dir();
        let key = in_scripts(&root, file)?;
        let path = root.join(&key);
        if !path.is_file() {
            return None;
        }
        // Windows and macOS find "a.pine" for "A.pine".
        let files = self.explorer_files();
        if files.contains(&key) {
            return Some(key);
        }
        let as_it_is = files
            .into_iter()
            .find(|f| crate::editor::same_file(&root.join(f), &path));
        Some(as_it_is.unwrap_or(key))
    }

    /// The user is in the middle of a script.
    pub(super) fn writing_script(&self) -> bool {
        self.tab_shows(crate::shell::Tab::Editor) && self.editor.docs.iter().any(|d| d.dirty())
    }

    /// The strategy run a call names by its file, else the current one.
    pub(super) fn strategy_for(&self, a: &Value) -> Option<&crate::strategy::StrategyRun> {
        let f = self.script_arg(a);
        let uid = self
            .scripts
            .iter()
            .find(|r| !f.is_empty() && r.file == f)
            .and_then(|r| r.uid);
        match uid {
            Some(u) => self.strategies.runs.iter().find(|r| r.uid == u),
            None => self.strategies.current(),
        }
    }

    fn check_script(&mut self, file: &str) -> Value {
        if file.is_empty() {
            return error("Say which script: check_script needs \"file\", a path relative to the scripts folder.");
        }
        let src = self
            .script_at(file)
            .map(|f| std::fs::read_to_string(self.scripts_dir().join(f)));
        let Some(Ok(src)) = src else {
            return error(format!("Couldn't read {file} from the scripts folder."));
        };
        let Some(lang) = Lang::of(file) else {
            return error("That isn't a script Opentern runs (.pine, .luau, .js, .ts or .py).");
        };
        let meta = match lang {
            Lang::Python => {
                return text(
                    "Python scripts are checked when they run: add it to the chart and call get_chart for errors.",
                );
            }
            Lang::Pine => opentern_pine::compile(&src, file, self.pine_env())
                .map(|s| {
                    let kind = format!("{:?}", s.kind()).to_lowercase();
                    (kind, s.meta())
                })
                .map_err(|e| e.to_string()),
            _ => opentern_script::inproc::compile(
                crate::pine_host::inproc_lang(lang),
                &src,
                file,
                crate::pine_host::syminfo_of(&self.chart.symbol),
            )
            .map(|s| ("script".to_string(), s.meta()))
            .map_err(|e| e.to_string()),
        };
        match meta {
            Ok((kind, m)) => pretty(&json!({
                "ok": true,
                "kind": kind,
                "title": m.name,
                "inputs": m.inputs.iter().map(|i| i.title.to_string()).collect::<Vec<_>>(),
                "plots": m.plots.iter().map(|p| p.title.to_string()).collect::<Vec<_>>(),
            })),
            Err(e) => error(format!("{file} doesn't compile. {e}")),
        }
    }

    /// The active chart, for `get_chart` and each message's context.
    pub(crate) fn chart_summary(&self) -> Value {
        let c = &self.chart;
        let prec = c.precision();
        let last: Vec<Value> = c.bars[c.bars.len().saturating_sub(3)..]
            .iter()
            .map(|b| {
                json!({
                    "time": jiff::Timestamp::from_millisecond(b.time).map(|t| t.to_string()).unwrap_or_default(),
                    "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume,
                })
            })
            .collect();
        // (Bricks have no end of their own.)
        let end = c
            .bars
            .last()
            .filter(|_| !c.style.kind.time_free())
            .map(|b| crate::strategy::bar_end(&c.symbol, c.tf, b.time, c.shows_ext()));
        let studies: Vec<Value> = c
            .studies
            .iter()
            .map(|st| {
                let n = c.bars.len();
                let values: serde_json::Map<String, Value> = st
                    .meta()
                    .plots
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| !p.style.colors_only())
                    .filter_map(|(i, p)| {
                        let v = st.inst.out.plots.get(i)?.get(n.checked_sub(1)?)?;
                        Some((
                            p.title.to_string(),
                            if v.is_finite() {
                                json!(crate::format::price(*v, prec.max(2)))
                            } else {
                                Value::Null
                            },
                        ))
                    })
                    .collect();
                let run = self.scripts.iter().find(|r| r.uid == Some(st.uid));
                json!({
                    "title": st.title(true),
                    "script_file": run.map(|r| r.file.clone()),
                    "kind": run.map(|r| r.kind.clone()).filter(|k| !k.is_empty()).unwrap_or_else(|| "indicator".into()),
                    "visible": st.visible,
                    "latest_values": values,
                    "error": run.and_then(|r| r.error.clone()),
                })
            })
            .collect();
        // Scripts that failed before they ever got on the chart.
        let failing: Vec<Value> = self
            .scripts
            .iter()
            .filter(|r| r.uid.is_none())
            .filter_map(|r| r.error.as_ref().map(|e| json!({"script_file": r.file, "error": e})))
            .collect();
        json!({
            "symbol": c.symbol.id,
            "description": c.symbol.description,
            "kind": format!("{:?}", c.symbol.kind).to_lowercase(),
            "currency": c.symbol.currency,
            "timeframe": c.tf.label(),
            "chart_type": c.style.kind.name(),
            "bars_loaded": c.bars.len(),
            "last_bars": last,
            "last_bar_closes": end.map(super::control::iso),
            "last_bar_finished": end.map(|e| (c.replaying() && c.replay_half().is_none()) || e <= jiff::Timestamp::now().as_millisecond()),
            "extended_hours": self.extended_json(&c.symbol),
            "studies": studies,
            "scripts_not_on_chart_because_of_errors": failing,
            "editor_file": self.editor.doc().filter(|d| !d.readonly).map(|d| d.key.clone()),
            "charts_in_layout": self.chart_count(),
        })
    }

    /// Starts a symbol search whose best match `then` gets used. Answers
    /// later (`None`), or at once with an error.
    pub(crate) fn search_then(
        &mut self,
        (chat, request, id): (u64, &str, &Value),
        q: &str,
        then: Then,
    ) -> Option<Value> {
        let q = q.trim();
        if q.is_empty() {
            return Some(error("Give a symbol or search text."));
        }
        self.claude.search_seq += 1;
        let seq = SEARCH_BASE + self.claude.search_seq;
        self.hub.send(opentern_data::Request::Search {
            seq,
            query: q.to_string(),
            filter: Default::default(),
        });
        self.claude.pending.push(Pending {
            chat,
            request: request.to_string(),
            id: id.clone(),
            seq,
            query: q.to_string(),
            then,
        });
        None
    }

    /// Search results for one of the agent's lookups.
    pub(crate) fn claude_search_done(&mut self, seq: u64, results: Vec<opentern_core::Symbol>) {
        let Some(i) = self.claude.pending.iter().position(|p| p.seq == seq) else {
            return;
        };
        let p = self.claude.pending.remove(i);
        let q = p.query.to_uppercase();
        let best = results
            .iter()
            .find(|s| s.id.to_uppercase() == q)
            .or_else(|| results.iter().find(|s| s.ticker().to_uppercase() == q))
            .or(results.first())
            .cloned();
        let result = match (p.then, best) {
            (Then::Watch { batch, list }, best) => {
                self.watch_found(batch, list, &p.query, best);
                return;
            }
            (Then::Index { batch }, best) => {
                self.index_found(batch, &p.query, best);
                return;
            }
            (Then::Data { req }, best) => {
                self.data_found((p.chat, &p.request, &p.id), req, best, &p.query);
                return;
            }
            (Then::List, _) => {
                let list: Vec<Value> = results
                    .iter()
                    .take(25)
                    .map(|s| json!({"id": s.id, "description": s.description, "kind": format!("{:?}", s.kind).to_lowercase()}))
                    .collect();
                if list.is_empty() {
                    error(format!("Nothing matches \"{}\".", p.query))
                } else {
                    pretty(&json!(list))
                }
            }
            (_, None) => error(format!("Nothing matches \"{}\".", p.query)),
            (Then::Open, Some(sym)) => {
                let msg = format!("The chart shows {} ({}) now.", sym.id, sym.description);
                self.open_symbol_synced(sym);
                // Answer once its bars are in, so the next call sees them.
                self.claude.waiting.push(super::control::Waiting {
                    chat: p.chat,
                    request: p.request,
                    id: p.id,
                    wait: super::control::Wait::History {
                        from: i64::MAX,
                        name: "_say".into(),
                        args: json!({"text": msg}),
                        asked_at: None,
                    },
                    since: std::time::Instant::now(),
                });
                return;
            }
            (Then::News { top }, Some(sym)) => {
                self.ask_news((p.chat, &p.request, &p.id), sym, top);
                return;
            }
            (Then::Compare(mode), Some(sym)) => {
                let msg = format!("Comparing with {} ({}).", sym.id, sym.description);
                self.add_compare(sym, mode);
                text(msg)
            }
        };
        self.tool_answer(p.chat, &p.request, &p.id, result);
    }
}

/// `scripting_guide`: the scripting API and the Pine notes.
pub(super) const GUIDE: &str = concat!(
    "# Pine Script\n\nOpentern runs Pine Script v5 and v6 natively (indicator, strategy and library scripts, ",
    "request.security, drawings, arrays/maps/matrices, UDTs, methods, enums). These libraries are bundled, so ",
    "`import` just works: TradingView/ta/14 (also 5, 7, 8, 9, 10, 12), TradingView/Color/2, TradingView/RelativeValue/4, ",
    "TradingView/RiskMetrics/3, TradingView/Strategy/5, TradingView/TechnicalRating/3, TradingView/ValueAtTime/2, ",
    "TradingView/ZigZag/9, PineCoders/Alerts/1, PineCoders/ConditionalAverages/2, PineCoders/getSeries/3, ",
    "PineCoders/lower_tf/5, PineCoders/Strings/2, PineCoders/Time/5, PineCoders/VisibleChart/5, ",
    "jdehorty/KernelFunctions/2, jdehorty/MLExtensions/3. ",
    "Other libraries go in the scripts folder as libraries/<Author>/<Name>-<version>.pine (the file for ",
    "`import someone/Waves/2` is libraries/someone/Waves-2.pine; another version of it is used, ",
    "with a note in the log, when that one is missing), or anywhere in it as a script titled library(\"Name\").\n\n",
    include_str!("../../../../docs/scripting.md")
);
