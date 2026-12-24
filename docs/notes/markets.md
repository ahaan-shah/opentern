# Notes: Overview, custom indices, Seasonality

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## Overview (0.2.7, Nov 2026; called Market overview until 0.4.0)
- **Top-bar button** (`ph::PRESENTATION_CHART`, left of the grid button; `Alt M`;
  `Arrangement::overview`, saved). Open, it takes the chart area *and* the
  bottom panel's place (no drawing toolbar, range bar or bottom panel); the
  side panel and rail stay. Settings still wins over it. The chart controls
  in the top bar are disabled meanwhile; symbol search stays, and
  `open_symbol_synced` (any symbol pick: search, watchlist, a tile) closes it.
- **Data** (`opentern_data::overview`, `Request::Overview` → `Event::Overview`,
  one thread per request): US = S&P 500 (bundled `assets/overview/sp500.csv`
  with an Exchange column, refreshed weekly from the PDDL dataset on jsDelivr;
  the live file has no exchange, so it comes from the bundled one or the
  screener), India = NIFTY 500 (bundled NSE file, refreshed weekly). Prices,
  1D and history: Yahoo spark (20 a request, 4 threads, range 2y so 1Y
  always reaches back). **1D is from the previous session's close, like
  the watchlist.** **Spark's `fulldayPrice`/`fulldayChangePercent` include
  pre-market and after-hours trades** (checked 12 Nov 2026 against the
  1-minute pre-market bars; that's why it once read NVDA +3.91% for a
  181.60 → 186.64 day). US tiles use the daily bars' last close (the
  regular session; before the open the latest bar is yesterday's, and
  mixing the two gave NVDA −6.18% for a +2.87% day); the extended price
  goes in `Member::ext` (`yahoo::Ext`, only while
  `calendar::us_extended` says pre-market or after hours) for the hover
  card and the header's ☀/☾ chip. For
  Indian stocks it *is* used: it matched NSE's own figures for all NIFTY 50
  stocks and counts sessions Yahoo's bars skip (see "Special sessions"). **Caps:
  US from Yahoo's `largest_market_cap` predefined screener** (no crumb; ~10
  pages reach every member but about 9 small ones, which go to batch quotes);
  **India from v7 batch quotes** (needs the crumb session fundamentals use).
  Caps are kept as share counts in `<cache>/overview/shares-*.json` (refreshed
  daily), so caps follow the price when Yahoo refuses later. Under half with
  caps → `Sizing::Equal` (the legend's tooltip says so); the rest get the
  smallest known cap. Crypto: Binance's 24h tickers, USDT pairs with
  volume (filtered: stablecoins, wrapped/staked, leveraged UP/DOWN;
  `excluded`), the 150 most traded, sized by 24h volume (`Sizing::Volume`;
  no market-cap source); categories from the `CATEGORIES` table, else
  "Other". Every period comes from Binance like the charts: 1D from the
  UTC day's open (`ticker/tradingDay`, 100 a request; the watchlist's daily
  change), the rest from daily klines (kept an hour) to the live price.
- **Yahoo's crumb endpoint answered 429 for a while on 8 Nov 2026** (then
  worked again). Don't try to get around a limit; the design above keeps
  working without the crumb for US and with kept share counts for India.
- Periods (`changes`): 1W = close at or before 7 days ago, 1M/3M/1Y by
  calendar months, YTD vs the last close of the previous year (UTC); too
  little history = NaN (grey tile). Colour scale per period (±3% 1D … ±30%).
  Tile colours (`fill`): a small move is a shade of the full colour, never
  mixed with grey (the maintainer: dull ones "look ugly"). Dark themes go
  from a dark shade up to `vivid`, which keeps teals and olives reading as
  green. Light ones (`light_fill`, picked from mockups on 24 Dec 2026) go
  from pale to deep in even steps of OKLCH lightness, so 0.8% can't look
  like 14%; `ink` writes on them (white on deep tiles, a very dark shade of
  the tile on pale ones) and letter discs take the tile's colour, so only
  real logos bring in others. Bars and bubbles alone on the page start a
  third of the way up (`fill_alone`). Tests: `heatmap_tiles_are_never_dull`,
  `light_tiles_spread_evenly`.
- UI (`app/src/overview.rs`): sectors squarified by total size, then members
  (reuses `indices::squarify`); `plan` keeps the map filling the view as
  before; sectors too small there for their name (the maintainer: don't
  change the layout) move to a strip below it, scrolled to (floating
  scrollbar; no ScrollArea when all fit); sector titles zoom (`Overview::sector`), Esc
  unzooms then closes; tile labels by size (logo + ticker + %, ticker + %,
  one line for wide-short, logo only); hover card on the Tooltip layer;
  refresh every 3 min while open, 30 s after a failure; in between,
  while the market trades (US incl. extended hours, crypto always),
  `Request::OverviewPrices` every 30 s (`overview::prices`: 5-day spark
  for stocks, Binance trading-day tickers for coins, keyed by
  `Member::key`; `Board::reprice` keeps each period's base). A coin gets
  a key only if Binance answered for its pair (one unknown pair fails a
  whole batch). `Overview::drawn`
  records tile/sector/button rects for tests. Market and period saved under
  settings key `overview`. The legend's tooltip names the source. Stills: `overview[:market[:period[:sector]]]`,
  `overview-hover:<ticker>`.
- **Large numbers** (Settings → General): per market, millions/billions or
  lakhs/crores (`format::Numbers`, settings key `number_style`, a global
  read by `format::big`/`compact_for`; Indian stocks default to crores).
  Used for overview caps and every volume (legend, data window, measure,
  screener, volume scales). Not in Export and import (no preferences item).
- Agent tool `market_overview` (open/close/get; `claude/markets.rs`,
  `Wait::Overview`). Tests: `drive::tests::market_overview_…`,
  `control::drive_tests::the_agent_reads_and_opens_the_market_overview`,
  data unit tests, and `live::overview_boards` (ignored, real services).

## Charts for markets and indices (Dec 2026)
- `analysis.rs`: one module draws every chart from a `Set` (items biggest
  first, an optional `bench` the items belong to, `parts` when they add up
  to it). Callers build and cache the set on their own version, keep a
  `ChartState` (Valuation's measure, Performance lines toggled in its
  legend) and get a clicked item's key back. Charts: Performance (lines
  rebased at the period's base close; bench dashed; legend toggles, the
  bench and the 8 biggest on by default; hover readout; click a line to
  open it), Leaders and laggards (bars slide to their new rank; the
  bench's change dashed), Returns by period (the period buttons pick the
  sort column), Rotation (RRG from weekly closes: RS = 100·item/bench,
  RS-Ratio = 100·RS/SMA10, RS-Momentum = 100·Ratio/SMA5, six-week tails;
  bench = the items' average in Compare; names skip where they'd
  overlap), Correlation (daily changes over the period, the 20 biggest),
  Valuation (any non-return `Metric`, axes kept to the middle 90%,
  medians dashed) and Contribution (each one's change × its weight at the
  period's start; past 17, the 8 biggest each way plus "N others").
  Performance needs 1W and Correlation 1M: shorter periods are dimmed in
  `analysis::periods`. Every chart eases in; tooltips on the picker's rows
  say what each one shows.
- **Overview:** the market is a dropdown; the treemap button (the
  heatmap) and the chart picker sit before the periods; the chart is saved
  in the `overview` setting (`chart`). By sector, or a zoomed sector's
  stocks (`market_set`: sectors and the market are `analysis::basket`s of
  their members' lines, each day weighted by what each member was worth the
  day before, so with caps it's the total cap's move). `Member::history`
  keeps ~13 months of daily closes (`Arc`, as boards are cloned per frame).
  No Valuation (no fundamentals for 500 stocks). The top-bar button is
  `ph::PRESENTATION_CHART` now.
- **Indices:** `View::Chart(Chart)` beside Table and Map; the header has a
  Table button and the picker (Map is a choice in it). The index page
  compares members (bench = the index); Compare compares indices (no
  Contribution). Charts hide the KPI tiles to give the chart the height.
  Sets cached on `Indices::version` (`index_set`, `compare_set`).
- **Measured as the heatmap measures:** every line is (Unix seconds,
  value), and a period's base is the last close at or before now minus
  the period, to the second (`analysis::base_time`, as
  `overview::changes`): a US bar stamped at the 14:30 UTC open is still
  "after" a month ago at 11:45 UTC, so by-day bases were a day off (MMM
  read −1.54% for +7.86%). Sector and market lines are per period
  (`Item::lines`), built from the members `weighted` counts for it; a
  member without a close on a day counts as unchanged (so a basket is the
  holdings' worth exactly); `with_now` doesn't add the last close again
  as a new day before the open; Contribution uses `Item::start` (what
  the counted members were worth at the start). Checked live 4 Dec 2026
  (`overview::tests::live_market_charts_add_up`, ignored): every stock's
  line, every sector's and the market's equal the heatmap's numbers for
  every period (one NSE 1D differs: Yahoo's own day change, see Special
  sessions); the US board's market moved −1.69% 1M / +7.61% YTD against
  the S&P 500's −2.15% / +8.19%, NIFTY 500's +4.44% / +0.50% against
  +5.70% / +0.82% (full cap at price, the indices float).
- **All:** a scrolling page of cards: Performance across the top, the
  rest in rows that share the width (up to 3 a row, at least 360 px each),
  cards 280–380 px tall (two rows to a screen when there's room) so every
  chart is whole and readable. While cards draw, `preview` is on: a short
  legend (the lines drawn, as many as fit), Ranking and Returns keep the
  top and bottom that fit, Correlation the 10 biggest, Contribution 5 a
  side, Rotation and Valuation fewer names, no pickers; hover cards stay;
  a click on a card opens its chart (`Out::Chart`). A card notes the
  period it shows when not the one picked (Rotation: Weekly). Still
  `analysis-scroll:<px>` starts it scrolled.
- **Readability for many items:** Rotation draws tails for the 12 biggest
  (6 on a card) and a dot for the rest; each axis reaches just past the
  farthest head (tails held at the edge); names try four spots around a
  dot, clear of other names, dots and the corners' names. Valuation's
  bubbles shrink with crowding and its names do the same dance. Correlation
  is green (together) to red (opposite), not the accent.
- **Index charts measure as the Indices table does** (`Set::from_last`:
  back from each line's latest close, `price_measures`), the overview's as
  its heatmap does (from now). Contribution's total is the bench's own
  move; a gap the members don't explain (a rebalance in the period) is its
  own grey "Rebalances" bar. Checked live (`control::drive_tests::
  live_index_charts_match_the_table`, ignored): every member's and index's
  1D/1M/3M/6M/1Y equals the table's to 1e-6, in Compare too; Contribution
  adds up exactly for unrebalanced indices.
- Compare and the index page share `Indices::view`; Compare shows the
  table while Contribution is picked (`App::compare_view`), without
  changing it. The period buttons (`analysis::periods`) put the picked one
  on `accent_soft`, everywhere periods show (overview, Indices map,
  charts). Hovering a hidden name in Performance's legend draws its line.
- Still: `analysis:<all|performance|ranking|returns|rotation|correlation|valuation|contribution|map>`
  sets every picker. Test: `control::drive_tests::every_chart_draws_hovers_and_clicks`.

## Seasonality, custom indices, agent accounts (30 Oct 2026, for 0.2.3)
- **Seasonality** bottom tab (`seasonal.rs`): the active chart's monthly
  returns (`opentern_series::profile::monthly_returns`: month close vs the
  month before's, the first month from its open; Year vs last year's
  close), newest year first, a two-handled year slider (middle grip drags
  the window; default the last 6 years), "Rises and falls" per column
  under an Average row. Columns never get narrower than their numbers
  (fewer decimals first, then a sideways scroll). Chart view (toggle top
  left, as TradingView's): a line per year from daily bars
  (`profile::seasonality`, fetched only once the view opens), dashed
  average, tags on the right pushed apart, hover line + readout. Monthly
  bars via `Request::Fetch` 1M, seqs from `seasonal::SEQ_BASE` (1 << 45);
  monthly and daily replies are told apart by their own seqs. Fonts lack
  ▲/▼: the triangles are drawn. Still: `season-chart`.
- **Custom indices** (`indices.rs`, bottom tab "Indices"; **v2, still to
  iterate with the maintainer before release**). Method = NSE's except
  caps (module doc): free-float market cap (Yahoo `floatShares`; all
  shares when a stock has no float figure; also full cap or equal), base
  1000 on the first common day, **segments**: weights hold from a time on,
  and a rebalance (1 April / 1 October when the app sees the date pass, any
  member or weighting edit, or "Rebalance now") starts a new segment
  scaled so the level at the close before is kept (the divisor). Each
  segment keeps the closes it was set at (`anchors`) and rescales its
  units when a split shows up as a changed past price. The hub charts
  segments (`expr::set_customs(id → [(from, formula)])`,
  `ExprProvider::from_segments`; live bars stream the current segment's
  legs only); custom ids are never cached. Old saves (one set of
  `units`) migrate to a first segment. A member that only failed to load
  isn't delisted: it's asked for again after 60 s and a new index waits for
  it; one that's really gone (404) is left out and the index worked out
  again without it. Not done: caps (the maintainer
  left them out), NSE's IWF banding, historical float (past segments use
  the float known when they were made).
- Board: tiles for the index's own numbers (one row when names fit, else
  7 or 5 a row), then a table in the Screener's look (0.4.0: logos, weight
  with a mini bar, price in semibold, 1D as a pill, moves in green or red,
  every other number plain and bright; the index itself is the header, its history beside the price: no row of its own) or
  a treemap (coloured by score: P/E and EV/EBITDA rank lower-better,
  loss-makers worst). **No boxes or washes behind the numbers** (the
  maintainer, 24 Dec 2026: "too cluttery and in my face"; "keep it minimal,
  yet so easy to glance"). **Compare** (top of the list once
  there are two indices): every index's own numbers side by side, table
  or map (tiles by members' total market cap). Index P/E = Σcap/Σearnings,
  EV/EBITDA = ΣEV/ΣEBITDA, margins revenue-weighted. `clean`: Yahoo's 0
  for missing margins (banks) and EV/EBITDA outside (0, 200], |P/E| > 1000
  become "—". Members' data: daily bars (1500, seqs from 1 << 46) and
  `Request::Fundamentals` (Yahoo `quoteSummary` + cookie/crumb, one at a
  time; demo makes numbers up). Settings key `custom_indices`. Stills:
  `index-map`, `index-edit`, `index-chart`, `index-compare`.
- **An index's icon** (0.4.0, `marks.rs`): `IndexDef::mark`, an icon or an
  emoji and a colour, picked in the editor (Icon / Emoji popup, search, the
  colour row, a custom colour inline: only one egui popup can be open).
  Without one, words in its name choose (`BY_NAME`; else a stack).
  `Logos::marks` draws it wherever a symbol's logo is drawn. The agent:
  `icon` and `color` on `custom_index`. Still: `menu:index-icon`.
- A maximized bottom panel takes the chart's and range bar's place. Settings
  hides it while open (`covered` in `shell.rs`, as the overview does; the
  layout isn't touched, so closing Settings brings it back).
- **Map of every index** (0.2.12): the treemap button beside + in the
  Indices list (`Indices::map`) shows all indices on the market
  overview's heatmap (`App::heat_map_scrolled` with a `MapSpec`: the
  overview passes its own state, the indices theirs). An index = a
  sector, sized by `Board::total_cap` (equal when one is missing),
  members by weight; the sector label shows the index's own change
  (`MapSpec::sector_change`, from `index_series`), hover cards show the
  weight. `Indices::map_board` builds it, cached on `version`. Period and
  zoom aren't saved. Still: `index-overview`.
- **Narrow panes:** the Indices tab lays out with fixed rects (header
  child, body child). A `horizontal` header wider than the pane grows
  the ui's rect, and everything after it is laid out past the panel's
  edge (that's what overlapped when the window was tiled below its
  1000 px minimum).
- Indices list: a search square beside Compare (`Indices::search`, filters
  cards by name or ticker; Esc closes); the map button is a toggle (Compare
  isn't cleared under it). Watchlists: a search button in the header
  (`watchlist_search`, temp state `("watchlist","search")`) lists matching
  lists by name in place of the circles and rows.
- **Custom indices, still open:** colour against the index's value
  instead of by rank (kept rank for now); caps if ever wanted.
- Formula lexer accepts `&` in tickers (`NSE:M&M`).
