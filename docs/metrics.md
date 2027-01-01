# Strategy Report metrics

How `crates/engine/src/report.rs` computes each TradingView metric. "Verify" marks
formulas written from memory or a reasonable reading of TradingView's help that still
need checking against a TradingView Strategy Report export. Money is in the account
currency; percentages of initial capital unless stated.

## Fill model (broker.rs)
- The strategy runs once per **closed** bar (TradingView's default, no
  `calc_on_every_tick`). While the chart's last bar is still forming, the report uses
  the state after the last closed bar; orders placed there fill on the forming bar
  (`strategy::closed_broker`).
- Orders placed on a bar's close fill on the **next bar's open** (market), or at the
  same close with `process_orders_on_close` / `immediately`.
- Stops and limits fill along the intrabar path: open → the nearer of high/low → the
  other → close. A gap through the level fills at the open.
  Orders fill in the order price reaches them, and an entry's exits see only the
  prices after it filled: the same walk with and without `calc_on_order_fills`
  (`Broker::open_bar_on`, since 0.3.30; before, exits placed with a stop or limit entry
  could fill at a price from before it).
- Entries in the opposite direction reverse the position; `pyramiding` is the most
  same-direction entries (0 and 1 both mean one, as TradingView's manual says); exits
  close FIFO, whichever entry they name, unless `close_entries_rule = "ANY"`; limits
  fill without slippage, a stop-limit's only once its stop has traded; `strategy.order` nets against the position. An entry or order that triggers
  but is turned away by pyramiding is used up.
- `strategy.exit` with both `limit` and `profit` (or `stop` and `loss`): Pine v6 uses
  the level price reaches first, v5 the absolute one (v6 migration guide).
- `strategy.exit`: `qty_percent` is of the size entered (two 50% exits close the whole
  position); an explicit `qty` wins. Targets, stops and trailing stops share the
  intrabar path; when several trigger in one segment, the one nearest the segment start
  fills first. A trailing stop activates `trail_points` ticks into profit (or at
  `trail_price`) and then trails the best price by `trail_offset` ticks — verify.
  It's one position's (`Broker::run_of`): the next one starts afresh, also when it opens
  as the last one closes or at the open after.
- OCA groups: `strategy.oca.cancel` cancels the group's other orders when one fills;
  `reduce` lowers their quantity by the filled amount.
- `strategy.risk.allow_entry_in`: an entry the other way closes the position instead.
  The other `strategy.risk.*` rules close everything and stop new orders (for the
  day, or for good) once broken; broken by the closing side of a reversal, the new side
  doesn't open, in the bar and at its close.
- Strict margin turns a reversal away only for what it would really open: nothing under
  `allow_entry_in`, and at most `strategy.risk.max_position_size`.
- Slippage: ticks × mintick against market and stop fills. Commission per fill:
  percent of notional, cash per contract, or cash per order.
- Qty: fixed, cash / price, or percent of equity, **worked out when the order is
  placed, at that bar's close**, and rounded down to `min_qty`: the symbol's lot step
  (Binance's `LOT_SIZE` step, e.g. BTCUSDT 0.00001 — what TradingView uses), else 1 for
  stocks, funds, indices and futures and fractional for other crypto and forex.
  Percent of equity leaves room for the entry commission: qty × price + commission =
  equity × % (percent commission: equity × % ÷ (price × (1 + c%))). Verified to the cent
  against a TradingView report (BINANCE:BTCUSDT 1D, 2017–2026, 40 trades, 100% equity,
  0.1% commission, orders on close). Cash sizing and the per-contract/per-order commission
  forms are unverified. This matches
  the Pine manual's margin example: 300% of 1,000,000 at a 4.396 close = 682,438 shares,
  filled at 4.43 (a test reproduces it).
- Margin (`margin_long`/`margin_short`; default 100 in v6, 0 in v5 — v6 migration
  guide): an entry whose margin and commission (qty × price × margin% + its
  commission) exceed the available funds (equity − margin of the open position)
  isn't opened. **Margin calls** are checked along the intrabar path, after the
  orders price passed on the way. Strategy settings → Margin calls picks how
  (`Props::margin_calls`, saved with the strategy's overrides; not a Pine argument):
  - **Maintenance** (default): once equity is below the maintenance margin (half
    the margin in use, as in paper trading), enough is sold to cover the full
    margin again, at the price where equity crossed that line (equity and margin
    both move with the price, so it's found exactly; at the open on a gap). The
    new side of a reversal opens at what the account can pay for (the old side's
    exit commission can leave a full-size reversal a hair short), and an entry's
    own commission counts toward what it needs.
  - **Strict** (TradingView's): when funds go negative,
    `TRUNCATE(funds / margin% / price)` × 4 is liquidated at that price; a
    reversal whose margin is covered opens at full size and is trimmed (the exit's
    commission can leave it short); one whose margin isn't covered (sized at the
    signal's close, filled at a higher open) doesn't fill, and the position stays
    (BTCUSDT 1D, no commission, 27 Apr 2018); only the margin counts. The
    manual's example (111,052 shares at 3.9) is a test.

Orders sized by % of equity, and the margin check, use equity net of the open
trades' entry commission (TradingView's way: that commission is already paid).

### Where we differ from TradingView (on purpose)
Checked against TradingView's report on 19 Dec 2026 (BINANCE:BTCUSDT 1D, an SMA
20/50 cross, long and short at 100% of equity, 0.1% commission). With TradingView's
rules every trade matched to the cent; these are the rules where ours are sounder,
so the same strategy reads differently here:

| | TradingView | Opentern |
|---|---|---|
| A reversal a hair short of margin | opens full size, then margin-calls the shortfall at once (an extra trade and commission each time) | Maintenance: opens at what the account can pay for (Strict: as TradingView) |
| Margin calls | as soon as equity is below the full margin, selling 4× the shortfall at a bar's high/low; at 100% margin every commission calls (144 on that strategy) | Maintenance: below half the margin, selling enough to cover the full margin, where equity crossed the line (1 on that strategy); Strict: as TradingView (144). `strategy.margin_liquidation_price` is the price where the picked rule calls |
| Close-to-close run-up and drawdown | "Growth and decline": closed-trade equity per trade, periods of one trade left out (see Run-ups and drawdowns) | the bar-close equity curve, open trades included |
| Sharpe, Sortino | returns of closed trades only, each in the month it closes; short runs go by the day (seen at 12 and 60 days; months at 303) | the bar-close equity curve, open trades included, always by the month: the risk is real while a trade is open, and a long trade's return belongs to the months it was earned in |
| Net profit, commission | count the open trade's entry commission but not its profit | closed trades only (on that strategy with Strict: 55,052.24 to TradingView's 54,990.62, the open trade's 61.62 entry commission) |

## Performance
| Metric | Formula |
|---|---|
| Net profit | Σ closed trade P&L after commission |
| Gross profit / loss | Σ positive / |Σ negative| trade P&L |
| Profit factor | gross profit / gross loss |
| Commission paid | Σ entry and exit commission of closed trades |
| Expected payoff (avg trade) | net profit / closed trades |
| Open P&L | open position marked at the last close |
| Buy & hold P&L | initial capital × (last close / first trade's entry price − 1), no costs, as TradingView (the first bar's open with no trades). With dates picked: from the open of their first candle, traded or not |
| Strategy outperformance | net profit − buy & hold P&L |
| Sharpe | (mean monthly return − risk-free rate / 12) / σ(monthly returns), population σ |
| Sortino | (mean monthly return − risk-free rate / 12) / downside deviation vs the risk-free rate |

Monthly returns (Sharpe, Sortino; the Strategy Lab's portfolio too) are of the bar-close
equity curve, by calendar month in UTC. The first month runs from the initial capital,
each later one from the end of the month before. The first and last month count even when
the run covers only part of them, and a month out of the market counts as 0%. At least two
months are needed. The risk-free rate is the script's `risk_free_rate`, 2% a year unless given.
Nothing is annualised.

**With dates picked** (the report's dates button), every figure on this page is of the candles
inside them alone: they start on the first one with the full initial capital, and "the last close" and
"the last bar" are the last one inside. A trade open there stays open. The candles before only
warm up the indicators.

## Strategy Lab

**Walk-forward.** Each window's in-sample part starts with the initial capital; its best inputs then run on
through the out-of-sample part, so an open position is carried over. Both parts count alike:

| Number | Formula |
|---|---|
| In-sample P&L | equity at the part's last close − initial capital |
| Out-of-sample P&L (window) | the change of the stitched curve over the part |
| The same in percent (`in_pct`, `out_pct`) | orders sized by % of equity: change in equity ÷ equity as the part began. Fixed size or cash: ÷ initial capital. The table shows these with % of equity |
| Stitched curve | fixed or cash: the initial capital plus every out-of-sample bar's change in equity. % of equity: times every bar's equity ÷ the bar before's, one account from start to end. At zero it stays there |
| Efficiency | (Σ out-of-sample gain ÷ Σ its bars) ÷ (Σ in-sample gain ÷ Σ its bars). The gain is `in_pct`/`out_pct`; with % of equity ln(1 + it), growth per bar, at most 99% lost a part. "—" when in-sample made nothing |
| Profitable windows | windows with a gain out-of-sample ÷ windows with inputs; a last one under half as long as the others isn't counted |
| Max drawdown | of the stitched curve, from the equity before the part's first bar |

- Warm-up: up to 500 bars before the window (more with `max_bars_back`), as many as there are, none traded
  on (`Broker::span`). A window at the chart's first bar has none: every anchored one, and the first
  rolling one. Left as it is: it adds 4 to 9 points to an anchored Efficiency (below), and cutting those
  bars from the in-sample would leave the table, the optimizer and the ratio on three different stretches.
- Money is the right measure for fixed sizes: a bigger account trades no more. Percent is for orders that
  grow with it. It goes by the strategy's order size setting: a script that works out its own `qty` from
  `strategy.equity` counts as fixed unless that setting is % of equity.

Measured by `quant/fair.rs` (`efficiency_table`, 300 markets each; in-sample 500, out-of-sample 100 unless
said). Nothing changes out-of-sample, so about 100% is right until "tuned":

| Long above its mean of | Before | Open trades on both sides | Now |
|---|---|---|---|
| 20, fixed size | 115% | 104% | 101% |
| 50, fixed size | 152% | 112% | 101% |
| 100, fixed size | 296% | 138% | 108% (102% with Fewest trades 0) |
| 50, cash | 155% | 114% | 103% |
| 50, 100% of equity | 198% | 140% | 101% |
| 50, 100% of equity, 0.05% commission | 199% | 139% | 101% |
| 50, short, fixed | 160% | 110% | 100% |
| 50, short, 100% of equity | 185% | 130% | 98% |
| 50, fixed, 200 / 50 bars | 393% | 151% | 107% |
| 100, fixed, anchored | 142% | 109% | 109% |
| 50, 100% of equity, anchored | 203% | 177% | 104% |
| 50, buys only on the cross, fixed | 191% | 132% | 118% |
| 100, buys only on the cross, fixed | 789% | 205% | 155% |
| tuned 10 to 100, with a drift | 105% | 97% | 93% |
| tuned 10 to 100, pure noise | −7% | −6% | −6% |
| 50, 100% of equity, the edge halved out-of-sample | 81% | 58% | 42% |
| 50, fixed, the edge gone out-of-sample | −1% | −1% | −1% |

What's left above 100% has two causes. An in-sample part starts flat and waits for its next signal, while the
out-of-sample part may be handed a position (trading through the warm-up too would give 103% for the cross of
50). And windows with no closed trade in-sample aren't scored, which leaves out the best trends of a strategy that
holds for long. One run is noisy: with pure noise about 1 in 5 still shows over 50%.

**Monte Carlo.** Fixed or cash sizes: the closed trades' money, added up. % of equity: each trade's P&L ÷ the
closed equity just before it closed, compounded. In the original order that's the backtest's own
closed-trade curve exactly, overlapping trades included. When the backtest lost its account and traded on, money is used.

**Portfolio.** Profit, return and CAGR are of closed trades, so the rows add up to the total; the curve,
max drawdown, Sharpe and Sortino count open ones. Correlation is of equity changes from day to day (a day starts
at 21:00 UTC, as forex's does in summer), over the days both have bars on; bar to bar under 20 days.

**Optimizer.** A run with no losing trade has an endless profit factor (and one with no drawdown an endless profit ÷
drawdown): such runs rank first, by profit, and show "—". The Bayesian search doesn't fit its model on them.

## Trades analysis (All / Long / Short)
Total, winners (P&L > 0), losers (< 0), even; percent profitable; average P&L, win, loss;
avg win / avg loss; largest win/loss and as % of gross profit/loss; average bars in all
trades, winners, losers (exit bar − entry bar); max contracts held.

## Capital efficiency
| Metric | Formula |
|---|---|
| CAGR | ((initial + net profit) / initial)^(365 / days) − 1: closed trades only, days from the first bar to the last |
| Return on initial capital | net profit / initial capital |
| Account size required | max intrabar drawdown + max margin used (capped at capital) — verify |
| Return on account size required | net profit / account size required |
| Net profit as % of largest loss | net profit / |largest loss| |
| Avg / max margin used | |position| × close × margin% on bars in the market |
| Margin efficiency | net profit / max margin used — verify |
| Margin calls | count of margin-call liquidations |

CAGR and drawdowns matched TradingView's on the 19 Dec 2026 check (with its margin
rules). Account size and margin efficiency are paid features there, so they're still to
verify. TradingView's Sharpe and Sortino were worked out from 22 published reports (28 Dec
2026, matched to 0.001); ours differ on purpose (Where we differ). The maintainer's call:
sound maths, and no special rules for short runs.

## Run-ups and drawdowns
- **Max drawdown (the headline figure, "intrabar")**: from the peak of *closed-trade*
  equity to a trade's worst point while open, its entry commission counted; % of that
  peak (not of initial capital). Verified to the cent against TradingView (45,898.94,
  46.98%). Max run-up is the mirror image (trough of closed equity to a trade's best
  point) — verify.
- Close-to-close: on the bar-close equity curve; a drawdown runs from a peak until
  equity regains it. Average drawdown and its average length in bars.
- Close-to-close percentages are of the peak (trough) they start from — verify.
- **TradingView's "Growth and decline"** (worked out 21 Dec 2026; every figure matched
  on two BINANCE:BTCUSDT 1D strategies, an SMA 20/50 reversal with and without trailing
  stops): on *closed-trade* equity, one point per closed trade (not per bar), starting
  at initial capital. A drawdown runs from a peak to its lowest point before the next
  new peak, % of the peak; the unfinished one counts. A run-up runs from a drawdown's
  trough to the next drawdown's peak, % of the trough; the first climb from initial
  capital isn't one. **A period spanning a single trade isn't counted**, up or down
  (one 397% run-up and a 0.05% drawdown were left out that way). "Current run-up" is
  from the last counted trough to the highest equity since. Max and average are over
  the counted periods, the current ones included.
- Return of max drawdown: net profit / max close-to-close drawdown.
- Liquidated volume: total and largest quantity liquidated by margin calls.

## Per trade
Run-up and drawdown: best and worst price while open (including the exit price) ×
quantity, in money.
