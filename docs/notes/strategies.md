# Notes: strategies, Strategy Report, paper trading, quant tools

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## Phase 7 (done): strategies, Strategy Report, paper trading
- Pine `strategy.*` (`natives/strategy.rs`) drives `opentern_engine::Broker`; a Pine MA
  cross equals the same logic driven straight at the broker, trade for trade. Broker:
  trailing stops, OCA cancel/reduce, exit `qty_percent` of the entered size,
  `allow_entry_in`, running max drawdown/run-up, and **pyramiding fixed to TradingView's
  rule** (0 and 1 = one entry). `docs/metrics.md` records the fill model.
- With `calc_on_order_fills`, Pine resumes the simulated OHLC path after
  each fill group. Fills at one tick are grouped, and a reversal's two
  legs are one group: the script never sees the flat position between them
  (TradingView, the shared_tick oracle). The ordinary closing calculation
  runs after the path's callbacks; fills it makes at the close don't run
  the script again (seen on the next bar). Orders carried into a bar fill
  before its open tick, so an order sent from their fill callback fills on
  the open tick; later callback orders wait for the next tick.
  Rollback keeps the broker and `varip`
  state, and each bar commits history and equity once. An object made during the bar
  keeps its ordinary fields through a rollback, and a `varip` set only on
  a rolled-back execution still goes into its history. TradingView's
  results for the cases in `crates/pine/tests/oracles/order_fills/` (its
  README has what's matched and what isn't) are held by
  `crates/pine/tests/oracles.rs`.
  Cost: the committed state is saved only on a bar that can run more than
  once (a fill on the path).
  The saved frame leaves out the histories (they change only at commit), heap
  objects are `Arc`s copied on write, and a rollback puts back only the places
  marked changed. Recalculations reuse places free when the bar began; before
  that the object table grew every bar (a label strategy took 23 s on 20,000
  bars).
- **Live bars keep the broker between updates** (PR #18, Nov 2026). Each
  update of the forming bar used to restart the broker from the last
  closed bar while `varip` carried on, so an order sent on one update
  vanished on the next and never filled. Now `Study::carry_bar` →
  `Broker::resume_fill_bar` carries pending orders, lots and fills
  forward when the strategy has `calc_on_every_tick` or
  `calc_on_order_fills`. The latter runs the script after intrabar fills
  even with `calc_on_every_tick` off. Ordinary calculations on a forming
  bar require `calc_on_every_tick`; without it the forming bar shows no
  plots (until a fill callback runs) and places no orders. Confirmation
  (`Instance::update_with_last(.., false)`, from `last_bar_forming`) runs
  the ordinary close calculation for all strategies, once: the next bar
  keeps that state (`Instance::last_closed`). With neither setting, TradingView
  runs the script on a live bar only at its close, so every update still
  starts from the last closed bar
  (and the live bar ends up as history has it; `hunt` checks that). The
  update's path is only
  what's new since the last one: a new high, a new low, the new close.
  We only see bar snapshots, not ticks, so a dip between two updates
  that sets no new low doesn't fill. Tests:
  `crates/pine/tests/pending_across_updates.rs` (incl. a live bar
  filling like the same bar run as history).
- `app/src/strategy.rs`: strategy runs are rebuilt only when `data_version`, `changed` or
  a Python result (`ScriptRun::out_seq`) changes; Python strategies replay their
  `intents` through a broker. Strategy Report tab: Overview (KPI cards, compact on short
  panels; the equity chart), Performance, Trades
  analysis, Risk/performance ratios, List of trades (virtualised rows, Export → CSV in
  `<workspace>/exports/`), Properties. Short tab names under 980 px.
- The Overview's equity chart (`app/src/equity.rs`, Nov 2026, from PR #9 redone):
  `Curves` per run (P&L, buy & hold from the first bar's open as the report's
  figure, drawdown from the bar-close peak as Max equity drawdown, the worst
  drawdown's peak/low/recovery, trades by exit bar). The legend toggles each line;
  Regular (P&L from 0) / Percent, and Log (`ln(capital + P&L)`, or of 100% + %;
  off while equity reaches zero). Drag to zoom, wheel zooms, horizontal scroll pans,
  double-click or the magnifier shows all (`equity::View`, in `Strategies`, for the
  app's run, reset for another strategy). While zoomed a row gives the range's net
  profit, Max equity drawdown and trades closed in it. A click scrolls the price
  chart to that bar (`App::show_bar`). The worst drawdown, peak to recovery, is a
  deeper shade of the drawdown colour in its strip. The tooltip lists the lines, the worst
  drawdown when inside it, and up to three trades that closed on the bar. Colours
  are in Strategy settings, the same for every strategy (`report_colors`).
  **All bars / First trade** (the contributor's point on PR #9: a strategy that
  trades late leaves most of the plot empty). All bars is the default (the
  maintainer, 30 Nov 2026: the report's span, TradingView's method): from the
  first bar, Buy & hold from its open, agreeing with the report's figure.
  First trade starts at the bar before the first fill (`Curves::start`, so the
  line sets off from 0), zoom/pan stay after it (`View::floor`), and Buy & hold
  restarts there (`Curves::hold_first`) so the two compare over that stretch.
  The last pick is saved in `report_start` (`all` or `first`; unset = all).
  The report's numbers always use the whole span.
- Chart: `Chart::marks` (execution arrows, dashed entry→exit links, and the open position's
  average price) and `Chart::paper` (paper position solid, orders dashed, with tags).
  Entry arrows follow the new side, and closing fills are magenta in either direction.
  A reversal shows one entry arrow for the total transacted quantity. The broker keeps
  both fills and records their relationship on the opening fill.
  Strategy settings → Style saves **Trades on chart**, **Signal labels**, **Quantity**,
  **Trade links** and **Position average price** per script (issue #68; the last two hide
  the dashed entry → exit lines and the open position's average-price line). Labels show the order's comment or ID and the signed quantity on separate
  rows when zoom allows. The style controls affect execution marks.
- Paper trading: `opentern_engine::paper::Account` (market/limit/stop/stop-limit/
  trailing, brackets as OCO, netting, commission), fed by the chart's last bar or quotes
  (paper symbols are added to the quote subscription), saved as JSON under the settings
  key `paper_account`. Tab: ticket, summary, Positions/Orders/History, Reset account.
  **Since Oct 2026:** several accounts (settings key `paper_accounts` = every
  account + which is in use; the old key migrates); every account's orders keep
  working; the account menu switches, makes, deletes, and opens Account
  settings (`dialogs/paper_account.rs`: name, starting capital, currency,
  commission %, slippage %, leverage; also used by New account;
  `Account::set_initial` keeps realised P&L; `reset` keeps settings; still
  `paper-account`). The engine (`paper.rs` module doc): slippage on market/
  stop/trailing fills; buying power = (equity − margin) × leverage, orders
  past it refused (triggered ones cancelled with a note in
  `Account::notices`, which the app shows; an order that flips a position
  is checked like any opening, issue #52); a trailing stop's brackets are
  checked against where it triggers from the price now (`best` is set
  first; the ticket's defaults use the same point); margin call below
  `MAINTENANCE` (50%) of margin in use. Account currency: positions carry
  their symbol's currency (`App::currency_of`, else `expr::guess_currency`);
  `feed_rates` puts `FX:<CCY><ACCT>` quotes into `Account::fx` (stablecoins
  = USD); P&L converts at fill time; no rate = order refused. The currency
  is locked once an account has traded. Agent: `paper_trading`
  create_account / account_settings / switch_account / reset_account /
  delete_account. Chart trading:
  `PaperLine::order` tags are drag handles (`Action::PaperMove` →
  `Account::modify`), the × beside a tag cancels it or closes the position.
  A position's take profit and stop loss tags add the P&L they'd close at
  (`PaperLine::exit`, for the order's quantity up to the position's; before fees, in the
  symbol's currency, like the position's tag), in the theme's gain and loss colours.
  Still: `paper-lines`.
- **Paper orders keep market hours** (Dec 2026, `app/src/paper/hours.rs`; the backtester's
  broker is separate and unchanged).
  - **One rule, no setting: regular hours only.** Before, a US stock's order filled on
    pre-market prices if some chart of it happened to have EXT on, else at the last close.
    TradingView's paper trading keeps market and stop orders to the regular session too, and
    fills only limit orders outside it, with "Outside RTH" ticked.
  - **One door:** everything that places or closes goes through `App::paper_place` /
    `paper_flatten`, everything that fills through `feed_paper`; all three ask
    `App::paper_price` which price is good for what (`When::Now`, `Closing`, `Waits`). Never call
    `Account::place` from the app directly.
  - **Hours** are `calendar::stretch` (the unbroken trading a moment is in). A formula or index
    needs all its legs open. All-crypto symbols skip all of this.
  - **A price must be from after the open.** `Event::Quote` carries `traded`, the earliest its
    price can have traded (the open of the source's newest daily bar, or the trade's own time);
    a chart's price goes by its last bar (flat bars without volume don't count: some sources
    start one on yesterday's price). Where neither tells (after a lunch break, a futures
    evening), the first price that differs from the last one before the open counts
    (`hours::Seen`), for late futures only once the delay has passed since the open.
  - **After the close**, for a minute plus the source's delay, the last prices still fill
    orders placed before the close (`Account::on_closing_price`), not later ones.
  - **Engine:** the app marks a symbol with `Account::wait`. A waiting market order is an
    ordinary `Kind::Market` in `orders`, so nothing changed in what's saved. A waiting close
    keeps the position's bracket until it fills. A margin call closes what trades and leaves
    the rest a waiting close. Buying power is checked when placed and again when filled.
  - Opentern closed over the open: the order fills at the first good price once it runs again
    in market hours, not at the missed opening price.
  - Not covered: Yahoo's own tickers without a listed exchange (`YAHOO:BMW.DE`) count as open
    on weekdays, as everywhere (`Market::Other`).
  - Still: `paper-waits` (add `tab:paper`). Tests set the time with `Paper::clock`.
- **TradingView parity fixes (21 Oct 2026, the maintainer saw different numbers):**
  the report used to include signals from close-only strategies on the *forming*
  bar. Pine execution now uses the current bar phase, and `strategy::closed_broker`
  uses the resulting broker for Strategy Report, chart marks and Strategy Lab.
  Cash/%-of-equity orders are sized when
  placed at that bar's close and floored to `Props::min_qty` (`min_qty_for`:
  1 for stocks/funds/indices/futures, fractional for crypto/forex, unverified);
  v6 margin (default 100, v5 0; `pine_version` goes into the props) refuses
  unaffordable entries (the new side of a reversal opens at what it can pay
  for); sizing and the margin check use equity net of the open entries'
  commission. With TradingView's margin rules an SMA-cross reversal strategy
  on BTCUSDT 1D matched all 218 trades to the cent (19 Dec 2026). Margin calls
  and reversals short of margin follow Strategy settings → Margin calls
  (Maintenance by default, Strict = TradingView's), and net profit counts closed
  trades only (`docs/metrics.md` → Where we differ); v6
  `strategy.exit` takes the nearer of `limit`/`profit`, `stop`/`loss`. The
  manual's margin example is a test. Then, from the maintainer's own report
  (BTCUSDT 1D, matched to the cent): %-of-equity sizing leaves room for the
  entry commission; crypto rounds to the exchange's lot step (`Symbol::min_qty`,
  Binance `LOT_SIZE`, sent as `Event::Lot` when a chart opens; Pine
  `syminfo.mincontract`); max drawdown runs from closed-trade equity peaks to a
  trade's worst point incl. entry commission, % of the peak. Details in
  `docs/metrics.md`. TradingView's legend shows a strategy's values at the
  last *closed* bar (it doesn't run on the forming one); ours show the forming
  bar's, so legend numbers differ slightly while a bar is open.
- **Gotcha:** bottom-panel tab bodies render in `ui.new_child` with a clip rect; content
  taller than the panel used to grow it and push the tab strip under the range bar.
- **Order flow** (the depth-of-market panel, rebuilt 29 Nov 2026; renamed
  30 Nov from "Depth of market", since DOM is one of its tabs).
  Design agreed with the maintainer: minimal and calm, three tabs on one feed,
  extra columns off until turned on in ⚙. Mockups that were approved:
  scratchpad only (not in the repo); the compact 320 px DOM is the target.
  - **Data** (`data/src/book/`): `Feed::start(sym, demo, price, wake)` runs a
    thread per open panel; `Feed::snapshot()` → `Snapshot` (top 2000 levels
    per side, one `Slice` per second of book changes and trades for 300 s,
    traded totals since `since`, `heard`, `status`, `resyncs`, `sides`).
    Publishes ≤15/s; every message goes into the numbers. One reader thread
    per websocket into one channel (two sockets for Binance perps: depth on
    `/public`, aggTrade on `/market`; reading them in turn lagged trades).
    `venues.rs` has each exchange's documented sync rule (top of file);
    gaps/bad checksums → `Flow::Resync` → reconnect. Verified live
    (`order_books_stay_in_sync`, 60 s, 8 venues, 0 resyncs; `sides` = trades
    whose aggressor fits the book: Binance 99%, Bybit 99%, Kraken 100%,
    OKX 98%, Binance perp 86%, Hyperliquid 91%, Coinbase ~66–79% because its
    trades come in 250 ms batches). Coinbase Advanced Trade `side` is the
    MAKER's: checked trade-by-trade against the Exchange feed
    (`coinbase_sides_compared`, 452/452 same). OKX's checksum is now always 0
    (retired): skipped when 0, `seqId`/`prevSeqId` still checked; OKX also
    moved to port 443 (notice: 8443 retiring), candles too. Hyperliquid sends
    only ~20 levels whole each block (`State::refresh`). Demo: a made-up book
    that waits for the chart's price (`Feed::hint`) and follows it.
    `book::tests::probe` (ignored) dumps any websocket's first messages.
  - **UI** (`app/src/dom/`): `view.rs` is pure (grouping: bids round down,
    asks up; trades by aggressor side; `ladder`, `levels`, `amount` never
    shows a nonzero as 0). `mod.rs`: tab strip + status dot + ⚙; Book
    (Price | Amount | Total), Delta (window 5s–5m, Price | Bids | Asks |
    Traded, summary line), DOM (Bids | Sold | Price | Bought | Asks, + Total /
    B−S / in-cell Change via ⚙ when wide enough). The DOM ladder is fixed
    price slots (`dom_anchor`), auto-centre only when the pointer is off it.
    **Trade** toggle (off at launch, marked PAPER): click a bid = buy, ask =
    sell, limit below/stop above the chart's last price (paper engine's
    truth); press and release must hit the same cell, the ladder not moved
    in the last 400 ms, the book live (fresh < 5 s). Order tags with ×
    cancel; AVG dashed line; footer only with a position/orders. Settings in
    the store key `dom_settings`. The feed stops 3 s after the panel closes
    (`dom_tick`). Still: `dom:book|delta|dom|trade` (`trade` also places
    sample paper orders in the throwaway workspace and fakes a hover).
  - **Narrow panels** (checked by eye at 220/260/320, dark and light, English,
    German, Russian): a control row wider than the panel widens everything
    under it past the edge (egui grows the parent), so every row is measured
    first. Menus use `MENU_PAD` and size to their label (`menu_width`); the
    DOM row puts the menus on a second line when Trade + both don't fit, and
    drops the centre button first; Delta's window buttons tighten
    (`widgets::segmented_within`); its summary goes name-over-value in thirds;
    tabs tighten; column names end in "…"; the footer's buttons drop to a
    second line (`footer_fits`, which the ladder also uses to size the rows).
    Sold/Bought show from 280 px inside (a 320 px panel).
  - **Centring:** the ladders centre between the best bid and ask
    (`centre_row`), not on the last trade (`focus_row`, which is still the
    marked row): a thin book's spread can be wider than half the ladder
    (Coinbase BTC-USDT, ~$30), and centring on a trade at the bid hid every
    ask (reported as "Coinbase looks broken"). The book itself was right:
    `coinbase_book_matches_rest` (live, ignored) checks it against
    Coinbase's REST book every 20 s.
  - **OKX perpetuals** have a book (Dec 2026): contracts × the
    instrument's `ctVal` (`venues::Okx::swap`).
  - **Bitfinex and Gemini** (Dec 2026; rules at the top of `venues.rs`):
    Bitfinex's top 250 levels with its CRC32 checksum (numbers as
    JavaScript writes them, `js_number`), aggressor from the trade amount's
    sign; Gemini's whole book, no sequence or checksum, so a crossed book
    restarts it. 60 s live: 0 resyncs; trades that fit the book: Bitfinex
    all, Gemini ~76%.
  - The agent reads it with `order_flow` (`docs/notes/agents.md`).

- **Bar magnifier** (`use_bar_magnifier`, issue #51, Dec 2026; or Properties →
  Bar magnifier): finished historical bars fill along the chart symbol's
  lower-timeframe bars inside them, each one open → nearer extreme → other →
  close (`Broker::intrabar_path`, `open_bar_on`, `begin_fill_bar_on`; the
  fill-on-every-order path takes any number of vertices). The lower timeframe
  is TradingView's table (`magnifier_tf`: 1W+ → 1D, 3D → 4h, 1D → 1h, 4h →
  30m, 1h → 10m, 30 → 5, 15 → 2, 10 → 1, 5 → 30S, 1 → 10S, 30S → 5S; none
  below). The runtime asks for it as a `request.security` feed of
  `syminfo.tickerid` (`G::magnified`); until it's in, and for any bar it
  doesn't cover end to end, the usual guess (TradingView does the same).
  Feeds below the chart's timeframe may be 200,000 bars (TradingView's cap;
  `feeds::bars_needed`), and `Request::Fetch` takes up to 200,000 base bars
  (`FETCH_MAX_BASE`; refreshes fetch only the newest). Not on the forming
  bar, a script on a timeframe of its own, or a Heikin Ashi chart unless it
  fills on real prices. Sub-minute timeframes come only where a provider has
  them (Binance's 1s); elsewhere 1-minute charts keep the guess.

## The report's dates (issue #184, Dec 2026)
`chart/range.rs`; the button in `strategy.rs` (`dates_button`), the calendar in `goto.rs`.
- **One range per strategy on the chart** (`StudyView::range`, `SavedStudy::range`: `"3m"`,
  `"1y"`, `"5y"`, `"all"`, `"2025-01-01..2025-12-31"`), saved in the layout. `None` is Chart's candles
  and runs exactly as before. A range this version can't read is Chart's candles. Presets don't hold it.
- **Enforced in one place, `Broker::span`** (ms, end left out), for every language; hosts only pass on
  `About::trade`. Before it: flat, orders dropped. After it: frozen, a trade still open stays open,
  valued at the last candle inside. An order placed on a candle before the start never fills inside.
  A script's own dates apply as well. `Broker::window` is the bars inside; the report, equity curve,
  buy and hold and the Lab count only those.
- **Loading** (`App::poll_ranges`): older pages the way going to a date gets them (`goto::page`: its
  timeouts, 500,000 candles, its messages), the view left alone, plus 500 candles before the
  first day to warm up (more with `max_bars_back`). The strategy doesn't run until they're in (`waits`); the
  report from before stays. Stopped, failed or too little: it runs on what's there, and the button
  shows the dates used (a notification only when they were just picked). A source that failed is asked
  again after 1, 2, 4 and 8 minutes: prices coming in don't mean its history does.
- 3 months, 1 year and 5 years have no end, only a start that moves once a day, so live candles
  cause no reruns. Days are in the chart's date zone (`date_zone`).
- **Alerts:** a range up to today goes on as before. Once picked dates are over, the strategy's own
  `alert()` calls are quiet (`StudySpec::until`, so with Opentern closed too); alerts on its plots go on.
- **Replay** keeps the range: nothing after its moment counts.
- **Strategy Lab:** the same range, with the warm-up before each run; walk-forward's windows are cut
  from the range; the portfolio loads it for every symbol (All: back to the chart's first candle),
  so "Bars per symbol" is only there without one.

## Phase 12 (done): quant tools
- **Strategy Lab** bottom tab (`app/src/lab.rs`) on the strategy picked in the
  Strategy Report: **Optimize** (tick inputs, from/to/by; maximize net profit, PF,
  Sharpe, Sortino, % profitable, smallest DD, profit÷DD or CAGR; every combination
  up to 50,000, Random, or Bayesian (8 runs between fits on any computer, so results
  don't depend on its cores); a fewest-trades floor; list or heatmap; double-
  click a row or click a cell to put those inputs on the chart), **Walk-forward**
  (rolling or anchored in-sample/out-of-sample windows, stitched OOS equity,
  efficiency = OOS profit per bar ÷ IS profit per bar: from equity on both sides, warmed up, and in
  returns when orders are sized by equity; formulas and measurements in `docs/metrics.md` → Strategy Lab),
  **Monte Carlo** (shuffle or
  bootstrap the closed trades, their returns when sized by equity; percentiles, chance of loss/ruin, fan chart),
  **Portfolio** (the strategy on a watchlist or preset, capital split equally,
  combined equity on the union of bar times, per-symbol table; correlation matrix in
  the JSON). CSV and JSON export to `<workspace>/exports/`. Runs go to a `lab`
  thread that fans out on rayon, with progress and Stop.
- Reruns use the chart study's own factory (`Instance::with_factory` +
  `strategy::broker_of`), so Python strategies (out of process) can't be rerun:
  the tab says so. Portfolio recompiles per symbol (`syminfo.*`) via `lab::Build`,
  and refuses a strategy that reads another indicator. What a script reads besides its
  symbol's bars (other symbols, other intervals, longer bars from before the first) is
  loaded (`run_portfolio`, `PortSeries`, Dec 2026): a first run says what that is, each
  series is fetched once, and 16 symbols at a time run again with theirs, which are let go
  after. A symbol fails only when something its script can't do without didn't load; the
  bar magnifier's smaller bars aren't loaded. Runs get what the chart lends the study
  (`Lent`: linked lines, a Heikin Ashi chart's real bars), so they match the report (0.3.30).
  Walk-forward runs get up to 500 bars from before their window to warm up on (`lab::walk`,
  `About::trade` from the window's first bar on), and an OOS run starts with its IS part; a position
  carried over counts on OOS bars. A script that acts only on the chart's first bar (`bar_index == 0`)
  trades in no window but the first. Settings saved under the `lab` key.
- **Strategy settings** dialog (Report header → "Strategy settings"): capital,
  order size and type, pyramiding, commission, slippage, margin, fill on close.
  Saved per script file as overrides (`strategy_props:<file>`), applied with
  `opentern_pine::Script::with_props` (Pine) or merged into a Python strategy's
  props; Reset returns to the script's values. `Props::to_json`/`diff_json`.
- Stills: `OPENTERN_STILL=script:x.pine,lab:optimize|heatmap|walk|monte|portfolio`
  ticks the first two inputs and runs once bars arrive.
- Is Efficiency still fair? `cargo test -p opentern-engine fair` (seconds), and
  `efficiency_table -- --ignored --nocapture` for the whole table (4 minutes).
- Ranges are never listed (`Range::count`, `value`): one may have 10^15 values. The heatmap
  has 200 columns and rows at most, several values to a cell past that.
- Measured (demo, 1h, ~1,000 bars): 165-run grid of an MA cross in 0.1 s; 45
  walk-forward windows × 165 runs in 0.6 s.
