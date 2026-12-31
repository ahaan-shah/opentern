# Notes: Python, Pine, Luau/JS/TS and feeds

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## Phase 5 (done): scripting + Python
- `python/opentern`: `indicator()`, `strategy()` (+ `strategy.entry/order/exit/close/
  close_all` with per-bar `when` series), `input.int/float/bool/string/source`,
  `plot`, `hline`, `Bars` (`.close`, `["hl2"]`, `.df()` with pandas), and `ta.*` in pure
  Python with Pine semantics (no numpy needed; numpy/pandas values accepted).
- Scripts live in `<workspace>/scripts/` (shown as "Files"); the Editor tab (the Script
  Editor until Dec 2026) lists them, creates
  Python/Pine from templates, highlights, saves (Ctrl+S), adds to chart, opens in your
  own editor (the chart reloads on save), shows errors and prints. Errors also show in
  the study's legend row.
- **Hidden files** show with Ctrl+H while the explorer has the keyboard (`listnav::hears`; in
  the code it's Replace), remembered as `editor_hidden`. Only the explorer's rows take them in
  (`explorer_shows`); links, script lists and the agent's file list don't. A hidden folder is read only
  while it's open (`.venv` holds thousands), and `.git` never shows.
- The explorer also lists `.txt`, `.md`, `.csv` and pictures (`Lang::Text/Markdown/Csv/Image`;
  `Lang::of_file` vs `Lang::of`, which stays scripts only, so nothing else
  tries to run them). CSV opens as a grid (`editor/preview.rs`),
  with an Edit button. `editor/csv.rs` finds where the rows start once per text and reads
  only the rows in view; it tells `,` `;` tab and `|` apart by which splits the first
  hundred rows evenly (or Excel's `sep=` line). 4,000 files written by Python's `csv`
  read back the same (23 Dec 2026).
- **Every file the Editor or the agent's typing reads goes through `editor/encoding.rs`**
  (UTF-8 with or without its mark, UTF-16, else Windows-1252) and is saved in the encoding
  it came in. Never `read_to_string(..).unwrap_or_default()`: an unreadable file looked
  empty, and saving it lost what was there.
- `AGENTS.md` in the scripts folder is named in every agent message.
- **Markdown is a live preview** (`editor/live.rs`, as Obsidian's; no edit and
  view modes). One `TextEdit` over the raw text, so copy, undo and Find work
  as in code; `Page::read` (pulldown-cmark's offsets) says what each byte is,
  `lay` lays each line out by itself and moves the rows (indents, gaps), with
  hidden markup in a font too small to see. Rules to keep:
  - The field is drawn at zero opacity and we paint the galley, the selection
    and the cursor ourselves: egui's selection shows what's hidden. It looks
    as in code (the maintainer's pick over one page-wide block): square, each
    row as far as its text, a stub on empty lines (`Laid::selected`), the
    text in the selection's colour (`Laid::lit`).
  - Ctrl B/I (`emphasize`) go by the parsed spans, not the marks beside the selection:
    part of a phrase, or one picked with some of its hidden marks, toggles; marks never
    cross other markup or lines. With no selection: the phrase the cursor is in, and at
    its end the cursor steps out.
  - Files scroll past their end (`with_room`; the field itself is taller, so a click
    there still puts the cursor at the end).
  - A heading's style and its mark reach the line's end, trailing spaces too
    (pulldown-cmark leaves them out, and it shrank at every space typed).
  - Markup shows only where the cursor is (`Live::near`), and never changes
    while the mouse is down, for 0.3 s after a click (a double click) or
    while something is selected: nothing may move under a selection.
  - Anything half typed must lay out: `half_typed_markdown_never_breaks` reads
    a nasty note at every step. Ranges are bytes, so step by whole characters.
  - A whole job without a section counts as empty and isn't drawn.
  - Links open the web (by a click), headings and the Editor's own files only.
    Web images are never fetched (no new outbound traffic).
  - Enter sets `Editor::rise`: the new line scrolls up to about the middle
    (`keep_clear`, code too); typing only keeps two rows under the cursor.
  - A picture's edges drag (`size_handles`): laid out live from `Live::sizing`,
    written as `|W` on release (`with_width`). Backspace or Delete at one, or
    with part of it selected, takes all its markup (`picture_cut`); deleting
    the file takes it out of every note (`picture_in_notes`, `without`).
- **Undo is ours** (`editor/history.rs`), not the text field's, so buttons,
  Replace, pictures and the agent's writing are all steps: `note_changes` compares the
  text before and after each frame, and typing joins by the word. Its keys work with
  the text focused or nothing; other fields keep their own.
- **Questions over the Editor** are in `editor/ask.rs`: Delete, Save changes (a file, or
  Opentern: `hold_for_unsaved` answers the close with `CancelClose`, `leaving` lets the
  next one through, and Cancel clears the updater's restart), the new file's type (Ctrl T). Autosave
  (`editor_autosave`, off) waits for 1 s without typing and never writes over a file that
  changed on disk; Save on one asks first (`Doc::warned`: a second Save replaces it).
  Files are written beside themselves and renamed into place (`write_whole`).
  `editor_new_file` holds Ctrl T's ending, empty to ask.
- **Past versions** (Dec 2026, issue #184): ten per file, whoever replaced it. Right-click a
  file, or the ⋯ menu. `editor/past.rs` is the thread and the app's side,
  `core/src/versions.rs` the store, `dialogs/versions.rs` the dialog, `editor/diff.rs` the lines lit.
  - **It keeps a copy of every file as it is now** and turns that into the version when the
    file is seen changed: an agent's command or VS Code doesn't say what it replaces. It looks at
    launch, when a message goes to an agent, around each of its steps that may write
    (`typing_call`/`typing_answer`, before their check of "Agent animations"), and on the folder's own
    watch (0.3 s after the last write; a big file written to all the time rests 20 times as long as
    reading it took). The app's own saves say what they replaced (`past_saved`):
    a new way of writing a file calls that, or `past_sync` after.
  - **One version per stretch:** autosaves until 5 minutes without one, a save by hand or someone
    else's change, 30 minutes at most; another program's writes under a minute apart too, but an
    agent's steps always part them. The time shown is when those contents were written.
  - The agent's mark is only for tools that name their file and said it went well
    (`Write`/`Edit`, `export`); a shell command's isn't certain.
  - Limits: a file over 64 MB isn't kept; 32 MB packed per file, 128 MB in all (oldest first), and
    128 MB for the copies of now (biggest first). Deleted files' versions stay 30 days for a new file of
    that name. Empty contents are no version.
  - `versions.db` in the workspace, by folder and exact name: not in exports or handoffs, and another
    files folder has its own. Whatever fails is in the diagnostics log, never in a save's way.
  - Restore is a save: what was on disk and what wasn't saved become versions, and Undo works.
  - A rename outside Opentern isn't followed: the versions stay under the old name.
- **Pictures** go into `App::attachments_dir()` (setting `attachments_dir`,
  default `<scripts>/attachments`), read and scaled on the rayon pool, with
  their room kept from the file's header. They're found beside the note, in
  the files folder, or by name in the attachments folder. The explorer
  shows that folder last until it's dragged (kept as "name/" in
  `editor_order`). A picture opens as a tab (`Live::picture`) that is never
  saved: its text is empty. Dropped on an open note, it goes into the note.
  Export carries the whole folder (`docs/notes/transfer-security.md`).
- Rows arrange (`editor/arrange.rs`): a drop in a row's top or bottom part is
  before or after it (an accent line, as the watchlist's), a folder's middle is into it. Each
  folder's order is the workspace value `editor_order` (folder → names;
  names not in it follow, folders first); renames and moves update it
  (`order_follow`). Ctrl/Shift click picks rows (`Editor::picked`); a drag
  of a picked row lifts them all (`Lifted`), and Move to / Delete act on
  all. The Outline's open state is the value `editor_outline`.
- The explorer moves scripts and folders (`move_script`): drag onto a folder,
  onto a script (into its folder) or onto the Files row (the top), "Move to"
  in a row's menu, or cut and paste. A folder never goes into itself; open
  tabs and scripts on the chart follow (`follow_move`, `follow_script_move`).
- A row's menu Delete deletes at once; the Delete key asks twice in the
  status bar. A script on any chart of the layout asks instead, in a dialog
  over the editor only (`Editor::confirm_delete`, `delete_prompt`; issue
  #142): its Delete takes it off every chart first
  (`delete_script_everywhere`); Cancel, Esc or a click beside it keeps it.
- Python runs re-trigger on new data at most twice a second, immediately on new
  inputs. The worker polls the file's mtime every second (the `notify`
  crate is only used for the Python notice, `pywatch.rs`). A script that
  doesn't load is retried after 1 s, doubling to 30 s, its error said once.
- **A Python script can't hang** (issue #59): replies are read on a thread of
  their own, and a request still unanswered after `python::PATIENCE` (3 min, generous for old computers)
  kills the process with a plain error. That run (same inputs) or a stuck
  load isn't tried again until the file changes, or every tick would wait
  that long again. An edit or removing the script stops a run at once, and
  `_runner.py` reads stdin on a thread that `os._exit`s when the pipe
  closes, so the process ends with the app even mid-loop. Luau's `pcall`
  can't swallow the per-bar timeout: the interrupt fires again at the next
  check outside it (checked for #59).
- Verified: the SDK's RSI (pure Python) equals the Rust built-in RSI bar for bar on the
  demo chart (`drive::tests::python_script_…`).
- **Windows:** `python::interpreter` tries `python` before `python3` (python.org's
  installer registers only `python`; a `python3` is usually the Microsoft Store's
  stand-in in `WindowsApps`, which opens a console and waits, hanging the tests), and
  every Python process starts with `CREATE_NO_WINDOW` (`python::hidden`): the app has
  no console, so Windows would give each one a window. `OPENTERN_PYTHON` still wins.

## Calls in loops

A loop runs the same call site several times on one bar; Pine treats it like a
series, where only the bar's last value carries on. `G::loops` counts the loops
being run, and inside one every stateful native (all but `math.random`, whose
numbers must differ) goes through `natives::again`: its state is
`Ta::Again(bar, start, now)`, and each pass starts from `start`, the state the
bar began with. That covers fixed lengths, functions called in a loop and
`while` loops (tests `calls_in_a_loop_*`, `a_loop_keeps_the_last_pass_of_each_bar`).
Outside loops nothing is cloned.

Dynamic-length window replay (PR #47) also records the last source input once
per closed bar (`bar_no`), not once per call, and rebuilds on a same-bar repeat
(tests `window_replay_*`).

## Phase 6 (done): Pine v1
- Pine steps 1–2: v5/v6 syntax incl. `var`/`varip`, tuples, functions, `if`/`switch`
  values, `for`/`while`/`break`/`continue`, `a = 1, b = 2`, history `[n]` on anything;
  `indicator`/`strategy` declarations, every `input.*` (colour inputs got `InputKind::Color`
  and a picker in the Inputs tab), `plot`/`plotshape`/`plotchar`/`plotarrow`/`plotcandle`/
  `plotbar` (new `PlotStyle::Candle`/`OhlcBar`/`Hidden`), `hline`, `fill`, `bgcolor`,
  `barcolor`, `alertcondition`, `alert`, `log.*`; `ta.*` (all common ones), `math.*`,
  `str.*`, `color.*`, time functions, `timeframe.*`, `syminfo.*`, `barstate.*`.
- Execution model: every variable is a frame slot; slots read with `[n]` keep a ring that
  is pushed at the end of each bar in which the slot was set (so a function's locals only
  get history on bars it ran, as in Pine); each user-function call site and each `ta.*`
  call site has its own state; v6 `and`/`or` are lazy, v5 aren't; ternaries/`if` only run
  the chosen branch. State is `Clone`: the forming bar runs on a copy (rollback).
  `Instance::latest_state()` gives the forming-bar state (errors, later drawings).
- **Conformance: 63 TradingView built-ins written in Pine (`tests/corpus/`) match the
  Rust built-ins bar for bar** on 1h and 1D synthetic data with gaps, flat bars and zero
  volume (`tests/conformance.rs`). This found two built-in bugs, now fixed: raw `/` where
  Pine gives `na` (EOM on zero volume and others now use `ta::div`), and `±inf` reaching
  plots (now `na` in `Output::write`).
- App: `pine_host.rs` compiles on save, on outside edits (mtime checked once a second)
  and on a symbol change (`syminfo` is baked into the compile). A compile error keeps
  the last good version running and shows "Line N: …" in the legend; runtime errors
  too. `Chart::set_inputs` now keeps a script's factory (`Instance::with_inputs`).
- Not yet (later phases): `strategy.*` (7), arrays/maps/matrices/UDTs/methods/drawings/
  `request.security`/libraries/enums (10). Hline prices and plot offsets that depend on
  non-trivial expressions use the input defaults. Dynamic lengths rebuild `ta.*` state.
  `varip` survives ticks through `Study::carry` (plain values, not objects).

## Phase 9b (done, formula part): built-ins wave 2
- `series/src/builtins/wave2.rs`: 26 more TradingView built-ins (Chaikin Osc, Chande
  Kroll Stop, Chop Zone, Connors RSI, Klinger, MA Ribbon, Net Volume, Pivots HL, RCI,
  RCI Ribbon, RVGI, Relative Volatility Index, SMI Ergodic ×2, Standard Error (+ Bands),
  SMI, TWAP, Trend Strength Index, Volatility Stop, Williams Fractals, Woodies CCI, ADR,
  24-hour Volume, Moon Phases, Trading Sessions). 88 built-ins in all.
- 22 Pine twins added to the corpus: **85 corpus scripts match their Rust built-ins bar
  for bar** (incl. colour indices where colour carries meaning).
- Found and fixed: a plot coloured by a variable (`color = zoneColor`) didn't get the
  palette of that variable's colours (`Cx::palettes`).
- What's left of TradingView's list and why is at the end of `docs/indicators.md`.

### Pine plot output metadata

Pine plots keep the computed series in their existing output slots. A display mask
(`Display`) controls pane/autoscale, status line, Data Window and price scale
independently. Input-qualified plot settings are resolved when the study instance is
built (`PlotSpec::resolved`), and a source window applies `show_last` before the screen
offset. Shape and character triggers are derived from the series at draw time (a
non-zero value away from the price). Text and candle component colours carry their own
per-bar data. A forced overlay uses the main pane's scale while the study and its fills
keep their original pane.

- **The user's look** (`PlotLook`, `FillLook`): `visible`, `width` and `style` are
  `Option`s, `None` following the script and `Some` the user's choice, for built-ins
  and Pine alike. `StudyLook::version` 0 marks a look saved by 0.3.10 or earlier,
  where every value was stored; `fitted` keeps only those that differ from the
  declared ones. `editable=false` ignores the user's look.
- **`bgcolor`/`barcolor`** compile to plots of their own (`PlotStyle::Background`,
  `PlotStyle::BarColor`, `colors_only()`), one per call, so layers stack and each has
  its options. Value 1 where the colour isn't `na`. They are left out of autoscale,
  the status line, price labels, the Data Window, alerts, source links and the
  agent's values. `Output::bg`/`bar` remain for Python, Luau and JS.
- **Gradient fills** put their top and bottom values into two hidden plots
  (`display.none`) whose colours are the per-bar top and bottom colours;
  `FillSpec::gradient` points at them and the chart draws strips between.
- **Not done:** `indicator(scale=…)` (no left or no-scale mode yet).
- **Draw order** (issue #51, Dec 2026, from TradingView's "Visuals" page): a
  script's visuals on the price pane go behind the bars (`behind_chart`, true
  by default, built-ins included; the maintainer chose TradingView's default)
  unless it sets `behind_chart = false`. Within a study: fills, plots, then
  hlines, then its drawings; `explicit_plot_zorder = true` draws plots,
  fills and hlines in the order the script makes them (`compile::Layer`,
  recorded at each push; `PineStudy::draw_order`, read by `chart/ui.rs`).
- **`fill_orders_on_standard_ohlc`** (issue #51): on a Heikin Ashi chart the
  chart lends each study run the bars as they traded (`Instance::set_real`,
  `Ctx::real`; set, run, set None, so a tick never copies them), and the
  runtime hands those to the broker instead of the chart's.
- **JS and Luau** clear a linked `input.source` that has no value this bar,
  so `bar[name]` reads undefined / nil, not the last bar's number (#51).
- **Constant ternaries** still fold at compile time; `Cx::dropped_series` remembers
  that a series branch was dropped, so `offset = true ? 0 : bar_index` stays an error.


## Phase 10 (done): Pine v2
- Collections and types: `array.*`, `map.*`, `matrix.*`, `type` (UDTs, `copy()`),
  `method`, `for [i, x] in`, `enum` + `input.enum` (a member's value is its title, which
  is what `str.tostring` and the input dropdown show). Method calls bind named arguments
  at run time against whichever method the receiver picks (`order_args` in `run.rs`).
  Every call, compiled or picked at run time, binds through `args::bind`: too many
  arguments, an unknown name or a parameter given twice is an error, as on TradingView.
- Drawing objects: `label`/`line`/`box`/`table`/`linefill`/`polyline` with their
  setters/getters/`copy`/`delete`/`all`, `chart.point.*` and the point overloads of
  `*.new`; `max_labels_count` etc. drop the oldest. The point versions of
  `label.new`/`line.new`/`box.new` (`natives::point_names`) are picked when compiling
  if a point is named or the first argument's type is `chart.point`, and bound to their
  own parameters (laid out as `POINTS_LAID_OUT`). When the compiler can't tell (a point
  from a function), it passes the number of positional arguments after the mask, and
  `draw::with_points` moves only those past the coordinates once it meets a point. Types live in
  `opentern_series::drawings`; any `Study` can return them via `Study::drawings()` and
  `Instance::drawings` holds the forming bar's set. The chart paints them above the
  study's plots (`app/src/chart/scripted.rs`: bubbles and marker styles, extend, arrows,
  dashed/dotted, tables at pane corners with merges, curved/closed polylines).
  **Geometry is `f64` and clipped** (`chart/geom.rs`, issue #124): x comes from the
  fractional bar index, never via `f32` pixels (`time` to `time + 1` on a daily chart is
  1e-7 of a point apart, which `f32` rounds to nothing: the ray came out vertical).
  `extend.right` is a ray from point 1 through point 2 and `extend.left` from point 2
  back through point 1 (Pine's docs), not screen sides. Everything is cut to the pane
  before it's stroked (dashing a line that reaches 1e9 px off stalls the frame) and
  dashes keep their phase from point 1. Fills (closed polylines, linefills) go through
  `geom::fill`: nonzero winding, split where edges cross, so concave shapes and crossing
  lines fill right. `force_overlay` drawings (`overlay` on each type) go on the price
  chart and its scale (`scripted::Which`); `text_wrap` (default none), `text_formatting`
  bold, `textalign` per text line and label/cell tooltips are drawn. Labels and table
  cells never wrap.
- `request.security` on **this chart's symbol, same or higher timeframe**
  (`natives/security.rs`): HTF bars are built from chart bars; each finished HTF bar runs
  the expression once on the call site's frame (so `ta.*` and `x[1]` step per HTF bar);
  `lookahead_off` shows the last finished HTF value (the closing chart bar shows its own
  HTF bar), the forming bar repaints; `lookahead_on` = the HTF bar so far, which equals
  TradingView for the `expr[1]` idiom; `gaps_on` = na except where a value arrives.
  Variables used inside are recomputed on the HTF from their definition (`Cx::defs`,
  inlined). Other symbols and shorter intervals: Feeds, below.
- **Longer bars reach back before the chart** (issue #161, Dec 2026: 200 weeks on a 4h
  chart were `na`, as the weeks were made of the chart's bars only). Before its first bar
  a request takes the symbol's own longer bars from a feed (`security::seed`,
  `G::before`), then goes on with the chart's; the period the chart starts inside gets
  its open, high, low and volume from the feed too (`SecState::cut`). A script lists
  what it would start with in `PineStudy::older()` and runs without it until it's there.
  `indicator(timeframe = …)` does the same (`Higher`, `run.rs`), and so do the Strategy
  Lab (portfolio runs too), the debugger, alerts off the chart and the Screener.
  - **They're made like the chart's** (`Want`, `Cut`, `G::own_cut`): with ADJ on they're
    adjusted for the same dividends, with EXT on intraday ones have extended hours. Each
    kind has its own key in `Env::feeds` (`Want::key`), so charts with and without don't
    mix. An ADJ want for dividends the chart no longer has is skipped (`Chart::like`).
  - With EXT on, the chart's first day counts from 4:00 even when its first bar is later
    (`G::enter_day`), or its periods wouldn't line up with the feed's.
  - Not seeded, so they start with the chart as before: a request inside another, a chart
    that has the whole history, and a feed whose periods don't line up with ours.
- **On Renko, Kagi, Line Break and Point & figure a longer interval is the real candles**
  (Dec 2026, the maintainer's go), all of it from the feed, in requests and in
  `indicator(timeframe = …)` (`higher_fed`): a week made of bricks has neither the week's
  open nor its average. The script waits for them, and the candle under way is refreshed
  once a minute, not on every tick. The chart's own interval is still its bricks.
  - Each seeded bar has a loop budget of its own: 2,000 weeks aren't an endless loop.
- **Bar states inside a request are its own series'** (`run::Place`, `Phase`, Dec 2026):
  `barstate.islast`, `isconfirmed`, `isrealtime`, `last_bar_index` and
  `last_bar_time` used to be the chart's, so `if barstate.islast` in a weekly request
  was true on every week. A finished period runs as confirmed, also when the chart's bar is
  forming (TradingView says `isconfirmed` "doesn't work" there; ours does).
- **Heikin Ashi charts** (Dec 2026): a longer interval is Heikin Ashi bars of the real
  longer ones, not of the chart's Heikin Ashi bars (that averaged twice). The symbol by
  name, `ticker.standard` and `ticker.new` give the bars as they traded (`natives::STANDARD`,
  a mark in the symbol's string); on brick charts those come from the feed. Shorter
  intervals are the real bars.
  **A cut-off first period is left out** (Dec 2026, `G::starts_whole`): when the
  chart's first bar opens after the period's first session (a daily chart from the
  17th asking for "1M"), that period would hold only its last days, so it gives na
  and the next one is the first; `indicator(timeframe = …)` does the same
  (`higher_bar`). Unless the chart's history starts at the symbol's listing
  (`Ctx::whole_history`, the chart's `complete`; set through
  `Instance::set_whole_history` and `jobs::Work`), where the first period is
  rightly short. Alerts' runs and tests default to leaving it out.
- Libraries: the user's are passed in `Env::libraries` (`pine_host::libraries_in`):
  files at `libraries/<Author>/<Name>-<version>.pine` by their import path
  (`libs::versioned_path`; blank ones skipped), other `library("Name")` scripts by
  title. `import user/Name/1 as x` compiles their functions, methods, types and enums
  under `x.`; the env key hashes the libraries so importers recompile when one is saved.
  Library-level variables aren't imported; its functions may read its constants and
  any `var` never reassigned (TradingView allows that). **Lookup order** (`libs::resolve`): bundled
  exact, the user's exact version, the next bundled `TradingView/ta`, the user's nearest
  version of that author's library (next up, else newest below; a log note), a library
  titled with the name, the same name by another author (a note). A missing one's error
  names its file; `libs::missing_library` reads that error back, and the editor's
  Problems shows "Add this library" (`App::add_library`: an empty file there, opened,
  with a "Paste the code of … here." watermark). New scripts start empty; `Doc::kind`
  (from the New script menu) picks their watermark.
- **Bundled libraries** (`crates/pine/libs/<publisher>/<name>-<version>.pine`, listed
  in `src/libs.rs`; widened Dec 2026, issue #132): 15 official ones from TradingView and
  PineCoders with the older versions scripts still import, as published (MPL-2.0; the
  table is in `docs/indicators.md`), and jdehorty's KernelFunctions and MLExtensions
  (17 Dec 2026; Lorentzian Classification and the Nadaraya-Watson scripts use them). **Ship them unchanged**: no renaming, no "Opentern"
  editions, fixes go in the engine. To add one: the file, a `lib!` line, the table, its
  script in `crates/pine/tests/libraries/`, then `scripts/third-party-licenses.py`.
  - An import matching the whole path wins over the scripts folder. A `TradingView/ta`
    version we don't have runs on the next one up that we do, and the script's log says
    so; any other missing version is an error naming the ones included.
  - `import TradingView/ta/14 as ta` merges with the built-in `ta.*` (user functions
    shadow natives).
  - **Each library is its own world** (`compile.rs`, `Home`): its functions see its own
    constants, imports, types and version's rules, never the script's, and two
    libraries (or two versions of one) with the same names don't mix.
  - Not bundled: `PineCoders/LibraryStopwatch`, `TradingView/Request`,
    `TradingView/LibraryCOT` (data we don't have, and no `syminfo.cftc_code`), and other
    community ones.
  - **Tests** (`crates/pine/tests/libraries.rs`): every export of every version runs on
    ordinary and on odd data (gaps, no volume, few bars), results are checked against
    values worked out independently, `requestVolumeDelta` against sums of the same
    intrabars, the libraries are kept apart, and `VisibleChart` follows the view.
- **The visible range** (`chart.left_visible_bar_time`, `right_…`; `Ctx::visible`): a
  script that reads them (`reads_view`) reruns once the chart has stopped moving
  (`chart/jobs.rs`, `rerun_view_readers`).
- **The chart's type** (`chart.is_heikinashi`, `is_renko`, …; `About::kind`, set from
  `SeriesKind::for_scripts`) is lent to each run, so it needs no new compile. Strategy Lab
  and the debugger lend it too (`Chart::about`); the Screener and background alerts run on plain bars, so
  there it's standard. `chart.is_range` is always false (no range charts).
- **What old scripts get away with** (`tests::loose_syntax`): before v6 an argument given
  twice keeps the first (`args::Repeats`), a number as a strategy's direction (0 is
  short), `linktoseries`, `//@version = 4`, a comma ending a line. In any version:
  `for int i = …` and triple-quoted strings. Not supported: `request.seed`,
  `request.earnings`.
- **`request.footprint`** (Dec 2026, discussion #143; `natives/footprint.rs`): `na` until
  `Env::prints` has the bar. The study lists what it asked for and on which bars
  (`PineStudy::prints`); the app's `footprint.rs` fetches from the left of the screen on
  and reruns it (only steps it when just the forming bar changed). Reading one that's
  `na` stops the script with why: loading, the symbol, the interval, or this bar. The
  Screener, the Strategy Lab and background alerts don't fetch any, so it's `na` there.
- **A script that fails its first run isn't added** (`editor/broken.rs`): it opens in the
  Editor at the error. A saved layout's broken script keeps its row
  (`pine_host.rs` `placeholder`).
- **Checked against about 1,000 published scripts** (Dec 2026; they aren't ours to
  commit): 908 run where 865 did, and none that ran stopped. Most of the rest import
  community libraries.
- Built-ins that draw (`series/src/builtins/drawn.rs`): Zig Zag, Auto Fib Retracement,
  Pivot Points Standard (six types), Linear Regression Channel. 92 built-ins in all.
- **Daily bars for a Rust built-in** (Dec 2026, Pivot Points Standard): a study whose
  `Study::wants_daily` says how many days it needs before the chart gets the symbol's
  daily bars in `Ctx::daily`, on any interval. They come through the scripts' feeds
  (`feeds.rs` `lend_daily`), are refreshed with them, and are empty until they're in.
  `None` (tests, the watcher) means nobody lends any: the study falls back to the chart's bars.
- **What a built-in knows beyond its bars** (Dec 2026): `Ctx::about` has the price step and,
  while the market is closed, when the next session opens and its trading day. A study whose
  `Study::reads_next` is true is stepped again when that changes (`feeds.rs` `lend_next`).
- App: a Pine script that fails its very first compile gets a placeholder legend row
  showing the error (it used to be invisible); fixing the file swaps in the real study.
  Python that fails or waits for a yes as a layout opens gets one too. Until a saved script
  has its real study, `ScriptRun::restore` holds it as it was saved and `Chart::starting`
  mirrors that (`note_starting`), so `saved_studies` writes it back unchanged: before
  (Dec 2026) an autosave in between lost its inputs and look, or the script altogether.
  `OPENTERN_STILL=add:<id>` adds a built-in at launch (for screenshots).
- Found and fixed: `export type`/`export enum` didn't parse; named method arguments were
  treated as positional.

## Phase 13 (done): Luau, JavaScript, TypeScript
- `.luau`/`.lua`, `.js`, `.ts` in the scripts folder; the user API is in
  `docs/scripting.md`. One host (`opentern_script::host`) owns the meaning; a
  language only converts values and calls host functions by name, so all three
  agree bar for bar (tested: MACD in Luau = JS = TS; RSI = the Rust built-in).
- Execution model: top level once (declarations), then `on_bar(bar)` / `onBar(bar)`
  per bar; `ta.*` and `plot` keyed by call order (as Pine call sites); persistent
  values in a `state` table that the host snapshots after each closed bar (so the
  forming bar rolls back); plots found by a dry run on made-up bars at compile.
- Sandbox: Luau has no I/O by design; QuickJS gets no modules; both have a
  256 MB cap and a 1 s budget per bar (interrupt → plain error with the line).
  One VM per study (optimizer runs stay parallel); the forming bar's copy shares
  its study's VM and restores `state` by version number.
- App: `Lang::{Luau, Js, Ts}` go through the Pine host path (`pine_host.rs`
  `Compiled` enum, study ids `luau:`/`js:`/`ts:`), so recompile on save,
  errors in the legend, Strategy settings overrides, the Strategy Lab (incl.
  portfolio via `scripting::other_builder`), `alert()` alerts and the editor
  (templates, highlighting, New script menu) all work. No drawing objects or
  `request.security` in these languages yet.
- **Perf gotcha:** mlua with `send` locks on every API call, so per-field table
  sets are slow (~0.3 µs each). The bar goes in as 14 arguments to a Luau-side
  wrapper that fills one reused table and reports whether `state` is empty;
  `ta.*`/`plot` have typed fast paths (`HostState::ta_fast`, `plot_fast`).
  Measured on this throttled laptop: 100k bars with RSI + MACD + 2 plots ≈ 0.55 s
  Luau, 0.7 s JS (empty `on_bar` ≈ 2.5 µs/bar). `cargo test --release -p
  opentern-script --test timing -- --ignored --nocapture`.
- Licences: mlua/Luau, rquickjs/QuickJS (MIT), swc (Apache-2.0): fine for the
  MIT app; list them in `THIRD-PARTY-LICENSES.txt` at Phase 14.

## Whole-history runs off the UI thread (Nov 2026, after PR #12)
- `app/src/chart/jobs.rs`. `Chart::run_study(i, full)` is the one place a
  study runs from the first bar; for a script (`Instance::runs_elsewhere`:
  has a factory, not Python) with bars it starts a `Job` on a rayon pool of
  cores − 1 threads (max 8, 32 MB stacks for Pine's recursion) instead.
  Built-ins stay in place (milliseconds). Python is unchanged (its own process).
- The data is never held back: bars and ticks reach the chart at once; only
  the script's result comes later. Meanwhile the study isn't stepped (its
  output just grows with the bars) and its last result stays up.
  `Chart::poll_jobs` (every frame, after the hub batch) swaps the result in,
  steps it over the ticks since (only if the bars moved: `varip` counts runs),
  then reruns its readers. `jobs::fits` checks the run's bars are still the
  chart's (all but the last unchanged) or it reruns.
- A newer run for a study drops the older `Job` (dropping cancels it;
  `Instance::recompute_until` checks every 64 bars). A panic is caught on the
  pool: `Chart::crashed` → the script's error ("Opentern hit an internal
  error…"), the rest goes on. While a run is out, `after_pine_run` keeps the
  last error and logs.
- What's shown stays in line meanwhile (`Instance::realign`): older history
  in front shifts plots and bar-index drawings; other new bars (symbol,
  timeframe, chart type, ADJ) blank the script until it's back; strategies
  always start over (their trades count bars).
- Ticks: the hub loop uses `Chart::apply_deferred` and `settle`s each chart
  once per batch. Brick/line charts (Renko, Kagi, Line break, P&F) step on a
  tick when every closed bar is unchanged (`rebuild_with(true)`), instead of
  running everything again.
- The legend spins (11 px, after 150 ms) while a run is out.
- Tests: `chart::jobs::tests` (same results bit for bit as in place, ticks
  during a run, cancelling, panics, load more, bricks). `background` is off in
  tests unless `jobs::IN_TESTS` is set on the thread.
  `four_heavy_charts_frame_times` (ignored, release) measures the UI's longest
  frame; `timing_heavy_script` in Pine's conformance tests the script itself.

## Feeds: other symbols and timeframes in Pine (Oct 2026)
- `"@all:" + syminfo.tickerid` (ours, for the bundled scripts) reads the symbol's own
  higher interval from a feed all the way, instead of building it from the chart's bars. A look ahead or at the forming bar (`security.rs` `peek`) runs
  on a copy; `Heap::keep`/`put_back` put back the arrays, maps and objects it changed.
- The chart's volume profiles take their smaller bars through the same store, under
  keys of their own (`…|profile`; `App::lend_inner`, `Chart::inner`).
- `opentern_pine::Env::feeds` (`Feeds` = shared map `"SYMBOL|tf"` → bars). A
  `request.security` on another symbol, or below the chart's timeframe, or
  `security_lower_tf`, reads its feed; a missing feed gives `na` and is listed
  in `PineStudy::wanted()`. `app/src/feeds.rs` fetches wanted feeds
  (`Request::Fetch`, seq ≥ `1 << 42`; bars to cover the chart's span), stores
  them in `App::feeds` (one store for all charts), and refreshes feeds in use
  every minute. A response is merged into the store by bar time
  (`feeds::merge_feed`): a first load or a corrected history replays the
  scripts that read it, while a refresh only steps the forming bar
  (`Chart::update_studies`). Only the scripts that name the feed
  (`PineStudy::wanted()` plus the feeds a run actually read,
  `PineStudy::read_feeds()`; `App::feed_readers`) are redone, and the studies
  reading their plots after them, so switching a symbol on one chart leaves
  the other indicators alone. A failed refresh keeps the stored bars. Symbols resolve like formulas
  (`expr::resolve`). Inputs can pick symbol and timeframe.
- **Longer bars than the chart's come with 2,000 more** (`feeds::BEFORE`; others 300): a
  200-week average is whole from the chart's first bar on. One fetched before the
  chart's first bar is asked for again (`FeedReq::again`).
- **Who else fetches** (Dec 2026; each used to leave `na`): alerts off the chart have a
  store of their own (`Watcher::sync_series`, seq from `watcher::SEQ_BASE`), refreshed
  each minute; a Screener run asks once for what its Pine columns read and measures the
  symbols that waited again (`screener::Extra`). The Lab's portfolio runs still refuse a
  script that reads other symbols.
- A feed bar counts as finished when its period has ended by the chart bar's
  close; lookahead/gaps/forming-bar repaint follow the same rules as HTF bars.
- `run::period_end` + `calendar::last_close_in`: daily-and-longer periods of
  markets with set hours end at the last session close (fixes stocks' "D"
  finishing a bar late). Chart symbol's market comes from `Env` prefix + kind.

## Pine bug hunt (Nov 2026)
- `crates/pine/src/hunt.rs` holds a test per bug, the manual's reference formulas
  against the built-ins (v5 and v6), and runs `tests/scripts/` from history and
  live (`PINE_DIR` for another folder). Add a test there for every Pine bug.
- **`request.security` recomputes what its expression depends on**: `Cx::hoist`
  compiles the variables it uses into the request's own frame (`Sec::prelude`);
  functions that read globals, or request something made from their parameters,
  are compiled again per call (`Cx::instance`). When it depends on variables changed
  with `:=`/`var`, the top-level statements that build them run in the request first
  (`slice.rs`), and the ones below it after (`Body::Late`, compiled last). Requests
  draw, order and log nothing (`G::quiet`). Each symbol + timeframe of a call site is a context
  (`natives/security.rs`) that catches up on bars it wasn't called on.
- **Slicing a request**: a request made from a function that another function
  calls is sliced at the top-level statement that made the call
  (`Cx::at_flow`), not at the declaration (a declaration has no place in the
  flow), so its post block can't replay that statement and re-enter itself.
  Function parameters are locals and pure readers (`get`/`first`/`last`)
  aren't writes, but a field changed through one (`arr.get(0).n := …`, like
  `array.get(arr, 0).n := …`) still changes the array; a request still nesting deeper than `MAX_NEST` returns a
  plain error instead of overflowing the stack. Late requests set `at_flow`
  again for their own statement in `compile_late()`.
- **Times:** daily and longer bars are stamped 00:00 UTC of their local date, but
  scripts see the session's open and close (`G::open_time`, `G::close_time`);
  `PineStudy::drawings` maps `xloc.bar_time` back. Never use `bar.time` for dates.
- Windows with a series length replay their inputs (`ta::replay`); built-ins with
  a `length` are marked `.window()`.
- Not simulated: `request.*` other than `security` and `ticker.*` other than
  Heikin Ashi (plain errors). `calc_on_order_fills` is simulated
  (`docs/notes/strategies.md`).
- `survey` (ignored, `PINE_DIR`, `PINE_ON=us|nse`) runs a folder of other people's
  scripts: 1,231 of 1,302 from public GitHub repos ran or loaded (Nov 2026); the rest
  are mostly invalid, use Renko, or import libraries they don't come with.
- v4 and older scripts compile: bare names get their namespace (`renamed`).
- Checked against TradingView's manual (26 Nov 2026): v6's colours and white label
  text, session strings, loop rules, `str.format`/`str.tostring` defaults. The `#`
  patterns keep a leading 0, as labels on TradingView do; the manual doesn't say.
- The same hunt in the other languages (`crates/script/tests/hunt.rs`, and the tests
  in `python.rs`): `opentern_core::bartime` is shared by Pine, Luau/JS and Python
  (`scripting::script_bars`); `host.rs` windows keep their inputs for a changed length
  (`WINDOWS`). Python replies are strict JSON: `_num` turns nan and infinity into none.

## Indicators on indicators (Nov 2026)
A `Source` input (built-ins' "source", Pine's `input.source`) can name another
study's plot on the same chart: `study:<uid>:<plot>` (`opentern_series::study::link_key`,
`parse_link`). Built our own way after reviewing PR #7 (theirs only covered Pine):
- **Built-ins** need no changes: `Ctx::src` returns the linked value when the study's
  "source" input is linked (`Ctx::links`, set per run with `Instance::set_links`).
  Fixed fields (`Source::Hl2.of(bar)`) don't go through it.
- **Pine**: `run::Src::Link(input id)`; `E::InSrc`/`E::InSrcH` read `G::links` at the
  chart bar (`link_at`), history included. Inside `request.security` it's an error
  (other bars); a script on its own higher `timeframe` reads na. Pine input ids are the
  slugged title ("Src" → `src`).
- **Chart** (`chart/mod.rs`): `links_for` hands each study its plots just before it runs;
  `study_order` runs providers before readers (a loop is cut, never hangs);
  `refresh_readers` reruns readers, down the chain, when a provider's inputs change, a
  script recompiles or Python output arrives. `remove_study` puts readers back on their
  default; `lift_study` + `add_instance_as` move a script between panes keeping its id.
  `SavedStudy::uid` keeps ids across restarts (`from_state` starts fresh ids above saved
  ones; `add_*_as(…, want)` take them back), so restore order doesn't matter.
- **Dialog**: `dialogs::study::link_choices` offers other studies' plots to any study,
  never one that already reads this study (`Chart::readers_of`).
- **Luau/JS** (Nov 2026): `input.source` returns the input's text, so a linked one returns
  `study:<uid>:<plot>`; `ScriptStudy::linked` maps input ids to those names and each bar
  passes `c.link(id, 0)` as an extra `bar` field (`Vm::on_bar`'s `extra`). `bar[src]`
  works unchanged.
- **Python**: `Chart::linked_lines(uid)` goes with each run (`Runner::run`'s `extra`, JSON
  `bars.extra`, null for na); the SDK's `Bars.__getitem__` looks there first. A
  fingerprint of those lines (`scripting::fingerprint`) reruns the script when they
  change (the source's settings, its own new output). Legend and Object tree name them
  (`Chart::study_title`: "RSI 14 EMA: EMA"; "—" while the source is missing).
- Not linked: background alerts evaluated without a chart, indicator templates applied
  to another chart (their ids point nowhere: na until relinked).
- Tests (`chart::tests`): RSI of EMA vs a Wilder RSI written in the test, Pine `ta.sma`
  and `s[2]` on a built-in, a built-in SMA on a Pine plot, the signal-script case with
  live ticks, a chain after an input change, restart in reverse order, removal, loops.
- Built-ins must read their source through `Ctx::src`, never `Source::of(bar)`
  (Stoch RSI did, and ignored links). `chart::tests::every_builtin_with_a_source_reads_a_line_exactly`
  runs each built-in on a linked EMA against the same built-in on bars whose close is
  that EMA; KC, Median and Volatility Stop add an ATR of the real bars, so only their
  source-only lines are compared.

## Pine input settings
Pine's input metadata in `InputSpec::presentation` controls the Inputs tab, status line
and Data Window. The compiler resolves `active` from immutable constants and input
values, including immutable `var` input aliases. The form evaluates it against the
current draft. Inactive fields keep their values. Input titles inferred from a single
declaration leave the historical IDs intact for saved values and source links.
Ambiguous declarations retain the previous fallback label.

An explicitly added Pine script that asks for confirmation pauses between compilation
and chart attachment. The dialog shows the inputs marked `confirm = true` and owns the
draft until OK. Restores and recompiles use their existing values. A single confirmed
symbol still opens the symbol picker directly. The same search is available within
both input dialogs, and Escape from search returns to the form. Correlation Coefficient
uses this path.

Pine timeframe, session, multiline text, time and price each have Settings controls.
Timestamps entered in Settings are saved as milliseconds. Exact defaults keep
their exchange-local text and older saved timestamp text is still accepted.

When a Pine study is selected, interactive time and price inputs show chart
markers on the study's pane (the price pane for an overlay). A time and a
price with the same group and inline key form a point if each is unique in
that row. The markers use the study's inputs and don't affect scaling. Drag
updates the inputs live, with the drawing magnet available for prices.
When adding a script, place confirmed coordinates on the main chart before
the confirmation dialog. Reset points places all coordinates in declaration
order and applies them together at the end. Esc discards a reset, and closing
its prompt suspends it until Reset points is picked again.

## Find, Replace and Go to line (Dec 2026, issue #134)
`editor/find.rs`. **Every open file has its own** (`Doc::find`, the maintainer, 31 Dec 2026:
one for all of them opened everywhere at once): the bar, what's typed, the options,
the matches and the selection. It goes with the tab; a file put aside with its workspace
keeps it (`Find::in_use` keeps such a file from being read again), and nothing is saved.
Reach it with `Editor::find`, always the file in front's. What's about the frame (whose bar
is up, the field to focus, a table's row) is `Editor::find_shown`; `find_in_front` starts
that afresh when another file comes to the front and snaps the slide, so only opening and
closing move. The fields' ids carry the Find's own number (`Of`): egui keeps the keyboard
and a field's undo by id. Where the cursor is (`Doc::caret`) is the file's too.
A link followed from a note opens its file after the bar is drawn, never before.

The match Find is on is the code's selection. egui drops a
field's selection when it loses the keyboard, so `Find::selected` keeps it until
the code has it again. Keys go through `find_keys` before the code sees them:
egui's text field has its own Ctrl+H (backspace), Ctrl+K and Ctrl+U (delete to the
line's end or start). **Ctrl+K is a chord prefix**, as in VS Code and Pine Editor
(issue #134, the maintainer, 18 Dec 2026; a one-key toggle in 0.3.27 fought
people's muscle memory): `chord_keys` runs before `find_keys`, and the next key
finishes it from `CHORDS` (Ctrl+C comments, Ctrl+U uncomments; new editor tools
go there). Ctrl+C reaches the editor as `Event::Copy`, not a key, so the chord
takes that event and nothing is copied. A chord lasts `CHORD_WAIT` (5 s) and
ends on any click, focus change or other file, so a stray Ctrl+K can't take a
later copy; Esc ends it and keeps the focus (egui drops it on Esc otherwise).
Another Ctrl key isn't a chord (it says so); a plain key types. Ctrl+/ stays the
toggle, and Ctrl+U alone does nothing. The bar is made as Bar Replay's
controls are: one surface (no boxed fields inside it), up over the
breadcrumbs' empty end so a single row only covers the first line's end. On macOS Replace is
Cmd+Option+F (Cmd+H hides the window), Go to line Ctrl+G, and Cmd+G the next match.
The `regex` crate can't hang on a bad pattern and has no lookarounds; `expand`
reads replacements as VS Code does (`$1a` is group 1 and an "a"). Replacing is
an undo step of its own. The keys are in Settings → Keyboard
shortcuts, under Editor, and can be changed there (`keys::Ed`). Go to line stays open after Enter, only Esc or ×
closes it. Match case, Whole word and Regular expression are named in a menu: as
`Aa`, `ab` and `.*` buttons nobody could tell what they were.

## Editor completions and the Pine debugger (Dec 2026)
- **Completions** (`complete.rs`): a word of two letters (or a namespace and
  its dot; Ctrl+Space for one) opens a list under it: the file's own names
  first, then the language's. Pine's are `opentern_pine::completions()`
  (every native with its parameters, the bar's values, variables, common
  constants; `completions_are_real` compiles each value). Luau, JS and TS
  share the documented API (`in_process_api`); Python gets keywords. Quiet in
  comments and strings. ↑ ↓, Enter or Tab, Esc (handled before the focus
  check: egui drops focus on Esc before widgets run). Focus is read from
  egui's memory: a `Response`'s `has_focus` is also false while the OS
  window isn't focused.
- **Debugger** (`debugger.rs`): the bug button runs the open script (as
  typed) over the chart's bars on its own thread, as the chart does
  (`Instance::recompute_watched`; on a growing slice, as it was before Dec 2026,
  every bar was the last and live), and reads `PineStudy::values()` after each
  bar (the newest 20,000 kept). It gets the feeds its requests ask for and runs
  again once they're in, staying on the bar shown (`debug_feeds`, `Debugger::keep`). `Program::vars` comes from the compiler's `root_slots`
  (top-level variables; not those inside `if`/`for` or functions). The Debug
  tab steps the bar or follows the chart's crosshair; the bar shown is
  marked through `ChartUi::sync_cross` (cleared once the tab is off screen).
  A run is stale when the chart's symbol, interval or first bar changed.

## `--check-pine` (Dec 2026, issue #184)
`app/src/check.rs`: `opentern --check-pine <file> [--bars <csv>]`, for other editors, agents
and CI. `main` calls it before anything else, so no workspace, lock, keychain, network
or window is touched (it only reads the files named, and `libraries_in` beside the script once an
import isn't one of ours). The user's side is in `docs/scripting.md`. Its text is English, like `--help`.
- **Errors have columns** (`Error::col`, 1-based characters, 0 = only the line is known).
  The lexer keeps each token's place (`lexer::Line::at`), names and calls carry theirs through
  the tree (`ast::Name`, equal by text alone) and the compiler's `Cx::spot` is the innermost
  one being compiled. `Error::place(src)` falls back to where the line's text starts:
  an error while running has its statement's place, no finer. The line is the token's own, so a
  wrapped statement's error isn't on its first line any more, in the Editor too.
- An error while running keeps its line inside the script's function; in a library's function
  it's the call's line, with the library's in the message (`compile::in_library`).
- The made-up candles are `demo::history_to` a fixed date: BTCUSDT, 1h, 5,000. All candles are
  closed, so code that runs only on a live bar isn't reached, and a strategy has no `span`
  (it trades on every candle).
- A CSV has no symbol: UTC, `DEMO:DEMO`, crypto's rules, `mintick` from the prices'
  decimals. Daily and longer times are cut to their trading day, as the app stamps them.
- **Windows:** a release build is a GUI program, so an interactive prompt doesn't wait for it
  (`attach_console` only gives it the console to print to). A pipe, a redirect or a batch file should
  wait and give the exit code. Not tried on Windows yet.

## When a script's bars open and close (Dec 2026, issue #171)
`time`, `time_close`, `request.security`'s "is that period over" and `session.islastbar` ask
`bartime::bar_opens` / `bar_closes` (`docs/notes/data.md`), with `About::extended` for charts with
EXT. Forex's and futures' days are 17:00/18:00 to 17:00 New York (were local midnight to midnight),
so a day from an hourly chart is finished with its last bar. The market comes from the whole
ticker (`bartime::market_of`): the prefix alone missed `TVC:` indices, IBKR's foreign listings and
the futures' own hours. Several-day bars count weekdays (`weekdays_of`), as the chart's do.
Every script (indicators too, not only strategies) is told whether the newest bar can still
change (`Chart::last_forming`, `strategy::last_bar_forming`): `barstate.isconfirmed` and
`ishistory` are true on a closed market's last bar, and `Chart::settle` steps waiting scripts once
the clock passes the bar's end. A bar revised later (a closing auction) just runs again.
So on a closed market the last bar reads a longer interval's last *finished* bar
(`request.security` without lookahead), as every finished bar does and as TradingView's history does;
it showed the week so far until the next bar came.
A new session (`session.isfirstbar`, session VWAP, `time_tradingday`, the `new_session`
of built-ins) starts with the trading day too (`bartime::trading_day`): futures and pairs at
17:00/18:00 New York, not at midnight.
