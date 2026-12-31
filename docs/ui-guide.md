# How Opentern looks: a guide for contributors

Read this before you change anything on screen. Opentern has one look, and a
pull request that brings its own (egui's stock widgets, new colours, a box
styled differently) gets a commit on top to match. Each rule below comes from
a real fix we made after merging.

**The feel:** clean, calm, modern, subtle. The accent colour is used
sparingly. Less is more: no text that isn't needed.

## 1. Use our widgets, never egui's stock ones

Everything is in `crates/app/src/widgets.rs` (imported as `w`). egui's
`ui.checkbox`, `ComboBox`, `Button`, `selectable_value`, `Slider` and plain
`TextEdit` don't match and will be swapped.

| You need | Use |
|---|---|
| A checkbox / radio | `w::checkbox`, `w::radio` |
| A dropdown | `w::combo(id).selected_text(..).show_ui(..)` with `w::option_value` rows |
| A button with text | `w::primary`, `w::secondary`, or `w::button(ui, Kind::…, enabled, icon, label)` |
| An icon button (toolbars, close ×) | `w::tool_button` (or `w::tool_button_look` on your own response) |
| A top-bar button for a view that stays open until it's clicked again (the Overview, the heatmap) | `w::bar_toggle`: keeps its hover wash while on, so it reads as selected and as the way out |
| Icon buttons at the right end of the top bar and the window buttons above them | `w::bar_square` (30 wide, `SQUARE_GAP` apart), so they stand in columns, Settings over the right rail; a plain `bar_button` sizes to its glyph and drifts a few points |
| A text field / multi-line field | `w::field`, `w::area` |
| A number with ↑/↓ steps | `w::number` |
| A search box | `w::search_field` |
| Either/or choice, dialog tabs | `w::segmented` |
| An icon button that changes state where it is (pause/play, sound on/off) | `w::live_button` (gives way when pressed, the icon turns into the other) |
| A date | a field plus `w::date_picker` beside it (see `dialogs::time_input`) |
| A menu | `w::menu_item`, `w::menu_rule`, `w::menu_heading`, `w::menu_danger` |
| Something on its way | `w::spinner(ui, size, colour)` (`w::paint_spinner` in a place already made): 11–14 beside text in `t.text3`, 32 in an empty panel. Never `egui::Spinner`, which redraws the whole app at full speed |
| Nothing to show yet | `w::empty_state(ui, t, icon, title)` (an icon and a title only) |
| Something that opens and folds | `w::unfold(ui, id, open, \|ui\| ..)`; for rows in a list `w::drawer(ui, id, open)` … `.end(ui)`; its caret `w::caret` |
| A button that hides a panel at a side or along the bottom | `desk::fold_button(ui, t, id, centre, side, open, tip)`, never a sidebar icon from the font |
| A row of choices or buttons that may lack room | `w::segmented_within` and `w::folded` (become a dropdown), `w::button_in(ui, slim, ..)` (only its icon, the name on hover) |

## 2. Forms and dialogs

- A dialog uses `dialogs::frame` (title, close ×) and lives in `Modal`.
- A row is `dialogs::form_row`: the label in a 170 px column, the control after it.
  Every row lines up with that column, including rows with several controls.
- Group headings are `dialogs::section`; a hairline between parts is `w::form_rule`.
- Labels are `theme::regular(13.0)` in `t.text2`; never mix in another font or size.
- Make fields wide enough for their longest value (a date, `09:30`, a price), and
  check it in the window's smallest size.

## 3. Surfaces

- **Floating bars and prompts on the chart** (the drawing toolbar, Bar Replay's
  "Click a bar to start from it", a placement prompt): `t.popup()` fill,
  `t.edge()` 1 px edge, 12 px corners, `ui.visuals().popup_shadow`, 5 px padding,
  32 px buttons, sitting 12 px above the pane's bottom. See `chart/replay.rs::controls`.
- **Popups and menus**: `egui::Popup::menu(&response)` with our menu rows.
- **Right-click** opens the menu of what a click there would take (`drawmenu.rs`). When that
  covers something else with a menu of its own (a filled box over the chart), the last row leads there.
- **Panels** are cards on a desk (`desk/`): any of them can stand anywhere, wide or
  narrow, so a first row wraps or drops labels instead of running out of the card, and
  leaves `desks.corner` free at its right for the fold button it has on its own. A
  row of tabs below (or above) the rest ends in the fold button too, open and folded. No
  maximize or close button, and no fold button on tabs at the sides. On any tabs a click
  on the one in front folds the panel, a double-click fills the window.
- **Cards line up:** those in a desk's top row start level, with the docks' icons too, and
  cards above one another at an edge share it. A bar that belongs to one panel goes inside
  its card, a hairline between them (the chart's toolbar and date ranges), never in a row
  of its own that pushes some cards and not others.
- **Nothing overlaps or is cut off in a small tile** (down to 236×130): choices become a
  dropdown, buttons their icons, long names end in "…". The tests
  `nothing_overlaps_in_small_tiles*` (`desk/tests.rs`) check every panel at five sizes, in
  English, German and Russian. Only a wide table may scroll sideways.
- **One motion:** whatever opens, folds or makes room moves with `motion::glide` (0.24 s,
  as tiles do), and what's below follows it without a jump.
- **A change in %** in a table is a `widgets::change_pill` (a soft pill, an arrow, no
  sign) and a small price chart a `widgets::trend`. The price is semibold, the other
  numbers quiet, headings short ("1W", the full name on hover), rows 36 high with a
  hairline between them and the symbol's logo first.
- **Tags on the price or time scale**: `chart::paint::scale_tag`, like the
  last-price tag.

## 4. Colour

Use the theme (`Theme`, usually `t`), never hard-coded colours, so all themes and
light/dark work.

- Text: `t.text` (main), `t.text2` (labels, secondary), `t.text3` (quiet hints,
  inactive, dimmed days).
- Accent `t.accent` sparingly: the one thing that's on or selected. Fills under
  something selected: `t.accent_soft()` with `t.accent_ink()` on top.
- Buttons with a fill (`w::button`) shift their fill and border under the pointer; no ring around them (removed Dec 2026: it read as a glow and was clipped at panel edges).
- Hover: `t.hover_wash()`. Edges: `t.edge()` / `t.border`.
- Rising/falling, buy/sell, gains/losses: `t.up()` / `t.down()`, which follow
  Up/down colours (Settings → Chart, and Chart settings' Symbol tab; red up flips
  them). Never `t.pos`/`t.neg` for price direction.
- Status (live, errors, delete) and warnings: `t.pos`, `t.neg`, `t.warn`. Errors are plain words in
  `t.warn` or `t.text2`, never a red stack trace.
- A notification about something wrong *right now* (the proxy is down) is
  `App::notify_alert`: red-tinted card that stays until put away or cleared by
  its key. Everything else is `App::notify` (a few seconds, accent colours).

## 5. Icons mean one thing each

Icons are Phosphor (`crate::icons::ph`). Keep their meanings:

| Meaning | Icon |
|---|---|
| Alerts (anything about a price alert) | `ph::ALARM` |
| Run, Play, Resume | `ph::PLAY` through our widgets or `w::paint_icon`, which draw it with soft corners (`w::play_shape`); never the font's sharp triangle |
| Notifications | `ph::BELL_SIMPLE` |
| Can't reach the internet or a source (proxy down, market data failed) | `ph::CLOUD_SLASH` |
| A tooltip / more info next to a control | `ph::INFO` in `t.text3` |
| Replay all charts together | `ph::LINK`, lit while on |
| An earlier state to look at or go back to (alert history, Past versions) | `ph::CLOCK_COUNTER_CLOCKWISE` |
| Something the agent did (a version it replaced) | `ph::ROBOT` in `t.text3` |
| Pick a date | `ph::CALENDAR_BLANK` (via `w::date_picker`) |
| Close | `ph::X` |
| Delete | `ph::TRASH` |
| Empty something and keep it (Clear list) | `ph::BROOM` |
| A turn of the agent's was interrupted | A small soft square, drawn like the composer's Stop (`claude/cut.rs`), not an icon |
| A message steered the agent | `ph::ARROW_BEND_UP_RIGHT` |

If you need a meaning that isn't here, look for where the app already shows it
(`grep -rn "ph::" crates/app/src`) before picking a new icon.

## 5a. Tooltips

Always `.tip(..)` (`tip.rs`), never egui's `on_hover_text`: a small raised card that points
at what it's about. `tip::keys` adds a shortcut as keys, `titled` a heading, `row` a name
and its value; a script's or a file's own text goes through `plain`. In a vertical rail use
`tip_beside`. Something painted by hand uses `tip::at`. A test fails on the old calls.

## 6. Words

- Short, plain and friendly. No captions explaining a control, no headings over
  a single list, no sub-lines under empty states, no "…" on menu items.
  Explanations go in tooltips if anywhere.
- Every text is translated: `tr("…")`, `trf!("…{x}")`, and the catalogs updated
  (`UPDATE_POT=1 cargo test -p opentern the_template`, then fill in the `.po`
  files). See `docs/notes/i18n.md`. A `tr` call after a file's `#[cfg(test)]`
  module isn't picked up.
- Dates and times: seconds only when they aren't zero.

## 7. Layout gotchas

- The window's minimum is 1000×640; check everything there.
- Never `ui.separator()` or a `right_to_left` layout directly in a dialog's body
  (they take all the height). Use fixed sizes.
- A chart overlay that takes clicks must step aside for drawings, alert tags,
  paper orders and Bar Replay (see how `chart/ui.rs` combines `*_used` flags).
- Bars, candles and columns go through `paint::BarPx`: whole pixels, a gap of
  at least a pixel, the wick centred. Sizes rounded only in points look fine
  at 2× and come apart at 125% and 150% (issue #53). A filled mesh with a
  sloped edge and no line over it fades that edge over a pixel, as
  `paint::band_quad` does; a bare mesh stair-steps.

## 8. Check it before you send it

Run it with demo data and a throwaway folder, and look at it in a dark and a
light theme:

```bash
cargo run --profile fast -- --demo --data-dir /tmp/opentern-test
```

`OPENTERN_STILL` opens a state for a screenshot (a dialog, a menu, a sample
drawing; the list is under "Dev loop" in `AGENTS.md`). If your change adds a
state that's hard to reach, add a still for it.

## Mistakes we've fixed after merging

| Pull request | What we changed |
|---|---|
| — | An icon that jumped to another on a click (an alert's pause) → `w::live_button` |
| — | A date field in a popup with no edge, its hint cut short → `t.border` round it, the full width |
| #21 | A question mark for tooltips → `ph::INFO` in `t.text3` |
| #21 | Inline input rows out of the label column, in another font → `form_row`'s column and font |
| #21 | Session and date fields too narrow ("09:3", "2026-11-(") → wider fields; a calendar beside the date |
| #23 | A bell for price alerts → `ph::ALARM` (the bell means notifications) |
| #27 | A plain 6 px box for a chart prompt → the floating-bar surface Bar Replay uses |
| #27 | Times shown with ":00" seconds → seconds only when not zero |
| #64 | Names made with `nt!` drawn as they are (English in every language) → `tr(name)` where they're drawn; `audit_untranslated` doesn't open menus, so check dropdowns by hand |
| #65 | A unit after a number field in `t.text2` → `t.text3`, as the Screener's "bars" |
| — | A long script name ran under its "Strategy" label (Indicators) → names stop before the label (`elide_to`), whole on hover |
| — | Unticked checkboxes invisible in a menu (their edge matched the surface) → a `t.text3` edge in menus |
| — | A caret pointing down on a button whose menu opens upwards (Chart settings' Template) → `ph::CARET_UP` |
| — | egui's `menu_button` for a nested menu (row out of line with the others, the menu as wide as the screen and opening on its far side) → `widgets::submenu` |
| #105 | A hover wash on a word inside a line of text (the legend's interval) reaching the "·" beside it → room for the wash in the gaps around it (`TITLE_GAP`, `TITLE_WASH_X`), a few points clear of its neighbours |
| #106 | An accent outline round the row under a list's keyboard cursor → the row lit with the hover wash, as the pointer lights it (`listnav`) |
| #106 | A list that needed a click before its arrow keys worked, and rows that opened as the cursor passed → a list takes the keys as it opens; arrows move, Enter opens |
| — | A row filled at rest (the open chat), and a second wash with other corners over it → no fill but under the pointer, in one shape: whoever draws a row's fill draws its hover too (`listnav::State::marked`), never `listnav::highlight` over a card |
| #109 | A checkbox beside a 0–100% slider for the same thing → the slider alone (0% is off) |
| #109 | A tooltip on a labelled slider, covering the row under it → no tooltip; sliders show the pointing hand |
| #115 | Icons a pixel above the text beside them, Chinese and Japanese a pixel below it → fallback fonts on the interface font's baseline (`theme::baseline_shift`), icons unhinted |
| — | A click that opens a chart doing nothing to see on a desk without charts (Overview tiles) → `open_on_chart` or `show_chart`, never `open_symbol_synced` alone |
| — | Heatmap tiles in light themes all the same loud mid-tone, 0.8% as strong as 14% → pale to deep in even steps of lightness (`overview::light_fill`), text by `overview::ink`; bars and bubbles alone on the page use `fill_alone` |
| — | Sessions beside the bottom bar's clock as outlined, tinted pills → plain text like the clock, with the bar's hover wash |
| #127 | A settings page of loose rows under small caps titles, with "Beta" pills and a test's result on its own line → a section title per group, its rows on a card (Data providers); a result beside its button |
