# Notes: charts, drawings, layouts and UI

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## Canvas margins (Dec 2026)

Chart settings' Canvas tab saves three margins in `ChartStyle`. Autoscale
uses the top and bottom percentages of pane height (10 and 8 by default),
widened on one side only as far as a script label there would be cut off
(`scripted::label_reach`, solved per edge in `ui::auto_range`, at most
10% of the pane per edge, the maintainer's call; issue #91:
reserving a label's height at both edges squashed small panes). Script
drawings reach a scale through `ui::fit_drawings`; a pane indicator moved
onto the price chart fits them into its own scale, not the candles'. The right margin counts empty bar slots
after the latest bar (10 by default). Its editor allows up to the number
that fits at the current zoom while leaving room for two bars. Layouts and
chart templates carry the settings (PR #65).

**Empty future (Dec 2026):** the view scrolls to `Chart::max_right`: about
`FUTURE_DAYS` (730) of empty bar slots past the newest bar, or almost a
screen if that's more. `Chart::slot_time` gives a slot's time there (by the
interval; months by the calendar), for the time axis (`scale::time_ticks_by`)
and the crosshair; drawings place points there by the interval too
(`drawing_ui::geo`). With no candle on screen (`first >= n`) autoscale keeps
each pane's last range with candles (`ChartUi::held_ranges`, per symbol and
interval) instead of fitting nothing.

## macOS workspace titlebar (PR #49, Dec 2026)

The main window has a full-size content view and a transparent titlebar with
no title, so the workspace row sits in it beside the window buttons (room for
them: `workspaces::traffic_lights_room`, 80 of the system's points while
windowed whatever egui's zoom, none in fullscreen). Chart windows keep normal
decorations.
AppKit moves the window on any press in the titlebar, even over our widgets,
and decides before egui sees it. So `App::titlebar_drag` says whether a press
there may move the window: yes, except over a pill, the rename field, "+", the
buttons at the right, or a menu or dialog over the row. It's decided before a
press and kept until release (a pill dragged across a gap still reorders), on
every platform (`titlebar_moves_the_window_only_off_the_pills`), and handed to
`NSWindow.isMovable` on macOS only when it changes (`main::set_window_movable`,
objc2). The default is movable, so onboarding (no workspace row) and a row full
of pills can still be dragged by the margins.

## Our own title bar on Windows and Linux (issue #63, Dec 2026)

The maintainer picked mockup "B" (rounded buttons like the toolbar's): the main
window has no decorations (`main.rs`), and the workspace row is the title bar
(`titlebar.rs`). At its far right: minimize, maximize (restore
while maximized; a tiled Hyprland window counts as maximized) and close, each over the top bar's full screen, snapshot and Settings
(`w::bar_icon_toggle`, the size of `w::bar_square`: 30 wide, 2 apart; both bars keep 8 points at the right, so
Settings also sits over the right rail; the maintainer asked for the columns).
Their glyphs are drawn, not Phosphor's (`titlebar::close_glyph` etc.): round
line ends and corners, as the maintainer asked ("softer edges"; the font's
×, – and boxes ended square at that size);
none in fullscreen. The row's empty part moves the window
(`ViewportCommand::StartDrag`) and a double-click maximizes; this reads the
pointer, not a widget (the pills' scroll area takes drags), gated by the same
`App::titlebar_drag` as macOS. The window's edges (5 points) resize it
(`BeginResize`), except maximized or fullscreen. **Settings → General → Window
→ "Use the system's title bar"** switches back at once (`Decorations`); it's per
computer (a flag file in `opentern_core::config_dir()`, like the Python notice),
not the workspace, so Export and import doesn't carry a tiling desktop's choice
to a Windows laptop. Off in tests (`App::own_titlebar`;
`our_title_bar_moves_maximizes_and_closes_the_window`). Window texts use
`trc("window", ..)`: "Maximize" was the Strategy Lab's ("maximize a target").
Not checked on Windows yet (resize from the edges, Snap, the shadow).

## Phase 4 (done): drawings, layouts, watchlists
- 27 tools in TradingView's groups (lines, Fib/Gann, patterns, forecasting/measure,
  shapes, text, icons) with flyouts that remember the last tool; anchored by time and
  price (`draw::TimeMap` interpolates between bars and extrapolates past the ends).
  Magnet, lock/hide all, remove menu, Eraser, Zoom (drag a range).
- Select, move (body or handles), Delete, Esc, undo/redo (Ctrl+Z/Y, top bar buttons),
  right-click while placing (`DrawUi::right_click_cancels`: at the press, tool back to the
  cursor, and the whole click is spent, `DrawUi::spent`, so no menu opens on the release),
  floating toolbar (colours, width, style, text, extend, labels, lock, "use this style
  for new drawings" → templates kind `drawing`, name = `Tool::key()`).
- **What Ctrl+Z covers** (issue #166): one history per chart (`chart::Step`) of drawings,
  price alerts moved on the chart, and symbols the user changed (`Step::Symbol`, a
  `Crossing`: the symbol left and the drawing steps made on it, which wait while the chart
  is elsewhere). Only `multi::open_symbol_by_hand` / `change_symbol_by_hand` record one: the
  agent, layouts, workspaces and turning sync on don't. Charts moved by one change share its
  `change` number and go back together (`cross_symbols`); one that has moved on since stays.
  The watchlist's own undo has Ctrl+Z only while its change is newer than the last symbol
  change (`undo_waits`). Text fields keep their own.
- **Fib levels** (retracement and extension) are `DrawStyle::levels` (value, colour, on);
  empty means `FibLevel::standard(tool)`, so older drawings and the standard set store
  nothing. Edited in the bar's Levels panel (`drawbar.rs`, an `Area` under the bar, not a
  popup: egui keeps one popup open and each level's colour picker is one).
- **Newer tools (Dec 2026)**, picked as the ones a trader uses for quick analysis:
  Regression trend, Flat top/bottom (Lines), Fib time zone (Fib), ABCD, Head and
  shoulders, Elliott impulse (Patterns), Highlighter (Shapes; a brush, `Tool::is_brush`),
  Callout and Price label (Text; `Tool::is_text`: size and weight, no line). They have
  no default key (`Tool::shortcut` is "": the Alt Shift letters ran out); keys can be
  set in Settings. Skipped on purpose: Gann, Fib fans/arcs/spirals/circles, cycles,
  the named harmonics (Cypher, three drives), Elliott combos (W-X-Y), ghost feed, sector,
  image/post/idea. TradingView's Info line is the **Stats** switch on trend lines, rays,
  extended lines and arrows (`DrawStyle::stats`: change, %, bars, time, angle).
  - Elliott correction and triangle (Dec 2026; the correction from PR #34): the impulse's
    drawing with four or six points, the start without a label, then A-B-C or A-B-C-D-E.
    Upper case, as the impulse's 1-5 are the same (Minor) degree; there's no degree setting.
  - XABCD (Dec 2026): five points, the XAB and BCD triangles filled, dashed lines with
    AB/XA (on X–B), BC/AB (A–C), CD/BC (B–D) and AD/XA (X–D); no named-pattern guess.
  - Regression trend: least squares of the closes between its points' bars
    (`regression`; prices ignored, handles sit on the middle line), outer lines at
    `DrawStyle::deviation` (none = 2) standard deviations, Pearson's R as a label.
  - Head and shoulders: 7 points; neckline through points 2 and 4 (in bar index), target
    = neckline at the last point minus the head's height over it (`neckline`).
  - ABCD: the BC/AB and CD/BC ratios on the dashed A–C and B–D lines, and where AB = CD
    (price C + B − A at C's bar + B − A bars).
  - Fib time zone: lines at `idx(A) + level × (idx(B) − idx(A))` bars; levels in
    `DrawStyle::levels` (`TIME_ZONES`, 0 1 2 3 5 8 … 89), whole numbers in the panel.
- **Pitchfork styles and levels** (replaces PR #19's 3-or-5 switch): `DrawStyle::fork`
  (`Fork::Original | Schiff | ModifiedSchiff`, TradingView's names; the median starts at
  A, at A's time halfway to B's price, or halfway to B in both; the tines always run
  through B and C parallel to it). Levels are fractions of the median-to-tine distance on
  both sides (`PITCHFORK_LEVELS`, 0.25 … 2, TradingView's look from the maintainer's
  screenshot: 0.5 green and 1 blue on, bands shaded, median and handle red), edited in
  the Levels panel with a Background switch (`DrawStyle::background`: bands shaded in each
  outer level's colour). New pitchforks get them from `DrawStyle::for_tool`; a pitchfork's
  levels are always stored (`DrawStyle::keeps_levels`), because none means one drawn
  before levels, which keeps its old look (the tines only, in its colour). A time zone's
  standard levels take the drawing's colour (`DrawStyle::standard_levels`)
  until they're edited. Inside pitchfork isn't offered (unsure of TradingView's
  geometry for it).
- `OPENTERN_STILL=drawings:<lines|fork|patterns|notes>[:select]` places the newer tools
  on the chart's swings for screenshots (`App::still_new_drawings`).
- **The chart's right-click menu** (`App::chart_menu`, `Action::ChartMenu { pos, price }`
  from `chart/ui.rs`; the price only on the main pane): a small card in the dialogs'
  look (`border_stroke`, `sheen`). Reset view, Copy price, Add alert at price
  (`open_alert_at`), Remove drawings (`push_undo` first), Remove indicators (no
  undo: the first click arms it, a red "Remove N indicators"), Chart settings. It
  replaced right-click → Chart settings; the chart takes no input while it's open.
- **Position size** (`DrawStyle::sizing: Option<Sizing>`; none = `Sizing::default()`,
  10,000 account, 1% risk, any lot): `Sizing::qty` = risk ÷ |entry − stop|, rounded
  down to the lot. Shown (only while selected, hovered or being placed: `paint`'s `sel`; always with `DrawStyle::stats`, the panel's "Always show stats", off by default as on TradingView) under the risk/reward ratio (left of the position when it
  would run under the scale). The bar's calculator opens `drawbar::position_panel`
  in the Fib Levels panel's place (`fib-levels-open`): entry, take profit and stop
  loss typed in (`pts[0..3].p`, ↑/↓ step a tick), then the sizing. A position
  just placed doesn't open it (the maintainer, Nov 2026: it covered the
  drawing); the calculator is one click.
- **Typed coordinates** (issue #25, Dec 2026): a horizontal line's or ray's price
  is a number field right in its bar (`drawbar::price_field`; ↑/↓ a tick; negative
  allowed for spreads). Every other tool with `Tool::coords` (per point `Coord::Both`,
  `Price` or `Time`; none for brushes, paths and positions) gets the crosshair
  button, which opens `drawbar::coords_panel` in the same place as the Levels and
  Text panels (`drawing-coords-open`; one of them at a time): price, then date
  (typed or from `widgets::date_picker`) and time via `dialogs::time_input`, in the
  chart's time zone. A typed time moves to the open of the bar it falls in
  (`draw::bar_open`; past either end, whole intervals). Greyed out while locked.
- **Rectangle handles:** 8 (`handle_points`: the two drawn corners first, the other
  two, then the sides' middles top/right/bottom/left); `drag` moves a time and a
  price for a corner, one of them for a side.
- **Settings → Drawings** (`settings.rs` `drawings_page`): after drawing, keep the
  tool or back to the cursor (`App::back_to_cursor`, store key `after_drawing`,
  applied where `DrawUi::finished` is read in `shell.rs`; Brush keeps its tool), and
  each tool's default look: the same `draw_styles` the drawing bar's star saves
  (`save_drawing_default`, `reset_drawing_default`). A look changed in the drawing's bar
  becomes its tool's default by itself (`remember_drawing_style`, issue #167; saved half a
  second after the last change): the look only, and not a text's turn or what's set on
  several drawings at once. Rows lay their controls from the
  right using last frame's width (`drawing-default-w`), as the bars do.
- **Text tool** (Nov 2026, from PR #11's ideas): `DrawStyle::font` is its size,
  `bold`, `angle` (degrees on screen). `TextBox` in `draw.rs` is the box (anchor =
  bottom-left, turned about it); handles: anchor (moves), the baseline's right end
  (`drag_text` 1: size from how far along the baseline), the knob `TURN_GAP` above
  (2: turns, snapping to 0/45/90… and `line_angles`, the trend lines' slopes, within
  3°). Text sizes for hit-tests come from `TEXT_SIZES` (a thread-local of the last
  layouts; a guess before the first paint). Every tool's handles are
  `draw::paint_handle`: a white dot in a ring of the drawing's colour (dark grey for
  very light colours), a soft shadow, bigger with a halo under the pointer; the
  text's knob is a filled disc with `ARROW_CLOCKWISE`.
- **Several lines and wrapping** (Dec 2026, issue #160): any drawing's text may hold
  `\n`; `layout_text` lays it out for all of them. `DrawStyle::wrap` (Text and Callout
  only) is the width in font sizes, so resizing the text keeps its line breaks; old
  drawings have none. The bar at the side (`TextBox::handles()[3]`, a Callout's third
  handle; `is_wrap_handle`) sets it, a Callout's about its middle. A Callout's whole bubble
  is its second point (`draw::is_bubble`), so dragging it leaves the anchor; the anchor's
  handle moves the anchor, the tail both. A text just placed takes the keyboard
  (`DrawUi::write`). `drawbar::text_box`
  is the field: Shift+Enter a new line, Enter done, it scrolls past `TEXT_BOX_MOST`.
  Its id comes from the drawing's (issue #183): one egui counts changes when something
  is put around the field or before it, and the keyboard and cursor go with the old id.
  The chart and symbol are in it too (each counts its drawings from 1), and undo starts
  afresh each time the field takes the keyboard.
  Stills: `text:wrap`, `text:wrap:text`.
- **A scale set by hand outlives an interval change** (issue #158): `reset_series` marks
  it `PaneScale::kept`, and the first frame with bars settles it (`settle`): the price
  chart keeps its range, or moves it to the prices when none are inside; an indicator's
  pane is fitted once when its values are of another size (volume).
- **Auto off stays off** (the maintainer, issue #170): another symbol, Log or % fits the
  scale once (`PaneScale::fit`, `Chart::fit_once`; it waits for the bars) and leaves auto as
  it was. Date ranges and Reset view still turn auto on. Each indicator pane has its own
  auto and log (`Pane::log`), in its price scale's right-click menu (still:
  `scale-menu:pane`). A log scale that reaches zero or below is symmetrical about zero
  (`paint::Curve::Signed`).
- **Text on lines and boxes** (`Tool::carries_text`): `DrawStyle::text_at`
  (`TextAt { along: Start|Middle|End, side: Above|On|Below }`; none = `TextAt::usual`,
  so old drawings keep their place). `carried_text` places it along the anchors' segment
  (vertical lines bottom-up; horizontal lines stop short of their price label), turned
  to the line; On gets a backing. Rectangles: Above/On(inside)/Below × left/middle/right.
  Edited in the bar's Text panel (an `Area`, like Levels). Clicking the text hits the
  drawing (`on_carried_text`). Its colour is `DrawStyle::text_color` (none follows the
  line's; changing only the outline's opacity pins it, `Drawing::set_color`); `italic` is egui's slanted rendering (`TextFormat::italics`), no italic font.
- **Themes come in pairs** (the maintainer, Nov 2026: "no dull themes"): `THEMES` is
  dark, light, dark, light…; `Theme::pair` names the other, and the top bar's moon/sun
  switches to it. Tern Dark/Tern Light, Midnight/Daylight, Tokyo Night/Tokyo Day,
  Mocha/Latte, Graphite/Snow, Ember/Paper. Settings → General shows them two or four to
  a row so pairs sit together. Removed themes map to the nearest in `Theme::by_name`
  (Nord, Gruvbox, Kanagawa, Everforest, Flexoki, Rosé Pine Dawn, Lupine).
- **Chart colours per theme** (`ChartStyle::follow_theme`, called as each chart is
  drawn in `chart_area_in`): the bars' and the canvas's colours (`ThemeColors`) belong
  to `colors_theme`; on a theme change they're kept in `by_theme` under the old name and
  the new theme's come back, or its own look (`ThemeColors::of`: bars in `pos`/`neg`, the
  canvas following it). A chart's `style_given` follows too, so it stays "not its own".
  Volume's bars take the chart's up/down body colours at 50% (`StudyLook::follow_bars`)
  until the Style tab gives them others (`bar_colors` is what they were last set to).
- **The app's look and a workspace's** (the maintainer, 13 Dec 2026). Settings → Chart
  (`ChartSettings::app_wide`) edits the app's chart look, not the active chart's: saved
  under `new_chart_look` (with EXT under `new_chart_ext`; `app::app_chart_look`), and
  every new layout, and a first launch, starts with it (a new workspace on a saved
  layout has that layout's look, since 26 Dec 2026). Its "Apply to all charts"
  (`chart_settings_all`) also puts it on every chart in every workspace
  (`App::style_everywhere`, at each change). The chart's right-click Settings dialog
  changes the shown workspace only: this chart, or with "Apply to all charts in current
  workspace" (`chart_settings_workspace`, on until turned off) every chart in its grid
  and windows (`App::style_in_workspace`, on Ok). The dialog's Apply defaults goes back
  to the app's look; the page's to the built-in defaults. Chart templates have no star
  any more (a template starred before stands in as the app's look until the page is
  changed); Template's caret points up because its menu opens upwards.
- **Width and line style** (`drawbar::width_and_line`, also in Settings → Drawings):
  two buttons that draw their value (a line and "2px"; a solid, dashed or dotted
  line) and cycle on click, backwards on right-click. No dropdowns (the maintainer,
  Nov 2026).
- **What's under the pointer** (`draw::under`, issue #180) is one rule for hover and its
  cursor, clicks, Ctrl+click, drags, Shift+drag and the eraser, so what lights up is what's
  taken. `draw::hit` says how finely (`Grip`): a selected drawing's handles (not a locked
  one's) come first of all, then anything thin (other handles, lines, edges, levels, text
  and its bubble), then a highlighter's stroke away from its middle, then the inside of a
  shape. Between two alike the front one wins, so a small box behind a big one is taken by
  its edge. A line beats the inside of a box even while the box is selected, and a locked
  drawing is picked as any other (a drag from it pans). A new filled tool returns
  `Grip::Inside` for its inside and `Grip::Line` for its outline (`shape` in `hit`), and
  gets its points in `pick_tests.rs`' sweep. An alert's line comes before the drawings,
  but not before a selected one's handles (`on_own_handle`). `DrawUi::hovered` is cleared
  every frame before `handle`: nothing stays lit under an alert's line, a bar or the legend.
- **Copy, cut, paste, duplicate** (issue #182; `chart/clip.rs` places, `drawmenu.rs` does).
  `App::clip` holds copies of the drawings and where each point was on screen; one for the
  whole app, so it reaches any symbol, workspace, desk or window, until the app closes.
  Pastes go in front, selected, one undo, with new ids (past any an alert on this symbol
  still follows) and groups of their own; one drawing out of a group comes alone.
  - *Same symbol:* the same dates and prices. If the same drawing is there, all move 16 px
    down and right (up or left at an edge, left for a tool that needs bars) until none lies
    on another.
  - *Another symbol:* the same dates and prices if any of them that has a price would be at
    least half in view and big enough to see (`in_view`), else the middle of the bars in
    view (`centre`). The shape is kept in pixels, prices counted toward the higher ones, so
    log, percent and inverted scales and other intervals need nothing special; it shrinks to
    80% of the pane, grows to 40 px, and points on bars of their own keep bars of their own.
    A position keeps its risk/reward ratio, on ticks. VWAP, volume profiles and regressions
    end at the newest bar at the latest.
  - *Visibility:* one that wouldn't show on this interval gets it added (`Visibility::add`:
    its unit's range reaches just that far). If the same drawing is at that very place but
    off on this interval, the copy shows on this interval only, so the two never overlap. A
    hidden one is pasted shown, and "Hide all drawings" goes off.
  - *Keys:* the names (or texts) go on the system clipboard, and Ctrl+V pastes only when
    the same text comes back: anything copied since wins. It's compared, never parsed. With
    no text there egui sends nothing but the V's release (`PasteKeys`), which pastes too; a
    held V pastes once. Not while a text field, a list that pastes, the Editor or the
    agent's chat has the keys, nor with label text marked.
- **A drawing's menu** (`App::drawing_menu`; `Action::DrawingMenu` from the chart,
  `Act::Menu` from the Object tree): a right-click takes what a click would (`right_clicked`,
  the same `under`) and keeps a selection it's part of. Inside a shape (`Grip::Inside`) its
  last row, Chart menu, opens the chart's own at the same place and price. A locked drawing
  can be cut and deleted, as with the Delete key.
- **Several selected** (`DrawUi::also` besides `selected`; `select`, `all_selected`,
  `is_selected`): Ctrl/Cmd+click toggles, Ctrl+drag from an empty spot draws a box
  (`boxing`) that adds what it touches. Dragging a selected body moves all
  (`group_drag`); `App::delete_selected_drawing` removes all with one undo. The bar
  becomes `several_bar` (count, one colour, lock, delete).
- **Drawing templates** (the bar's Template menu): named `DrawingTemplate`s (the `DrawStyle`,
  flattened, plus the drawing's `text` only when "Keep text" is ticked in Save template, off by
  default and offered only when the drawing has text; one without text leaves the drawing's own) per tool in
  `templates`, kind `drawing:<Tool::key()>` (`TemplateKind::Drawing`), apart from the
  starred style (kind `drawing`). Reset to default sets `DrawStyle::for_tool` and drops
  the starred style; named ones stay. Export and import carry them with no extra code.
- **The "+" by the price scale** (`plus_rect` in `chart/ui.rs`): at the pointer's height,
  inside the main pane against the scale; it takes the press like the paper tags (no
  drawing, no pan) and is hidden while a drawing tool is picked, a drawing is being
  placed or dragged, or replay is choosing. Click → `Action::PriceMenu` →
  `App::price_menu` (an `Area`, like the compare menu): "Add alert on X at P"
  (`open_alert_at`; Alt+A still starts from the last price) or "Draw horizontal line
  at P" (`add_horizontal_line`, the starred style, selected). P is rounded to the tick.
- Drawings are saved **per symbol** (table `drawings`), not per layout.
- Named layouts (top bar menu: save, rename, copy, new, open, delete; autosaved;
  `layout_id` in settings). Several watchlists (create/rename/delete/switch, add via
  search, remove, move to top, sort by column).
- Shortcuts: Alt+T/H/V/F (trend, horizontal, vertical, Fib), Delete, Esc, Ctrl+Z/Y.

## Phase 11 (done): power features
- Wheel on a price scale zooms its range around the midpoint (hit-tested by
  the scale's area, so it works over an alert's price tag too). Wheel on the
  time scale zooms horizontally around the right edge. Dragging the time
  scale uses TradingView's maths (lightweight-charts `TimeScale::scaleTo`):
  bar width = width at the start × (right − x) / (right − x at the start), so
  the date grabbed stays under the pointer; toward the right edge zooms out.
- Dragging the chart pans the price only while autoscale is off, as in
  lightweight-charts (`PriceScale::startScroll`/`scrollTo` return early when
  auto): with it on, a drag only scrolls through time. A vertical twitch used
  to end autoscale, so zooming afterwards squashed the candles.
- **New bars never move a chart someone moved** (issue #181): whatever replaces the bars
  (the source's after the cached ones, older ones, ADJ, another chart type) ends in
  `Chart::keep_place`, which keeps the distance from the newest bar, or the bar at the
  right edge when scrolled back. `latest_right()` is for opening and the buttons that ask
  for it. A range still being fitted (`fit_days`) stops at the first move by hand
  (`Chart::moved_by_hand`).
- The price pane's legend ends in a faint caret button (`legend_toggle`) that
  folds its indicator and compare rows away (`Chart::legend_collapsed`, saved
  in `ChartState`); the symbol's row stays. Lower panes don't fold.
- The interval in the symbol's row (`legend-tf`) opens the intervals menu
  (`Action::IntervalMenu` → `App::interval_menu`, drawn by
  `legend_interval_menu`); its rows are the top bar's (`interval_rows`).
  A press on a grid cell or a chart window activates that chart first, so
  it changes the chart clicked (all of them with Sync interval on), in
  its own window too, where there's no top bar. The title is one
  galley with `TITLE_GAP` around each "·" (sections' leading space), so
  the interval's wash (`TITLE_WASH_X` past its glyphs) keeps clear of the
  dots, and its text stays "BTCUSDT · 1h · BINANCE" for tests; the wash also
  shows while its menu is open (`set_interval_menu_open`). The menu hangs
  under the interval's rect, and a press there is the toggle's, not a
  click outside (a second click closes it).
- **Narrow panes** (PR #57, reworked): the symbol's row is measured, never
  cut. After the title come groups of cells (funding; O H L C; change and
  volume), placed by `title_block` one step at a time: beside the title
  (the values only all together), then under it from the legend's left
  edge, like the rows below (whole groups to a row), then two columns shared by every group
  (O H / L C / change and volume line up), then one cell to a row. A
  title with no room loses its exchange. Indicator values do the same
  (`study_values`): beside the name while they all fit, else together
  under it; the row's hover and backing cover them, so rows below follow.
  With a logo, every row's text under it starts `LOGO_TEXT_INSET` (4 px)
  in, so first letters sit under the logo's middle; a compare row's smaller
  logo shares that middle; backings and hover keep the left edge.
  The O H L C letters are `trc("ohlc", …)` (Chinese 开= 高= 低= 收=; the
  rest keep the letters, as TradingView does).
- A pane's legend is clipped to its pane and shows the rows that fit; the
  last becomes "N more" (names in its tooltip; a click opens the Object
  tree). There's no cap on indicators (TradingView caps them by plan).
- A scroll area that holds a form needs `auto_shrink([false, true])`, or it
  shrinks to the form and its scrollbar lands mid-dialog.
- **Chart types** (`chart/transform.rs`, `draw_series`): bars, candles, hollow,
  columns, line, line with markers, step, area, baseline (level % of pane height),
  high-low, Heikin Ashi, Renko, Line Break, Kagi, Point & figure. HA, Renko, Line
  Break, Kagi and P&F **change the bars** (studies run on them, as on TradingView):
  `Chart::display()` = raw → ADJ → transform; box size is ATR(14) by default or fixed
  (Chart settings → Symbol). Bricks formed on one bar get times 1 ms apart so the
  time↔index maps stay strictly increasing. HA ticks update incrementally; the
  others rebuild everything on each tick. Not done: range bars (need ticks).
- **Workspaces** (`workspaces.rs`, Nov 2026; the maintainer picked numbered pills
  in their own row above the top bar, the layout menu staying in the top bar):
  each is a whole `LayoutState` (its charts, grid, sync, sizes). Only the shown one
  is live in `App`; the others are `Ws::saved` and nothing of them loads or
  streams (`switch_workspace` saves the shown one, then `install_layout` the
  other). A named layout saves them all as `LayoutSet { version: 3, current,
  workspaces: [{ name?, layout }] }`; `LayoutSet::parse` reads older layouts as
  one workspace. A pill's name is the one given (right-click → Rename, or a
  double-click; empty goes back) or its main chart's ticker (chart 0 of the grid,
  the big one). The shown pill is accent-soft with a filled number square; the
  others muted. Drag to reorder (`drop_index`), middle-click closes, the menu has
  Rename, Duplicate, Close, Close others. Keys (`keys::Action::WORKSPACES`, all
  changeable): Ctrl+Tab / Ctrl+Shift+Tab, Alt+1…9, Ctrl+T (new), Ctrl+W (never the last), Ctrl+Shift+T
  (the last 10 closed, this run only). A new workspace opens on the layout last used
  (see "Untitled" below); a blank one is a blank chart
  (`Symbol::bare("")`: `open_chart` loads nothing, no legend or watermark, a "Pick a
  symbol" empty state) with symbol search open. The app's buttons
  (`shell::app_buttons`: overview, multi-chart view, layout menu, full screen,
  snapshot, Settings) sat at the row's right until Dec 2026; they're back at
  the top bar's right (the maintainer's call, so the row is a title bar with
  only tabs and the window's buttons). `TOP_H` went 44 → 36. Charts keep their
  scroll and zoom: `ChartState::view` (`SavedView { bar_w, right_time, ahead }`, none time
  = following, `ahead` bars past the newest one when not at the usual margin) goes into `Chart::pending_view` and is put back on the first bars
  (`replace_bars`); a symbol or interval change drops it. A blank chart shows only a "Pick a
  symbol" button (`Action::PickSymbol`; no legend, watermark, scale numbers or
  "Loading…"). Charts in other workspaces follow workspace 1's main chart's `ChartStyle`
  (`follow_first_style` on every switch) until their look is changed there
  (`Chart::style_given` vs `style`; saved as `ChartState::own_style`). The blank
  chart's button is in the dialogs' look (`rounded_gradient`: their glow as one mesh).
  The multi-chart's active outline rounds only where it meets the chart area's corners
  (`shell::CARD_R`). Drawings use their own colours: `Tool::two_colors` (a fill, a
  position's stop, a volume profile's down volume) on the bar and in Settings; older
  positions and profiles (the default blue style) keep green/red and blue/yellow. The pills
  scroll sideways when they don't fit (hidden bar, the wheel scrolls them), and
  `Workspaces::reveal` keeps the shown one (and "+") in sight after a switch.
  Rows: `BAR_H` 34, `TOP_H` 32. Speed: `many_workspaces_stay_smooth` (ignored; set
  `OPENTERN_PERF_IMPORT` to an export) imports into a scratch folder, puts a custom
  index in each of ten workspaces and checks a frame costs the same as with one
  (Nov 2026: 0.86 ms with 1, 0.73 ms with 11; a switch ~28 ms, slowest 54 ms). `Chord::usable` now allows Tab, Enter and
  the arrows with Ctrl or Alt. Still: `workspaces`. The agent acts on the shown one.
- **Favourite bars styles** (Dec 2026): favourites kind `bars_style` (`app::BARS_STYLE_FAVS`, keys
  `SeriesKind::key`), `App::bars_styles` in `SeriesKind::ALL` order. With none starred the top bar
  keeps the single style button (`chart_type_menu(.., caret: false)`); with some, each is a
  `w::bar_icon_toggle` (the current one in the accent; the current style too if it isn't
  starred), then a caret opens the menu. The menu's rows are `w::menu_item_painted_trailing`
  with `shell::row_star`: unlike the interval rows, every row shows a quiet outline star (with
  hover-only stars nobody found the feature). The popup has a fixed id (`bars-style-menu`): starring
  the first style swaps the icon button for the caret, which would otherwise close it. It closes
  only on a pick or a click outside.
- **Multi-chart** (`multi.rs`): 15 grids for 1–8 charts; sync symbol, interval,
  crosshair (default on), time, date range. **A smaller grid hides its extra charts**:
  their state (symbol, interval, indicators, panes, style, view) waits in `Multi::dormant`,
  data and scripts stopped; a bigger grid brings each back as it was left, and every other
  cell starts as the layout menu's **NEW CHARTS** says: `NewChart`
  (`Arrangement::new_chart`, default `CopyActive`) — the active chart whole, or its
  symbol and interval with nothing on it (`Blank`). Blank cells take the workspace's
  look (the active chart's style and EXT: a chart's Settings changes its whole
  workspace), not the app's; a chart opened in its own window follows the same
  choice. The grid diagrams sit above NEW CHARTS and the menu stays open, so
  growing the grid and *then* picking "Copy this chart" still fills the cells
  the grid just made while the menu is open (`Multi::fresh`): a cell is left alone once
  worked on (`ChartState::same_chart` ignores scroll and a pane's data-driven price scale,
  but not a dragged divider). **A hidden chart comes back unless a new chart covers it**
  (`ChartState::covers`: same symbol and interval, no compares or own look, every
  indicator with the same inputs): an empty cell or an old copy from before the active
  chart had its indicators gives way to a new one, and nothing with work on it is ever
  replaced, after a restart or a workspace switch too (both go through `install_layout`;
  PR #114 first dropped every saved hidden chart there). A cell made new this run and
  hidden still as it started (`Multi::made`) isn't kept at all, so the next grow follows
  NEW CHARTS as it is then.
  Sync reaches the cells on screen only. "Apply to all charts", in
  Settings → Chart (`style_everywhere`, `ext_everywhere`) or a chart's Settings
  (`style_in_workspace`, `ext_in_workspace`), reaches the hidden
  cells too, whose state is all they have.
  **The active chart lives in
  `App::chart`; the others in `App::slots`, swapped into place by `with_slot`**
  (panic-safe), so every "the chart" code path works per chart. Each slot has its own
  `ChartUi`, scripts and strategy runs; inactive charts poll scripts, strategies and
  paper lines each frame. Pressing a cell activates it. Layout JSON is now
  `LayoutState { grid, sync, active, cells, charts, windows }` (old single-chart JSON still loads).
  `cells` are dragged sizes (unit rects; `None` = the grid's own; checked by
  `cells_fit`): `dividers` finds the edges, `move_divider` moves every cell edge at
  that position (so the grid stays tiled) down to `MIN_W`×`MIN_H` per chart; edges
  are interacted after the charts (they win the press) and a press on one doesn't
  activate a chart. `Multi::maximized` (Alt+Enter, not saved, and the button at
  the chart's top right while the pointer is on it: `max_button` steps aside from
  the favourite drawings bar) paints one chart in
  the whole area and follows the Alt+arrows (`step_chart` → `neighbour`: the
  nearest chart that way, in line first, wrapping round; all four directions,
  `keys::Action::CHARTS`). Holding the chart to pan shows a grabbing hand
  (`chart/ui.rs`). Time and date-range sync (`sync_views`): a chart
  leads only when its own view moves (`Multi::seen`; the one under the pointer
  first, then the active one), so pointing at a chart moves nothing and a
  coarser chart's times never feed back into a finer one (PR #82's report). A
  new bar isn't a move (the bar count changed), and charts the sync just moved
  settle without leading (`Multi::synced`). A resize or a chart's bars coming
  in re-pushes the active chart's view (`last_view` holds every width).
  Date-range sync uses the leader's real plot width. Monthly charts follow
  Time sync by the candle holding the time, but can't lead it. Mirrored
  crosshairs land on the candle holding the time (`Chart::crosshair_index`;
  calendar months past the last bar), and their date tag names that candle.
  The mirrored bar also selects the OHLC, volume, indicator legend values and
  Data window; a local pointer takes priority, and without a crosshair the
  values return to the latest bar.
  Session ids come from `chart::new_session_id()` (global). Drawings saved on one
  chart reload on other charts with the same symbol. Alerts still evaluate against
  the active chart's studies only.
- **Compare/overlay** (`Chart::compares`): Compare puts the scale in percent and
  scales each symbol from the first visible bar; Overlay draws on its own fitted
  scale. As-of join on time. Legend rows with hide/remove. Saved in the layout.
- **Bar replay** (`chart/replay.rs`): Replay → click a bar → play/pause, step,
  speed (10 s … 0.03 s per bar), jump to real time. Live data goes to the hidden
  bars meanwhile; studies and strategies only see replayed bars; no history paging
  while replaying. More in "Replaying several charts" below.
- **Built-ins drawn by the chart** (`series/builtins/charted.rs` metas with no
  plots, painted in `chart/profile.rs`; numbers in `series/profile.rs`): VPVR,
  Session VP, Visible Average Price, Seasonality (own pane, month axis). Drawing
  tools: Anchored VWAP, Fixed Range VP, Anchored VP. 96 built-ins in all.
- Nov 2026: Moving Average Adaptive (KAMA), Hamming and Channel (`ma.rs`): 102 built-ins.
- **Screener tab** (`screener.rs`): what it runs on (`universe.rs`, Strategy Lab's
  Portfolio too) is one of the user's watchlists or indices, never a list of ours (the
  maintainer, 24 Dec 2026); the picker nests them when there are both, and says to create one
  when there's neither (an empty watchlist counts as none). An index is screened whole in a card
  on top (`Row::whole`, `index_card`; one line when the panel is low; not in the filters or a new list),
  then "Members" with their count and how many rise and fall (`members_head`), and the members' table.
  Stills: `menu:screen-universe`, `menu:lab-universe`. Columns price, change, 1W/1M perf, volume, rel
  volume, RSI, vs SMA 50/200, ATR %, plus an optional script column (any built-in
  plot, or a Pine file compiled per symbol) computed on rayon. Filters above/below.
  Uses the new hub **`Request::Fetch`** (one-off bars, cache first, 4 worker
  threads; also for portfolio backtests and `request.security` on other
  symbols, whose bars a run fetches too: `Extra`). Settings saved under the `screener` key.
- **Screener indicator boxes** (Dec 2026, the maintainer's design): `ScreenSetup::scripts`
  is a list of boxes (up to `MAX_SCRIPTS` = 15; `ScreenScript::None` = an empty box, no
  column), added with + beside the last. `Field::Script(i)` is box i's column (saved as
  `ScriptCol(i)`; old saves' `"Script"` and `script` load as box 0: `migrated`). Each box:
  a searchable list (as the timezone picker: `search_field`, `menu_item` rows with a grey
  note, `menu_rule`s), its plot, settings (sliders button: an inline panel with the
  chart's own inputs form, `dialogs::study::input_rows`) and ×. Names: the short name and
  the numbers of the first input group ("RSI 14", "MACD 12 26 9"), the plot when it isn't
  the main one (`screen_col_name`). Pine metas are cached by file and mtime
  (`pine_meta`; each compile leaks its `Meta`). The maintainer wants it uniform and
  never cut off (Dec 2026): list, interval and Run on the first row, then one indicator
  box a row, a hairline (`form_rule`), then one filter a row (a row too wide wraps in
  itself), and under it all "Add indicator", "Add filter" and "Save template" (no empty
  box until one is added). The setup scrolls on its own past half
  the panel, so the table keeps room. `OPENTERN_STILL=screener-filters` shows two
  boxes and three filters. Hidden (top right,
  `setup.hidden`, the app's checkbox: ticked = hidden) keeps columns out of the table.
  Boxes grow in and shrink away (`ANIM`, drawn full width in a clipped child); the
  settings panel unfolds with `widgets::unfold` (height eased, last frame's height). The setup is read before any run or
  save (`screener_load`; a still's run once saved defaults over it). The agent's tool
  takes `scripts: [{builtin|file, plot?, inputs?}]`; fields `script`, `script_2`, … by box.
- **The Screener's table** (Dec 2026, asked for less of a wall of numbers): the logo and
  ticker, the price in semibold, the change as a pill (`widgets::change_pill`), a small
  chart of the last `TREND` closes at the screen's interval (`Row::trend`,
  `widgets::trend`; it goes by its own direction, not the day's), then the rest quietly.
  Headings are short (`Field::head`). A narrow panel ends with the small chart and the
  other columns scroll sideways.
- **Screener templates and Create new list** (Dec 2026): `ScreenTemplate` (indicators,
  filters, hidden columns; not the list or the interval) saved as template kind
  `screener`, so Export and import carries it. Templates (beside Hidden) lists them, the
  one matching the setup lit; a click replaces the setup and runs it. A row between the
  setup and the table, outside its scroll, holds Add filter, Save template and (right)
  Create new list: `Screener::matches` (rows that loaded and pass, in the table's order,
  once the run is done) into a new watchlist, opened for naming.
  `OPENTERN_STILL=tab:screener,screener-filters,menu:screener-templates` opens the list.
- **Screener crosses** (Dec 2026): `Op::{CrossedAbove, CrossedBelow}`; a `Filter` may
  compare `against` another column, look `within` 1–`MAX_WITHIN` (20) bars, and skip the
  forming bar (`closed`). `measure` keeps each column's last `KEEP` values aligned bar for
  bar (`Row::series`) and whether the last bar is still forming (its start plus the
  timeframe after now: a daily stock bar counts as forming until midnight, so Closed
  bars then looks at the day before). Crossed above = above now and at or below on the
  bar before (`Row::meets`). The agent: `op: crossed_above|crossed_below`, `against`,
  `within`, `closed`.
- **Snapshot** (camera, Alt+S): download PNG to `<workspace>/snapshots/` or copy.
- **Widgets** (`side.rs`, `notes.rs`): Hotlists (Binance 24h tickers; Yahoo
  predefined screeners for US stocks), News (`feeds::news`, all sources at once
  on threads, merged newest first, deduped by title, ≤ 2 weeks, ≤ 50: Google
  News RSS search for every symbol (name from the description, `when:7d`,
  en-IN for NSE/BSE; personal use), Yahoo search for non-crypto, CoinDesk/
  Cointelegraph/Decrypt/The Block RSS for crypto and Economic Times/Mint
  markets RSS for India, kept only when a headline names the symbol (whole
  words), except an Indian index keeps all; CryptoCompare now needs a key),
  News has a refresh button (spins while loading); News and Hotlists
  ask again 15 s after a failure (`side::RETRY`).
  Calendar (NYSE/NSE holidays and early closes as date tiles with pills, the
  symbol's dividends and splits by year), Notifications
  (alerts, snapshots, updates; dot on the rail when unread). Every `App::notify`
  also pops up a card (`notes::card`) at the app's top right, under the top bar
  (over the side panel), for 6 s: the dialogs' border and green sheen (`dialogs::border_stroke`,
  `sheen`), icon disc, title, text, × on hover; held while pointed at. Side panel
  lists (Alerts, Object tree, Notifications) use the watchlist's rounded hover rows,
  no rules between rows, plain-case headings (`objects::heading`, `object_row`). Hub requests
  `Hotlist` and `News` (`data/src/feeds.rs`).
- Stills: `OPENTERN_STILL` also takes `kind:<chart type>`, `grid:<Grid>`,
  `compare:<ticker>`, `tf:<interval>`, `symbol:<id>` (e.g. `NSE:INFY`), `replay`, `screen`, `widget:<name>`.

## UI pass 4 (21 Oct 2026)
- Settings is a gear at the far right of the top bar (right of the camera); the
  hamburger is gone. Indicator templates can be starred (favourites kind
  `indicator_template`); starred ones show as buttons right of the templates
  button. The drawing toolbar slides like the side and bottom panels.
- Symbol search only scrolls to the selection on arrow keys (it used to pin the
  list every frame, so the wheel couldn't scroll).
- **Search filters** (issue #48, Dec 2026, as TradingView's): beside the kind tabs,
  two dropdowns, the exchanges (`symbol::VENUES`, those of the tab; grouped by
  kind under All; none for Indices and Futures; checkboxes, several at once; the
  menu stays open) and, for All and Crypto, the type (Spot, Perpetual). The
  dropdowns always look the same (the maintainer: "the filter columns stay the
  same"); what's picked shows as tags in a row under the tabs, each with a × (the
  pointing hand over it), "Clear all" for two or more. The tags take their height
  from the list, so the dialog keeps its size. The dropdowns have fixed widths so
  nothing shifts, and drop under the tabs when the row is too narrow (long
  translations). `opentern_core::SearchFilter` goes with each
  `Request::Search`: the worker filters before it keeps the top 60, asks Yahoo
  only when the filter allows stocks/funds/pairs, and lists the exchanges'
  symbols for an empty query (`browse`). A typed `OKX:` prefix wins over the
  picked exchanges; B3's and IBKR's own lookups run when they're the only one. The filter is kept (`search_filter` value) for
  every search, across runs; an exchange or type that doesn't fit a new tab is
  dropped (`symbol::fit`). With nothing found and a filter on, "Clear filters".
- Quieter controls (`theme::visuals`): fields a shade under their surface, a soft
  focus ring (`selection.stroke` at 60%), neutral hover instead of an accent
  outline, deeper popup shadow, 32 px menu rows.

## UI pass 6 (24 Nov 2026)
- **Look:** Tern Dark is deeper (bg #0D1016, card #13171E, elevated
  #181D25, hairline border #232A34) with a brighter green (#2FD48A, dark
  text on it); Tern Light (was Opentern Light) is white on cool grey (#F3F5F7) with
  #0A9A5C. T3 Code was the structural reference only (layers, hairlines,
  roomy dialogs), not its colours (the maintainer: stay with Opentern's
  palette). `Theme::edge()` (popup/field hairline) and `Theme::field()`
  (field fill; dropdowns share it) live in theme.rs. `widgets::accent`
  reads `visuals.hyperlink_color` (full strength; the selection stroke is
  60%), and `widgets::ink_on(fill)` picks text for an accent fill.
- **Dialogs:** `dialogs::frame` draws a hairline under the title, edge to
  edge (`MARGIN` 22). `section()` is a sentence-case heading now (no
  capitals). Stacked forms: `widgets::{stacked, pair, field_label, area,
  chip, form_rule}`; the alert dialog uses them (labels above, chips for
  delivery; the webhook chip clears the URL when off).
- **Script explorer keys** (`Editor::tree_keys`): a row click gives the
  explorer the keyboard (`tree_focus`, a press elsewhere or Esc takes it
  back); `App::shortcuts` stands down while `tree_has_keys`. Ctrl+C/X put
  the path on the clipboard as text too, so Ctrl+V arrives as a paste.
- **Renaming or moving a script that's on a chart** (`App::follow_script_move`):
  each run takes the new path and recompiles in place (Python gets a new
  worker), keeping its uid, inputs, look and pane; other workspaces, every
  saved layout's study ids and the strategy settings key follow.
- **Watchlist import** (Dec 2026, Discussions #125; `listimport.rs`): "Import
  from file" under a new list's empty state, and Import → File or Paste in the list's
  menu (PR #153). Paste never reads the clipboard by itself: the rows make room for a
  place to paste into (`paste_area`), which waits for Ctrl+V; Esc, × or another list
  brings them back (the maintainer, 24 Dec 2026). Still: `paste-list`. `parse_copied` reads pasted text, which can be a message or a password:
  in a part with small letters and more than one word, only `$nvda`, `NSE:TCS` and words
  in capitals count, and words cased like passwords or over 24 long are never looked up.
  Ctrl+Z takes an import out again (`Undo::Imported`), or stops it while it runs
  (`stop_import`); Clear list ends it too. `parse` reads
  TradingView's `###Section,EX:T,…`, plain lists, or a table by its symbol column
  (`SYMBOL_HEADERS`; no known header = plain list); Yahoo's `.NS`/`.BO`/`=X` become
  ours; `BTC/USDT`, `ETH-BTC` are joined (`join_pair`; a dash only before a known
  quote, so `BRK-B` stays). Untrusted: 2 MB, `MAX_SYMBOLS`, ticker-shaped tokens
  only. Lookups go through symbol search one at a time (seqs from `IMPORT_BASE`;
  Yahoo blocks bursts). The maintainer wants any spelling to work, so a miss tries
  `candidates` in turn: without the exchange, then without each ending (`.P` kept:
  a perp isn't the spot pair). A result counts only if its id, or ticker, is the
  query (`best`; `-` and `.` alike, for `BRK.B`): BTCUSDC never takes BTCUSDT. Rows come in in order; a progress line shows
  above them; a notification lists what wasn't found.
- **Watchlist switcher:** a sideways-scrolling strip of names
  (`list_tab`), hidden with one list.
- **Calendar (Dec 2026, `side.rs`):** a market picker at the top right
  (`calendar_picker`: a menu of checkboxes, `CAL_MARKETS`, saved as
  `calendar_markets`; US and India until picked; still
  `menu:calendar-markets`) and three views: **Upcoming** (economic releases
  from `opentern_core::economy` for the picked markets' economies, plus
  their holidays, early closes and special sessions, one row when several
  markets share a day off; Today / This week / Later over 45 days, in the
  chart's time zone (`Chart::tz`: Exchange, UTC, this computer's or a city);
  the next release today counts down; the chart's own dividends and next
  earnings too), **Holidays** (each picked market's own list, folding,
  remembered in `calendar_folded`), and the chart's symbol (every stock, and
  anything with events: dividends, splits and earnings with the chart's
  D/S/E discs, `chart::ui::corporate_mark`; still to come first, then by
  year; earnings beat green, missed red, the estimate and surprise on
  hover). Corporate dates are exchange days kept as UTC midnight: never
  shifted by a time zone. Still `calendar:<upcoming|holidays|symbol>`. Names sit
  in one column; a second flag tucks in behind the first. Release dates are
  listed in `core/src/economy.rs` with their sources: add the next year's as
  they're published (India's CPI/GDP, euro area and UK inflation aren't in:
  their calendars only load in a browser).
- **Selected/on fill** (`Theme::accent_soft`): the accent steeped into
  near-black (white in light themes): a deep, rich green, with
  `accent_ink` text and `accent_edge` borders. A grey "lift" and a plain
  green wash both read cheap to the maintainer.
- **Popups:** `Theme::popup()` (deeper than `elevated`) for menus and
  dialogs; dialogs add `dialogs::sheen` (light from the top, drawn as
  stacked rounded bands so corners stay round). Meshes can't be clipped to
  rounded rects: `color::round_off` masks their corners with the popup
  fill. Sliders go through `widgets::slider`. Colour picker: Swatches /
  Custom (SV square, hue bar, hex, RGB); still `colors[:custom]`.
- **Selection:** `selection.stroke` is both selected text's colour and a
  focused field's ring, so it's the text colour with a touch of accent;
  the agent panel sets it to the text colour exactly.

## 0.1.5 (27 Oct 2026)
- **Onboarding** (`onboarding.rs`): a new workspace only (no saved layout or
  watchlists; settings key `onboarded`, set silently for older workspaces;
  never headless). Welcome → markets (`Market::symbols()`, top 7 each) →
  first chart (cards with sparklines via `Request::Fetch`, seq ≥
  `onboarding::SEQ_BASE` = 1 << 44, checked before feeds). Enter makes one
  watchlist per market. Leaving: FOLD (onboarding still covers the app) →
  the card becomes a window onto the chart and grows to `grid_rect` (waits
  up to 1.5 s for bars) → SETTLE. Colours are the logo's greens whatever the
  theme. Stills: `onboarding`, `onboarding:1`, `onboarding:2`.

- **Themes**: Tern Dark (Opentern Dark's surfaces, accent #22B56C) is the
  default dark theme; Opentern Dark is gone (`by_name` maps it). Opentern
  Light is white and sage with #07834A. Primary buttons draw white text on
  the accent whatever `on_accent` says.
- **Prices**: a symbol on a live chart has one price, the chart's
  (`App::chart_price`): the watchlist, the overview, paper trading and
  alerts all use it, and its quotes are ignored; not in demo (each demo
  timeframe is its own path). Quotes used to move the chart's forming bar
  (`take_quote`, removed Dec 2026): the chart's own feed is never behind
  the quote feed, and a late quote moved the chart back and fired a
  one-shot alert (issue #46).
- **Bottom panel** height is clamped to the window (`panel_max_h`, chart keeps
  180 px).
- Gotchas: `ui.set_opacity` replaces the parent's opacity (a child faded
  with `set_opacity` ignores its step's fade; use `multiply_opacity`). A new
  workspace has no `scripts/` folder; create it before starting a CLI there.
  Don't animate font sizes (each size re-rasterises glyphs). Screenshot
  bursts with grim stutter the compositor; measure frame pacing instead.

## UI pass 5 (22 Oct 2026, for 0.1.3)
- Shortcuts: `Tool::shortcut()` is the one table (TradingView's Alt T/H/V/C/F,
  Alt Shift R; the rest Alt Shift + letter, a test keeps them unique);
  `Tool::for_key` dispatches; Alt L/P/U scale; Ctrl Alt H hides drawings.
  Settings → Keyboard shortcuts (`settings::shortcuts`) renders the sheet; a
  rail button beside the theme switch opens it. Alt A / Alt S ignore Shift. Alt W puts the chart symbol at the end of the open list's top section (Ctrl W closes editor tabs, Cmd W windows on macOS).
- Watchlists (`watchlists.rs`): `Item::{Section, Symbol}` (untagged JSON, so
  old symbol arrays load), `Watchlist::symbols()`; title button with a menu
  (rename, add section, new list, delete), switcher circles, drag
  to reorder, sections fold; a header's + (shown while pointed at) or its menu's Add symbol adds to that section (`Pick::Section`), and a new section's name starts selected. Still `watch-sections` splits the starter list.
  A row's menu has Open in new workspace (PR #54); dragging a row onto the
  workspace row does the same (also from a colour's list, which doesn't
  reorder). While held, the row's logo and ticker ride on a card under the
  pointer (`drag_chip`, ringed in the accent over the workspace row), and the
  row shows the new pill at its end (`Workspaces::incoming`, set by the
  watchlist with its pass number, since the row is drawn first;
  `Workspaces::bar` is the drop zone). Stills `watch-drag` and
  `watch-drag:bar`.
- Hotlists: `HotMarket::India` = NIFTY 50 via Yahoo spark (20 symbols a
  request), gainers and losers only (no volume), fetched only while open.
- Update pill (`shell.rs::update_pill`, 23 Dec 2026; it was an icon in the rail): in the
  title row left of its buttons on every desk, filling with the download, then
  "Restart Opentern". Still `update:<pct|checking|ready|retry|available>`.
- `widgets::option` rows are at least as wide as their text.
- Screenshot script lesson: only ever kill the process you launched (match its
  own `--data-dir`), never "an opentern window that isn't the user's pid".

## What's new card (0.2.0)
`whatsnew.rs`, from Magpie's: `RELEASES` (newest first; plain points, up to 4 for a
small release and more for a big one, biggest and most useful first; optional PNG). Opens as `Modal::WhatsNew` on the first launch of a newer
version (settings key `seen_version`, or the updater's
`OPENTERN_UPDATED_FROM`); a workspace onboarded before 0.2.0 sees 0.2.0's;
new, demo, still and headless runs start as seen. Settings → About →
What's new reopens it. Still: `whatsnew`.

**Festive cards** (`festive.rs`): on a few days of the year one release's card has a scene
across its top, and its icons in the scene's two colours. Every other release, and any other
day, has the normal card. They're kept for another year (the maintainer, 24 Dec 2026): set
that scene's `RELEASE` to the new version. What moves stands still while the window isn't in
front, and nothing may flash.
- **Christmas** (`festive/christmas.rs`, 0.4.0, 20 to 31 December): an SVG scene with a
  greeting in gold lettering; bulbs, sparkles, snow and blinking reindeer move over it. The
  scene and lettering are made by `scripts/festive-cards/` (`christmas.py`, `greeting.py`; the
  script letters are Great Vibes, SIL OFL, outlines only, so no font ships). A new language
  needs its greeting in `greeting.py` (a test says so).
- **New Year** (`festive/newyear.rs`, 0.4.2, 1 to 14 January 2027, as people update over two
  weeks): one chart, no text (the maintainer picked it from mock-ups, 1 Jan 2027). 2027
  stands in candles with the 7 in colour, the price line goes over it like a ridge, and an
  order book's heatmap hangs above as northern lights that drift slowly; the last candle
  ticks now and then. It's drawn from the numbers in that file in the theme's colours: the
  lights and the 7 take the accent, or the theme's green where the accent is a grey (Graphite,
  Snow). Candles and cells sit on whole pixels at every scale (`Plan`), and what that leaves
  over goes between the numerals. The lights are a texture with one pixel for each cell. For
  another year: other `CANDLES` and `RIDGE`, and the year in `on`.

Stills, whatever the date: `whatsnew:christmas`, `whatsnew:plain`, and `whatsnew:newyear` on
0.4.2's notes (`whatsnew:newyear:<seconds>`: that far into its drift); `,scroll-end` for the
card's last points.

## Windows notes (0.2.0)
- `crates/app/build.rs` embeds `assets/opentern.ico` and version info with
  `winresource` (Windows only); without it Start, search and Settings → Apps
  showed no icon.
- `.gitattributes` forces LF checkouts: Windows runners check out CRLF, and
  `include_str!`'d `.logo` files then failed to parse (no symbol logos).
  `logos::render` also strips `\r` now.
- **Startup flash** (`win.rs`, from pull request #55): winit shows a window built
  maximized before it hides it, so `main` drops `maximized:true` from eframe's
  `app.ron` (main workspace only) and `logic` keeps the window DWM-cloaked until
  its first frame is up, maximizes it, then uncloaks. A 3 s timer uncloaks it
  whatever happens; never remove that net. Drop all of it once eframe creates
  windows hidden and shows them after their first frame.
- **Fullscreen from maximized** (issue #72, our title bar only): winit keeps
  the window maximized when it goes fullscreen, and its `WM_NCCALCSIZE` fits a
  maximized window without a frame to the work area, so the interface stopped
  short of the taskbar's strip. `titlebar::toggle_fullscreen` (Shift F and the
  button) goes through `win::fullscreen`: un-maximize, fullscreen, and maximize
  again on the way out, cloaked until a pass has drawn the new size
  (`settle_fullscreen`, 0.5 s at most, a 1 s timer net). Skipped when the
  maximized window already fills the screen (auto-hidden taskbar).
- **Chart windows' builder** (issue #74): built from where the window opened
  only (`ChartWindow::opened`). egui re-sends position and size whenever the
  builder changes, and winit un-maximizes a window it moves, so feeding the live
  rect back made a maximized window un-restorable. The layout saves the normal
  rect plus `maximized` (`windows::kept`).

## Motion (Nov 2026)
- **Popups** (`popups.rs`): an end-of-pass hook fades and grows every Foreground/Tooltip
  area's painted shapes, and paints a closed one's last shapes while they fade. Nothing
  to do for a new menu or dialog. Layout and input don't see it; tests have it off
  unless they call `popups::enable`.
- **Hovers** ease: `motion::hover(&resp)` (or `hover_if` for rows whose buttons take the
  hover), never `if resp.hovered()` picking a colour. egui's own buttons go through
  `widgets::eased`, combo boxes through `widgets::combo`.

## Favorite drawings toolbar (Nov 2026, from pull request #4)
- `favbar.rs`: a floating bar over the charts with the starred tools (favourites kind
  `tool`, keys `Tool::key()`, in order). **Off by default**; the star button in the
  drawing toolbar shows it, and starring a tool does too. A new workspace is seeded
  once with `DEFAULT_FAVORITE_TOOLS` (five: trend line, horizontal line, rectangle,
  Fib retracement, text; `fav_tools_seeded` in settings), so an emptied list stays
  empty.
- Where it sits, its orientation and folding live in `Arrangement`
  (`fav_toolbar*`), saved with the window like the rest of the layout. The position
  is a fraction of the room it can move in, measured with the unfolded size, so it
  keeps its place as the window resizes and folding leaves the handle put. Nothing
  is written to the workspace while it's dragged.
- Shown only in a pass where `chart_grid` ran (`FavBar::charts_pass`): not over
  Settings, the overview or a maximized bottom panel; and not while a snapshot is
  pending (`App::snap`), so snapshots never include it.
- Laid out by hand (every rect computed up front, kept in `FavBar::at` for tests).
  The body (tools, divider, orientation) folds into the handle: clipped and faded
  with `motion::toggle`. Its show/hide fades on its own, so `popups.rs` leaves the
  `fav-toolbar` area alone. Buttons are `widgets::tool_button_at`, the drawing
  toolbar's look; the frame uses the popups' fill, edge and shadow.
- Reordering: a tool's button senses drags; while one is lifted, a ghost follows the
  pointer, a line marks the landing slot (`drop_slot`: how many other tools' centres
  are before the pointer), and the drop moves it once. Dragging anywhere else on the
  bar moves the bar.
- Drawing toolbar groups have no arrows: a click picks the group's tool; a click on
  it while it's picked, or a right-click, toggles the flyout. Flyout rows carry a
  star (`tool_menu_row`); the list stays open while starring.
- `widgets::filled_star` draws Phosphor's filled star (the `fill` font variant,
  `theme::filled`), which lines up with the outline `ph::STAR`.
- Drawing tools stay picked after a drawing by default, until another tool, the
  cross or Esc. The left toolbar's pencil ("Stay in drawing mode", after the
  magnet) is the same switch as Settings → Drawings → After drawing
  (`App::set_after_drawing`): TradingView has it there and people expect it (the
  maintainer, 30 Nov 2026, bringing it back). Measure follows it too (Dec 2026, issue #163): kept, the
  next click or drag starts a new measure and a right-click puts it away
  (`DrawUi::leave`) instead of opening the chart's menu; not kept, a done measure
  stays until the next click. Zoom is always one go. They're in no toolbar group
  (`Tool::group` is None): counted as Cursors' they took the cross's slot
  (issue #63); `App::group_tool` ignores such saved picks.
- Both floating bars ask `App::charts_on_screen` before drawing.
- Menu rows (`widgets::menu_row_tinted`) lay out the hint first and shorten the label
  with "…" to fit; `menu_row_width` sizes a menu to its rows (the tool flyouts do).
- The selected drawing's bar (`drawbar.rs`) shares the look (popup fill, edge and
  shadow, radius 12, 42 high, `tool_button`s at 32) and keeps clear of the
  favourites bar: `drawing_bar_anchor` tries its usual place, then below, above and
  beside `FavBar::at.bar` (last frame's), the first that fits the charts.

## CSV tables in the Editor (Dec 2026)
- **Who knows what:** `editor/grid.rs` is the grid (selection, keys, typing, widths,
  drawing) and knows only the `Cells` trait and the `Ask`s it hands back; `table.rs` is
  the CSV behind it (tools, jobs, undo, find); `csv.rs` the bytes; `values.rs` numbers,
  dates and the clipboard's text; `filter.rs` the rules and their card; `table_bar.rs` the
  bar; `find_row.rs` Find's row. Another file kind brings its own `Cells` and answers the
  same `Ask`s.
- **From the top** (the maintainer, 31 Dec 2026): tabs, tools, Find's row while it's open,
  headings. No breadcrumbs for a CSV, as text either, so nothing moves with the switch; the
  tab's tooltip has the path. The bar has three sizes: labels, icons, and one menu beside
  Filter and Find.
- **Find's row** takes `find.rs`'s state, keys and actions and only draws them differently:
  `find_row_room` makes room under the tools, then `find_bar` hands over to `find_row`.
  Replace is in the same row, or a second one where it doesn't fit.
- **`Doc::text` stays the source of truth.** `csv::Index` holds only where rows start. An
  edit is a `Change` (patches, or a new row order) that `history.rs` keeps and plays back.
  `text::Text` counts its changes (`rev`), so nothing compares a big file every frame.
- **Nobody's data changes by surprise:** a cell keeps its quotes, and gets some only when it
  needs them. The separator is read once; `settle` then makes sure what's written reads
  back as the same table (it may quote a cell full of the rival separator, close a quote
  nobody closed, or pad a short row at the top). `random_tables_and_edits` proves it
  against plain vectors (`CSV_RUNS` for more).
- **A filter only hides.** Everything that writes goes through the lines on show
  (`Shown::row_of`); inserting a column still reaches hidden rows, and deleting all
  columns is refused then. Its rules, the header switch and widths last while the file's open.
- **Jobs:** past 1 MB or 5,000 rows, work runs on a thread (`Doc::job`). The table takes
  nothing in meanwhile and keys wait in order (`Grid::queue`); saving, closing and undo
  wait for it (`poll_table(ctx, true)`). An answer for another `rev` is dropped.
- **Keys:** an unseen text field with the code's id keeps the focus, so input methods work
  and the app's shortcuts stay out; it becomes the cell's own once typing starts.
- Leaving a cell in any way (save, switch, fold, text, close) writes it (`commit_cell`).
- Text is refused past 4 MB: egui lays all of it out.

## Keyboard shortcuts (Nov 2026)
- `keys.rs`: `Action` (the general ones, the price scale's, every drawing tool but the
  cursor) and `Chord` (key + Ctrl/Cmd, Alt, Shift; stored as "Ctrl Alt Shift K").
  `Keymap` = defaults (TradingView's; tools' from `Tool::shortcut`) plus the user's
  changes, kept as JSON under `shortcuts` in settings, read once at launch.
- `App::shortcuts` asks the keymap first (`run_shortcut`), then the fixed keys: typing
  to search, numbers, "/", arrows, Delete, Esc, Ctrl Shift Z (redo's second key). The
  agent panel's keys aren't in it: the sheet lists them as fixed rows.
- **The Editor's** (`Action::Editor(Ed)`, Dec 2026) are changed on the same sheet but
  clash only with each other, and `Keymap::action` never returns them. The Editor takes
  them with `Keymap::pressed` where each belongs. Bold and the files share Ctrl B
  (`Ed::meets`). A default whose keys the user gave to another does nothing. Only
  defaults can be two keys in a row (`Chord::then`, Ctrl K Ctrl C); `Control` is macOS's
  own key. Run, New, Save, Close, Undo, Redo and Files work anywhere in the tab and come before the app's
  same keys while the last click was in the Editor (`Editor::home`,
  `editor_has_keys`); a click anywhere else, the panel's tabs too, takes the cursor out of
  the text and the app's win (Ctrl W used to close workspaces from the
  explorer or after a tab closed). The text field's Ctrl H/K/U/W (they delete) are always swallowed.
- Every label of a shortcut comes from the keymap (`Keymap::label`, `tip`): tool
  flyouts, the favourites bar, undo/redo, scale buttons, hide drawings, overview.
- The sheet (`settings.rs`): a pencil (or a click on the keys) records
  (`SettingsPage::recording`; the app's own shortcuts and Esc-closes-Settings stand
  aside meanwhile): the held modifiers show as lit keycaps beside a pulsing "Press
  keys"; Esc cancels, Delete clears, a usable chord needs Ctrl/Cmd or Alt (or is
  F1–F12). Shared keys stay on both (`Keymap::clashes`): orange-edged keycaps and a
  "!" whose tooltip names the other; pressing them runs the one the user set
  (`Keymap::action`). Rows have no gaps (lines sit midway); their rule stops at a
  gutter on the right holding the pencil and, once changed, a reset.
- **Mouse buttons** (Dec 2026, issue #164): `keys::Click` (middle, back, forward, with
  modifiers) sits beside an action's keys (`Keymap::clicks`, stored as `mouse:<action>`),
  recorded by the same pencil; Delete and Reset take both off. It only works on the
  chart (a middle-click closes tabs elsewhere): `chart::ui` leaves it in
  `ChartUi::click` and `App::shortcuts` runs it next frame. A drag isn't a click, so a
  middle-drag still pans. Not for the Editor's shortcuts or the hold keys.
- **Held keys while drawing** (Dec 2026, issue #80, as on TradingView): `keys::Hold`
  (`Magnet`, "Hold for magnet", default Ctrl/Cmd; `Straight`, default Shift), each a single modifier
  (`keys::Mod`) kept with the chords as `hold:magnet` / `hold:straight`. The sheet lists
  them under Drawing tools as `Action::Hold` rows (never chords; a pencil waits for one
  modifier alone; Delete takes it off; two on one key get the "!"). `shell.rs` folds
  them into `drawing_ui::Tools`: `magnet` is the toolbar's switch flipped while its key
  is held (so input markers get it too); `straight` locks a line's point to a step of
  45° on screen from its neighbour (`Tool::straight_from`; flat keeps the price,
  upright the time) while placing or dragging a point, and a whole drawing being moved
  to straight across or up and down from where the drag began. Shift-drag on a drawing
  then moves it; on an empty spot it still measures. `Action::Magnet` toggles the
  magnet (no default key, as on TradingView). The crosshair's height follows the
  magnet only while a drawing tool is picked or a point is dragged
  (`drawing_ui::cross_y`, issue #89); the plain cross never snaps.

## Date picker (Dec 2026)
`widgets::date_picker(ui, t, id, value, tz) -> Option<Date>`: a calendar button that opens a
month (Monday first, today (in the zone the date is in: the caller gives it) in the accent, the picked day on `accent_soft`; the month and
weekday names through `i18n::date`). The maintainer's rule: **every typed date in the app
gets one beside it.** Today that's Pine `input.time` (`study_inputs::time_input`, in study
Settings and the screener's script settings). Keep it above `widgets.rs`'s tests module:
the translation extractor stops there. Still: `OPENTERN_STILL=…,calendar`.

## Going to a date (issue #156, Dec 2026)

`chart/goto.rs`: one picker (Date | Range, a typed date, a time on intraday intervals,
`w::month_grid`, Oldest), opened by the calendar after the date ranges (`Alt G`) and, without
Range, by the one in the replay bar. It sets `Chart::going`; `App::poll_going` asks for
older pages one at a time (every chart, also hidden ones) until the date is in, then `arrive`
starts the replay or sets `landing`, which the next frame turns into a view (`land`, where the
plot's width is known). At most 500,000 bars: a date clearly further is refused at once.
When it can't get there (too far, no answer) the chart and the replay stay as they were (`Step::Stay`,
issue #169); past the start of the history it goes to the oldest bar (`Step::Short`).
Dates on daily and longer bars are UTC midnights, on intraday ones the chart's zone.
A new symbol or interval cancels it (but for `Going::kept`, a replay's own). Stills: `go-to`, `go-to:range`.
Replay: `replay_at` (a date), `replay_back`; the `Shift` arrows act only while one runs.

## Replaying several charts (issue #184, Dec 2026)

A replay is at a **moment** (`Replay::now`): the end of the candle last stepped to, by the app's
candle-end code (`strategy::bar_end`), never `time + interval`. Everything goes by it:
- A chart shows the bars over by then (`cut`) and the one under way half-built (`half`,
  `chart/replay_parts.rs`), added up from shorter bars that are over too: those of a chart on
  the same symbol in the window, else fetched (`Request::Stretch`, the hub's fetch workers and
  so the request limits; about 1,000 bars ahead at a time). Bars that don't reach back to the
  candle's open, or straddle it, are no use; without any the candle is left out, never shown
  finished. Yahoo keeps little intraday history: far back its candle under way is missing.
- `replay_move` goes forward by ticks (`tick_bars`, one `settle`), back by a rebuild. A
  dividend passed with ADJ on rebuilds too.
- `chart/replay_sync.rs` (`App::tend_replays`, before the strategies each pass): with the button
  on (`App::replay_sync`, saved as `replay_sync`, on by default) one chart leads, the one last worked with
  (`ReplayUi::led`), and the others follow it: choosing, moment, speed, playing, close. Only the
  leader has the controls and steps. A replay plays only while a chart of it is drawn. Any new
  function the user or the agent changes a replay with must set `led`.
- Another interval (or EXT) keeps the replay: `reset_series` empties `full` and the bars that
  come are put at the moment (`replay_absorb`), older ones loaded (`Going::kept`). When there
  are none, a chart alone starts at its oldest bar with a note; one of several stays empty until the
  moment reaches it.
- Another symbol ends it on that chart (`ReplayUi::left`); the Replay button there joins again.
- Nothing else may show the future either: compares (`Compare::shown`, never `.bars` on
  screen), volume profiles' inner bars, footprints (none for the half candle), ADJ by days, and
  `request.security` feeds (`About::now`: only bars over by the moment, with lookahead too).
Stills: `replay:sync`, `replay:solo` (5m and 1h, the hours added up from the 5 minutes: the
demo's intervals are separate walks, so in other demo replays half candles don't match the finished ones).

## Input presets (issue #184, Dec 2026)
`presets.rs`; the Defaults menu in `dialogs/study.rs`.
- **What one holds:** the inputs by id and, for a strategy, its properties (`Props::to_json`, all of
  them, so it gives the same settings if the script's own change). Never colours (inputs of
  that kind too), styles or visibility. A source linked to another indicator is left out: the link
  names one on that chart only. Whatever a preset doesn't hold stays as it is.
- **Applying** goes through `App::apply_preset`: inputs with `set_inputs`, properties as the script's
  overrides, so on every chart it's on, as in Strategy settings. The dialog's Cancel puts both back.
  A click outside or Esc while it asks for a name goes back to the settings.
- **Saved** as templates of the kind `inputs:<study id>`: no migration, they travel with the templates
  in exports and handoffs, and older versions keep them unseen. One this version can't read isn't
  listed, and stays saved. A script renamed or moved takes along its presets and its saved default
  (`follow_script_move`; the default used to stay behind).
- **No Import or Export per indicator** (the maintainer, 31 Dec 2026: too much for each one's menu); the
  workspace export carries them. Its values are untrusted: applying keeps only what the study takes, within
  its limits (`InputSpec::accepts`, `property`).

## The Screener stays live (issue #156, Dec 2026)

`screener/live.rs`. Only while its switch is on (`ScreenSetup::live`, "Not live"/"Live" beside
Run; off by default, the maintainer, 25 Dec 2026: it saves the services' limits): with it off
the tab asks for nothing but what Run does, and `follow.rs` leaves its rows out. Turning it on
runs a screen that wasn't run. Then rows keep their bars (`Row::bars`) while the tab shows:
- **Live prices** (`follow.rs` follows the rows) move the newest bar, at most every 2 s and at
  most a tenth of the time, one batch at a time (`Live::busy`, held by the work itself); every column is then worked out again, scripts included.
  A price counts only when it's newer than the bars, the market is in its regular
  session, and it falls in the newest bar or certainly the next one (`next_bar`). A bar begun
  this way shows no volume until its own bars come. A previous close more than 2% off ours (a
  split) waits for new bars.
- **Bars again**, the neediest first (`Row::need`), at most two out, only when
  `opentern_data::hub::spare` gives a turn (`docs/notes/data.md` → Request limits). A shut market
  is asked once more after its close, then not at all. An answer older than what's there
  (the cache while offline) is dropped.
- `Screener::ran` is what the rows are for: when the list, interval or scripts differ
  (`needs_run`), updates stop and Run lights up. Filters, columns and order apply at once.
- The rows follow their list (`screener_members`), hotlists too (`Universe::Hotlist`, only here:
  a backtest over today's gainers would flatter itself).
- The order holds while the pointer moves over the rows (`hold`).
- Check it on real services: `cargo test -p opentern -- --ignored a_real_screen_stays_right
  --nocapture` (it compares with a fresh run, over the end of a 15-minute bar).

## Price scale menu (Dec 2026, issue #26)
Right-click on the main pane's price scale (`Action::ScaleMenu`) opens `App::scale_menu`, framed
as the chart's right-click menu: checkboxes for Auto, **Scale price chart only**
(`ChartStyle::price_only`), Log, Percent (the A, L, % buttons) and **Invert scale**
(`Chart::invert`, Alt I, issue #80: `YMap::invert` flips the main pane's map, so the
candles, drawings and overlays follow; volume and own scales don't), then Scale settings
(`ChartSettings::scales`, the Scales tab, which has the same checkbox). Toggles keep it open.
With `price_only`, autoscale on the main pane skips every study (plots, drawings, labels);
compared symbols still count; panes below keep fitting their own plots. Turning it on
switches auto back on. The agent: `chart_view scale {price_only}`. Still: `scale-menu`.

## Top bar: starred intervals and styles, fitting narrow windows (Dec 2026)
Intervals and bars styles behave alike: starred ones inline, the current one always shown (in
the accent), then a caret opening the menu; menus have a fixed id (`interval-menu`,
`bars-style-menu`) so starring, which changes the buttons before the caret, doesn't close
them, and every row shows a faint star (`interval_row`, `row_star`). An empty interval list
means the six defaults only until `intervals_set` is stored (the first star or unstar).
An interval typed into the menu or straight over the chart (`Modal::Interval`; both go
through `go_to_typed`) gets a row of its own (issue #157; favourites kind
`interval_own`, so it's exported too; `menu_intervals`): Enter adds and opens it, the star in
the field adds and pins it with the menu still open, the × on its row (on hover) removes and
unpins it. Whole hours typed as minutes ("240") become hours.
`top_bar` fits by priority: each item's width as last drawn (`top-bar-widths` in egui data);
when they don't fit, starred styles other than the current one go first, then starred
intervals, then redo, undo, Replay, Alert, templates, Indicators, the bars style group and
compare, down to the ticker and the interval. Tests read `top-bar-shown` (test builds only).

## Watchlist flags and drawing visibility (Dec 2026, issue #41)
**Flags** (`watchlists.rs`): `Flag` (TradingView's seven colours, fixed in every
theme), `App::flags: Vec<Flagged {flag, symbol}>` in the order flagged, saved as the
`flags` setting (JSON) and carried with Watchlists in export/import (`Lists::flags`
in `core/src/transfer.rs`, merged by `symbol.id`). One flag per symbol, shown in every
list: a 14 px zone at the row's left edge (logo and ticker moved 10 px right), the
filled glyph when set, an outline on hover; a click sets `App::last_flag` or takes it
off; the row menu has a Flag submenu. Each colour with a symbol is a tab in the switcher
strip (`flag_tab`; the strip now shows with one list if anything is flagged), opening
`App::flag_view`. `shown_list()` is what the rows draw: a colour's list has no sections
or dragging, × and "Remove" take the flag off, + and the symbol search's star flag
(`add_to_watchlist`, `watching`, `toggle_watch` follow the view), sorting reorders that
colour's flags, the title menu offers Clear list, and emptying it goes back to the
watchlist. `pair_replaced` moves flags too.

**Visibility** (`chart/draw.rs`): `Drawing::visible_on: Option<Visibility>` (none = every
interval, so older drawings need nothing; `or_all()` keeps a full one as none). A
`Span {on, from, to}` per unit with TradingView's limits (1–59 s/m, 1–24 h, 1–366 D, 1–52 W,
1–12 M); a range reaching its unit's top takes longer counts (120m is in 1–59 minutes).
Renko, Kagi and the other bar styles are drawn from the chart's interval and follow it.
`drawing_ui` skips drawings off on `chart.tf` for painting, hit-testing and box select;
the Object tree dims them; the agent sees `on_this_interval`. The drawing bar's eye
(lit when restricted) opens `visibility_panel`: a checkbox and from–to per unit, then
**Only {tf}**, **{tf} and above**, **All**. The bar lets go of a drawing that's off on the
chart's interval, unless its panel was opened on this interval (it was just turned off
there). Templates keep the look only, not visibility.
The panel's choices are `draw::Shows` (Only, Below, Above, All), always about one interval
(`Shows::on(tf)`), used in two more places (issue #180):
- **Shortcuts** (`Action::Show`, under Drawing tools on the sheet, no default keys): the
  selected drawings, on the chart's interval, one undo step; nothing when none is selected
  or nothing changes (`App::set_visible_on`, the several-drawings bar's too).
- **Default visibility** (Settings → Drawings): what a drawing placed by hand gets, on the
  interval it's finished on (`drawing_ui::finish`). One for every tool, kept beside their
  default looks (templates kind `drawing`, name `visible_on`; All keeps nothing), so Export
  and import's Templates carry it. The agent's drawings show everywhere, as before.

## Keeping frames light (Dec 2026, after PR #42)
- Renko, Kagi, Line break and Point & figure rebuild from every bar: a tick
  only marks `Chart::rebuild_due`, and `settle` rebuilds once per batch (a
  backlog of 20,000 ticks took ~36 s one by one).
- Built-ins over `jobs::BUILTIN_BARS` bars or more run their whole history
  on the study pool like scripts (`jobs::goes_elsewhere`); one
  `recompute_all` shares one copy of the bars (`Chart::shared`).
- Lists draw only what's in view: the screener (`show_rows`), the
  watchlist (rows 30 px; an off-screen one only takes its room and keeps
  its drop slot) and the agent chat (see `docs/notes/agents.md`).
- The editor and its minimap colour through `editor::highlight_cached`.
- Autosave writes the layout only when its JSON changed
  (`App::saved_layout`: prices and script results bump `Chart::changed`).
- Timings: `jobs::tests::a_backlog_of_ticks_builds_renko_once`,
  `builtins_over_long_histories_run_off_the_ui_thread`, and the ignored
  `long_chat_frame_times` / `long_watchlist_frame_times`.

## Charts in their own windows (Dec 2026)
`windows.rs`. "Open in new window" (chart menu, layout menu) copies the
active chart into a new OS window (egui immediate viewport). Its chart is a
slot after the grid's (`slots[grid_count()..]`, one per `Multi::windows`),
so routing, scripts, alerts and saving need nothing new; grid code uses
`grid_count()`, `each_chart`/`chart_count()` include windows. A press in a
window activates its chart; menus and dialogs show in the viewport they were
opened from (`Multi::overlay_in`; `App::overlays`), and the window's pass
runs `shortcuts` and the drawing bar for its chart. Saved in
`LayoutState::windows` with their outer position and size. Immediate
viewports are drawn in the root's frame: with the main window minimized
(Windows, macOS) they wait. `OPENTERN_STILL=window` opens one.

**Its bars** (27 Dec 2026, the maintainer: "cant they go with it?"): a window opens with
whichever of the chart toolbar and date ranges its desk has, over and under the chart, and
the desk keeps its own. They're `top_bar` and `range_bar` themselves, run on the window's
slot (`App::window_bar`); `Multi::own_bar` says whose is being drawn, so ids are apart
(`bar_id`) and what belongs to the desk is left out: the layout menu, the multi-chart menu
and the button that hides the drawing tools. Its camera pictures its own chart. A
right-click on a bar's empty part, or on the window's chart, takes either off and puts it
back. Kept in `WindowState::bars`; windows saved before have neither. The clock's timezone
is every chart's, there as everywhere.

## Red up, green down (Dec 2026, from pull request #60)
- Settings → Chart, and Chart settings' Symbol tab under Color bars based on
  previous close (`chart_settings.rs::direction_settings`; it sat in General
  until the candle colours' own page took it): green up (default) or red up,
  as in China. `Settings::red_up` (key `red_up`); `App::t()` puts it on the
  theme. Picking one runs `ChartStyle::follow_theme` on the shown look, so its
  colour buttons switch at once and each way keeps its own hand-picked colours;
  nothing changes the colours until a pick (an early version of #94 rewrote
  them every frame, wiping custom colours just by opening the page).
- `Theme::up()`/`down()` are price direction (rising/falling, buy/sell,
  gains/losses); `pos`/`neg` stay status colours (live, errors, delete).
  `Theme::buy()` is the order book's buy mark (accent, or `up` with red up).
- Charts flip like a change of theme: `ChartStyle::follow_theme` keys colours
  by `Theme::look()` (the name, plus " (red up)"), so each way keeps its own
  custom bars and charts saved before stay green up. Volume follows the bars.
  Script, indicator and drawing colours never change.

## Trading sessions and Move to (issue #69, Dec 2026)

**Sessions** (`sessions.rs`): the Calendar's first view (`CalTab::Sessions`,
the default). A 24-hour dial (midnight on top, the chart's time zone) with a
ring per forex session and market picked, bright while open (rings close up
and thin past three so the innermost stays clear of the time; markets'
colours are `market_color`); then a row per forex session and per market
the Calendar follows. One picker: the Calendar's market menu lists the
forex sessions first on the Sessions tab only (settings key `calendar_fx`,
all three until picked; `FxSession::key`), and the label starts "Forex"
there. Each row: flag, hours (a day name when not today),
the time left with a bar, or "in …". Forex sessions are
`opentern_series::builtins::FX_SESSIONS` (local hours, Monday to Friday, so
daylight saving moves them; the Forex Sessions built-in shades the same
table). Markets come from `opentern_core::calendar::state`/`session_times`,
so holidays, early closes and lunch breaks count. Rows are worked out once a
minute (`side.sessions`). "Show in the status bar" (settings key
`session_chips`, off by default) puts a chip per open session beside the
bottom bar's clock (else the next to open; London's forex session and its
exchange share one chip); chips stop while the date ranges would lose their
340 points; a click opens the view. They look like the clock beside them
(a flag and plain text, the hover wash; no fill or outline: the maintainer found
the first version's green pills out of place). Times read like the Calendar's
countdowns ("2 h 37 min"): the catalog skips a bare "{m}m".

**Move to** (the ⋯ menu, `Chart::moves`/`move_study`): the pane above (the
main chart from the first pane), the pane below, a new pane above or below
(not offered when the indicator is alone in its pane). Any placement can sit
in any pane: an overlay in a pane uses that pane's scale; volume
(`Placement::Bottom`) in a pane stands on zero; a pane indicator on the
price chart gets its own full-height scale (`own_study_ymap`), stays off the
price scale's fit and labels. `SavedStudy.pane` carries it; a pane study on
the main chart also saves `main: true` (scripts restored through
`pine_host`/`scripting` apply it with `set_pane`). The menu is an
`egui::Popup` of kind Menu: under a plain `Area` egui's nested menu closed
as the pointer entered it.

## Groups, visual order, instant shortcuts (Dec 2026)
- **Groups** (`chart/groups.rs`): a `Tag { id, name }` on each drawing,
  nothing stored apart (saving, undo, export unchanged). A group's
  drawings always sit together in the list (`tidy`, at its frontmost
  one); an empty group is simply gone. A click on a grouped drawing picks
  the group (`DrawUi::select_with`); Ctrl+click still takes one. The
  several-drawings bar names the group and offers Group/Ungroup.
- **Visual order** = the list's order (first at the back). `reorder` moves
  whole groups among everything, or drawings within their group when only
  some of it is picked. The buttons sit at the top of the eye (Visibility)
  panel, the maintainer's call: order is about what you see.
- **Object tree** (`objects.rs`): Object tree / Data window on a switch
  (`side::ObjTab`, as the Calendar's). Drawings list front to back; groups
  are folders (caret, eye, lock, remove, double-click to rename). Drag and
  drop (`drop_target`): on a folder's middle → into it at its top; between
  a group's drawings → into it; anywhere else → out of groups; a group never
  lands inside another.
- **Instant shortcuts**: a one-point tool's shortcut (`run_shortcut`) sets
  `DrawUi::place_now`; the next pass places it at the pointer, unselected
  (no drawing bar), and the pencil decides whether the tool stays. Off the
  chart, the tool is only picked (`shell.rs` clears the flag).
- **Visibility on intervals** shows only Only {tf} / {tf} and below / {tf} and
  above / All (below since issue #159, by length across units)
  (the maintainer: the per-unit ranges were too much). `Visibility` keeps
  its ranges, so older drawings with custom ranges still work; none of the
  four is lit for them.
- **Tree**: Shift+click picks the range from the anchor (`DrawUi::selected`)
  in the tree's order (`range`); renaming keeps the caret and folder.

## One layout in several workspaces (0.4.1, 25 Dec 2026)
The maintainer: "i want the same layout on two different workspaces cuz i
wanna use the same indicators but on another chart". So **the layout is the
setup, the workspace is what you're looking at** (`looking.rs`):
- Layout: grid, cells, sync, studies, panes, looks, log/percent/invert/ADJ/EXT,
  drawings by symbol. Workspace (`Looking`, saved as `Row::view`): symbols,
  intervals, compared symbols (with their own panes), pane scales (`auto`,
  `lo`, `hi`), scroll and zoom, the active chart, charts in their own windows.
- The layout's JSON still holds whole charts: the symbols it was last saved
  with are what it opens on when picked. A row from before (no `view`) opens on
  them too, and so does an import's layout (`with_layout`).
- Only the shown workspace is live. `share_layout` gives its setup to every
  other `Ws` with the same `layout_id` (this row's, the closed ones, other
  desks'), through `LayoutState::take_setup`: as it's left (`switch_workspace`,
  `park_row`, opening another layout) and on every save. Anything new that
  leaves a layout must call it first.
- A chart only one side has: a new cell is on the taker's own symbol where the
  giver's was on its main one; a cell the giver no longer shows waits, hidden
  (`Multi::dormant`), so nobody's symbol is lost. A compared symbol's pane gets
  another id when an indicator took that one meanwhile.
- `save_other_workspaces` writes each layout once and never the shown one's.
- Autosave off: the unsaved setup is shared as well; leaving asks only when no
  other workspace of the row has the layout (`layout_elsewhere`).
- Duplicate shares the layout (an Untitled one is copied); Make a copy
  separates. Layouts still belong to a desk (`layouts_here`).

## Workspaces own layouts; drawings in layouts (Dec 2026)
The maintainer's call: workspaces are like browser tabs, each with one
named layout open; layouts are one set of charts (`LayoutState`), and
drawings live in the layout (`LayoutState::drawings`, by symbol id), as on
TradingView.
- The row is saved apart (`workspaces::ROWS_KEY`: each workspace's name and
  layout id, and the shown one), whatever Autosave says. `App::layout_id`
  and `layout_name` are the shown workspace's; `Ws::layout_id/name` the
  others'.
- `migrate` (once, while there's no row): a layout saved as a `LayoutSet`
  with several workspaces splits into a layout each (the shown one keeps
  the name; others take their workspace's name or "<name> 2"); the layout
  last open gives the row.
- Drawings: `App::layout_drawings` (the open layout's, by symbol) +
  `drawings_now` (live charts' on top) go into `layout_state`; charts load
  from it. A layout saved before (`drawings: None`) shows the old
  workspace-wide `drawings` table (`legacy_drawings`) until saved. That
  table stays as it was (Export and import still lists it).
- Layout menu: picking a layout opens it here (see above); layouts open
  anywhere can't be deleted from the menu.
- **Untitled** (the maintainer, 12 Dec 2026: a new layout per workspace was
  annoying): blank workspaces and New layout get layout id
  `workspaces::UNTITLED` (0) and `blank_state()` (the app's chart look from
  Settings → Chart, no studies, no drawings). Its charts are kept in the row
  (`Row::state`, rewritten by `autosave` when they change), never as a
  layout; it never asks to save. Save layout / Rename / Make a copy make it
  a layout (`save_as_layout`). New workspaces no longer copy workspace 1's
  look (`follow_first_style` is gone).
- **A new workspace opens on the layout last used** (the maintainer, 26 Dec 2026, issue
  #168; it was always a blank Untitled one before): `new_workspace` → `last_layout`, the
  one shown, else the last one shown on that desk (`Workspaces::last_layout`, set by
  `share_layout` and saved with the row), else the last changed. It starts as picking
  that layout in the menu would: on the symbols, intervals and zoom it has where it's open,
  unsaved changes too. Open in new workspace and an alert's chart go the same way, on
  their symbol. Still blank: a desk with no saved layout, one without charts, and
  `add_blank_workspace`. New layout in the menu turns the new one into a blank chart.
- The menu's OPEN LAYOUT shows whenever there's a saved layout other than the open one.
- Autosave off (`layouts::AUTOSAVE`): Open/New on a layout with changes
  asks first (`Modal::SaveChanges`). `layout_unsaved` needs a difference
  from both the saved copy and `layout_clean` (the state just after opening
  or saving), compared without `view` and panes' `scale.hi/lo` (an
  auto-scaled pane moves those every tick: that made the prompt flaky). Other workspaces keep their unsaved state in memory;
  closing the app drops it (no prompt there yet).


## Arrow keys in lists and menus (issue #106, Dec 2026)

`listnav.rs` gives one list at a time the keyboard. A list takes it as it
opens (drawn after a frame without it), and when the list that had it
closes the next one drawn takes it; a press inside a list takes it too, a
press elsewhere gives it back. Esc stays the app's (lists taking it broke
Esc backing out of the overview's charts). Nothing while a text field has the
cursor, a menu is open or a dialog is up (`listnav::block`, set each
frame). A list calls `List::begin` (before its rows: the keys act on last
frame's rows), `row`/`row_named` per row (rows drawn only in view: `order`
+ `scroll_rows`), then `end`; its `Claim` asks for letters, ← →, F2,
Delete, Ctrl+Z or the clipboard. The cursor's row is lit with the hover
wash, no outline (the maintainer: "just keep the highlight"), and the
pointer moving over a row moves the cursor there. Lists that pick a chart
(watchlist, screener, indices) move on the arrows and open on Enter (the
maintainer's call; an earlier take opened the row once the cursor rested).
Keys a list claims never reach `App::shortcuts` (`listnav::claims`), so
Delete in the watchlist doesn't delete a drawing.

Wired: the watchlist (Delete, Ctrl+Z), screener, indices list and an
index's / Compare table, Strategy Report trades (the chart moves to the
trade's middle bar, on click too), alerts and their history and the
agent's Chats (Enter opens), the Object tree (arrows select), and the
editor's explorer (all of it; its old `tree_focus` is gone). Menus need
nothing: every `widgets::menu_*` row goes through `listnav::menu_row`, one
highlight for pointer and keys, Enter clicks it.

## Footprint charts (Dec 2026)
`SeriesKind::Footprint`, drawn by `chart/footprint.rs`; `crates/app/src/footprint.rs` asks for
the bars on screen (one worker per chart and row size). Rows are sized to the scale in round
numbers of ticks, with room before they change (`plan`); Chart settings → Symbol fixes
them. Picking it zooms in (`Chart::zoom_for_kind`), bars go up to 260 points wide and the
right margin shrinks to half a bar. Text outside the 70% value area is dimmer. Bars under 40
points wide, or without a footprint, are candles; the legend says why (`print_note`).
Demo mode makes rows up from the bar.

## Desks (0.4.0, Dec 2026)

The outermost level, the maintainer's idea: desk > workspaces > layouts. Code in
`crates/app/src/desk/`.

- **TernDesk** (id 0, `MAIN`) has everything. It can be renamed, never deleted, and
  nothing comes off it (its copy can change freely). Its docks and charts move like tiles:
  the arrangement is in `Desk::plan` (none = the usual one), while what's open and how big
  stays in `layout.tab`/`layout.widget` and `panel_h`/`panel_w`/`widget_w`/`widget_h`.
  Its `Desk::tree` is always none, and `App::desk_tree()` none means "the main desk".
  Every other desk has a tree (`tree.rs`, `Node`): splits, stacks of panels, and bars (the
  chart toolbar, drawing tools, date ranges). `Node::sound` puts right whatever a file
  could hold. `App::arrangement()` is the tree on screen for either kind.
- **Hidden drawing tools** (`desk/pen.rs`, 23 Dec 2026) take no room, and leave a
  button in the charts' bottom left corner on every kind of desk: resting on it opens all
  the tools over the chart, a click docks them again. (A 14 pt strip with a caret looked
  cheap; a 44 pt card with the tool in hand was too big.) It's 26 pt, looks like the
  legend's button, always has the drawing tools' pencil, and takes 0.3 s to open: it goes
  the chart's whole height, and in the tiles' 0.24 s it flashed (0.42 was slow). The pencil
  turns into the fold button's picture (`dock.rs` `pencil_to_sidebar`): both are one outline
  and one line across it, so their corners move while the whole turns upright. Stills `tools-away` and
  `tools-away:open`. What's left where they were is the gap or margin that belongs there
  without them (`tree::gaps`), and it comes as they go. (They used to keep a gap of their
  own, on top of the desk's margin when a card stood above or below them: the chart started
  5 pt further in than that card.) The button that hides them is at their end on every desk.
- **Every button that hides a side of something is `desk::fold_button`** (the panels', the
  drawing tools', the Editor's explorer), its picture showing the side and filled while open.
- **What's in a gliding tile** (`dock.rs` `Drawn::body`) has its full size from the start
  only while the panel opens; one that's open already follows its edges both ways. (Growing,
  a chart was laid out at its new width at once, and jumped when a panel beside it closed.)
- **A glide's frames are cheap and even** (27 Dec 2026, the sidebar felt choppy). Two causes:
  the curve covered a third of the way in the first frames, and everything with text beside
  the panel was wrapped again at each new width (23–32 ms a frame for a long note).
  `motion::ease_glide` starts gently, and `motion::Pace` counts at most 1/30 s per frame, so
  a slow frame holds the glide up instead of skipping part of it; turned round half way it
  goes on from where it is. While its tile glides a panel finds how much wider or taller it
  will be in `Desks::settled`: **anything that wraps text or lays out many rows is laid out
  once for that size**, then only moved (`editor/live.rs` `Kept` and `Column`, `claude/mod.rs`
  `Heights`). A note also wraps only the lines in sight until it's still, and keeps the words
  at its top where they are; the last two widths are kept, so there and back costs nothing.
  Kept text goes when egui makes its fonts anew (`theme::fonts_made`). No disk or database
  read per frame (`App::list_files`). Tests in `desk/glide_tests.rs` count the layouts;
  `glide_frame_times` there measures (its command is above it). Stills `desk:closing` and
  `desk:opening` stop one part way.
- **Docks** (`dock.rs`): a stack's tabs. Beside the charts (upright) they're a strip of
  icons at the right edge; below, they're names, then icons when short of room. A click on the
  tab in front folds the panel to its icons (`Node::Stack::away`), one on any icon opens
  it, and a double-click fills the window, folded or not; a custom
  desk's stacks do the same. The last open panel can't fold. **The fold button** is on a
  panel on its own (its first row leaves `desks.corner` free for it) and, since 27 Dec 2026
  (the maintainer; until then no tabs had it), at the right end of a row of tabs that folds
  down or up: the bottom panel's, a dock moved below or above, and such a stack on a custom
  desk (`App::row_side`). One click folds it at its own height or from the whole window; the
  row stays with the button in the same place (`fold_end`), which opens it on its last tab at
  its own height. Tabs at the sides, and the desk's main panel, don't have it.
- **The toolbar and the date ranges are in the charts' card on every desk** (the
  maintainer, 23 Dec 2026 for a desk of one's own: they can't fold anyway, and tabs under a
  toolbar that's only the chart's made no sense; 28 Dec for TernDesk): tabs, toolbar, chart,
  date ranges in one card, a hairline between them, and with another tab in front the bars
  go. `Node::gathered` puts them there however the tree came (every change and load goes
  through it, a TernDesk plan saved with rows of their own too); `tree::chart_tile` lays
  them out as one (`Tile::bars`, `Shown::Inside`). The toolbar's empty part moves the chart.
  On TernDesk both always stay, and Settings and the overview have the toolbar over them.
  (Until 28 Dec they were rows of the window there: with a dock moved beside the charts its
  card started higher than theirs. Lowering that card was turned down for this. Putting the
  toolbar in the title row was tried and disliked too.)
- **Cards at a desk's edge share that edge**, whatever stands where and with the bars on or
  off, and the top row starts level with the docks' icons. It's `lay_fit`'s job alone; the
  tests `cards_share_the_desks_edges` and `the_toolbar_moves_no_card` (`tree.rs`) go
  through every arrangement of the charts, the tools, a side panel and the tabs.
- **The drawing tools stay a strip of their own** and go to any side, by the handle at
  their end or by the tools themselves (a click still picks one); the right-click menu
  takes them off the desk.
- **Saved** under the setting `desks`; each desk's workspaces under `workspaces:<id>`
  (TernDesk's is still `workspaces`). A layout belongs to the desk in whose `layouts` it
  is, else to TernDesk. In an export layouts go by name, as their ids change
  (`core/src/transfer.rs` → `apply_desks`).
  Names repeat across desks, so a layout is looked up by name only among `layouts_here`, and
  deleting goes through `App::delete_layout`: not while a workspace on any desk has it open
  (`layout_open_on`, desks not shown yet too). Ids are used again after a delete, so it also
  lets go of the id everywhere: closed workspaces reopen as Untitled (issue #169).
- **The builder** (`build.rs`) works on a copy of the tree; Enter saves, Esc drops it.
  Middle of a panel or its tabs = another tab, near an edge = beside it. The charts bring
  the toolbar and date ranges with them; either can be taken off.
- **The chart toolbar and date ranges need the charts** (the maintainer, 27 Dec 2026):
  `Node::takes` is the one rule, and `Node::gathered` takes them out of any tree without
  charts, so taking the charts off takes them too and an old file opens without them.
  Charts behind a tab or folded count; a chart only in its own window doesn't. Adding one
  without charts changes nothing and says so (`App::bar_needs_charts`); the agent's
  `desk_add` and `desk_new` say it in their answer. The drawing tools bring the charts instead.
- **A panel that isn't on the desk** still opens when something asks for it (a shortcut,
  an alert, the agent): as a drawer over the desk, resizable, with "Add to desk".
- **The chart over a desk without one** (`glance.rs`, the maintainer, 23 Dec 2026): Run
  brings it up, on the side away from the Editor, and so does Charts in the Panels menu. (A button that
  opened it in a workspace of its own was tried and taken out the same day.)
- **A click that means "show me this on the chart"** (24 Dec 2026) goes through
  `open_on_chart` (heatmap tiles, Screener rows, index members, Open chart) or
  `show_chart` (alerts, trades, an added indicator): the chart comes up over a desk
  without one, or out from behind a tab, a fold, a panel that fills the window, Settings
  or the overview. A symbol or interval picked from a list or typed goes through
  `pick_symbol`/`show_picked`, which leave the desk alone while Order flow, Paper trading,
  the report, the Lab or Seasonality is there to see it on. `open_symbol_synced` alone
  only loads it: for the agent, sync, and an index picked in the Indices tab.
- **Run on** (`reach.rs`, `editor/run_on.rs`): `open_charts` lists every desk's charts by
  `Chart::key`; a desk not visited yet is read into `Desks::parked` for it. A script sent
  to one waits in `Desks::to_run` until that chart is polled (`sync_scripts`), at once if
  it's on screen. Run keeps to the picked chart until Opentern closes.
- **Workspaces are independent** (`work.rs`): each holds the Editor's files and
  `Panels` (what's open, in front or folded, and what each panel shows: market,
  Screener setup, watchlist, tabs). The agent's chat is the window's instead
  (`docs/notes/agents.md` → Desks). **State a panel shows and the user picks goes in
  `Panels`**, or two workspaces mirror each other. A new one starts as a copy of the
  panels in sight. A file is open once, whoever shows it: those only other workspaces have
  wait in `Editor::aside` with their unsaved changes, and everything that asks about
  unsaved files covers them.
- **The blank desk's drawing** is `wall.rs`: outlines in font units (skrifa rounds at
  size 1.0), no handles or boxes (they looked selected). The logo and the name are drawn,
  hatched and washed in the pen's colour, and the board's grid hangs on them; solid letters
  and the app's icon looked pasted on (23 Dec 2026). No bird and no candles on the board:
  both turned down.
- **Windows** (`window.rs`): `App` holds one desk at a time. The others wait in `Live`
  and are swapped in (`with_desk`) to draw or work. **Anything that must reach every
  chart uses `App::each_desk`, `all_charts` or `desk::charts`**, not `self.chart` and
  `self.slots`. A desk is on screen once at most. `with_front` runs the agent on the
  window last clicked.
- egui's temp data with a fixed id is shared by all windows: salt it with the viewport
  (`motion::key`) when each window needs its own.
- eframe takes screenshots of the main window only; snapshots in the others read the
  pixels back (`snapshot::Read`).
- **The icon by a desk's name** shows its own panels up to `GLYPH_MOST` (4), then four
  even blocks.
- **One timezone for every chart** (the maintainer, 25 Dec 2026): `App::timezone`, set with
  `App::set_timezone` from the clock under the chart, Chart settings and Settings → Chart.
  A saved chart, layout or template with another takes it when drawn (`follow_timezone`).
- **Switching themes crossfades** (`crossfade.rs`, `theme::Step`): the last frame is copied
  on the graphics card (OpenGL) and faded out over the new theme. Mixing the two themes'
  colours, the old way, flickered: many colours are cached or picked by dark/light. It's
  still the fallback without OpenGL (Windows on wgpu, tests).
- While the main window is minimized, the others stand still where the system says so
  (Windows, macOS), like charts in their own windows.
