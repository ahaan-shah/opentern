# Built-in indicators

Every built-in is ported from TradingView's Pine source to Rust in
`crates/series/src/builtins/`, using only the Pine-exact primitives in
`crates/series/src/ta.rs` (see [ta-semantics.md](ta-semantics.md)). This file
tracks each one. **"Verified"** means its values match a TradingView export in
the golden test. Nothing has been verified yet, because that needs exports made
on TradingView (see below).

What the automated tests already check for every built-in:
- it runs on every bar without panicking and produces values once warmed up;
- computing the forming bar on a clone (live) gives exactly the same result as
  computing that bar as history;
- fills point at real plots and levels, offsets at real inputs.

## Status

**Pine check (§6a step 4):** each built-in below with a file in `crates/pine/tests/corpus/` (63 of them) matches the same indicator written in Pine, run by `opentern-pine`, bar for bar (`cargo test -p opentern-pine --test conformance`). The TradingView-export check is still to do.

| Indicator | id | Category | Status |
|---|---|---|---|
| Accumulation/Distribution | `ad` | Volume | Ported; awaiting TradingView export |
| Arnaud Legoux Moving Average | `alma` | Moving averages | Ported; awaiting TradingView export |
| Aroon | `aroon` | Trend | Ported; awaiting TradingView export |
| Average Directional Index | `adx` | Trend | Ported; source and colour (red) checked against TradingView's |
| Average True Range | `atr` | Volatility | Ported; awaiting TradingView export |
| Awesome Oscillator | `ao` | Oscillators | Ported; awaiting TradingView export |
| Balance of Power | `bop` | Oscillators | Ported; awaiting TradingView export |
| Bollinger Bands | `bb` | Bands and channels | Ported; awaiting TradingView export |
| Bollinger Bands %B | `bbpb` | Bands and channels | Ported; awaiting TradingView export |
| Bollinger BandWidth | `bbw` | Bands and channels | Ported; awaiting TradingView export |
| Bull Bear Power | `bbp` | Oscillators | Ported; columns green ≥ 0 / red, zero line, as TradingView's source |
| Chaikin Money Flow | `cmf` | Volume | Ported; awaiting TradingView export |
| Chande Momentum Oscillator | `cmo` | Oscillators | Ported; awaiting TradingView export |
| Choppiness Index | `chop` | Trend | Ported; awaiting TradingView export |
| Commodity Channel Index | `cci` | Oscillators | Ported; awaiting TradingView export |
| Coppock Curve | `coppock` | Oscillators | Ported; awaiting TradingView export |
| Detrended Price Oscillator | `dpo` | Trend | Ported; awaiting TradingView export |
| Directional Movement Index | `dmi` | Trend | Ported; awaiting TradingView export |
| Donchian Channels | `dc` | Bands and channels | Ported; awaiting TradingView export |
| Double EMA | `dema` | Moving averages | Ported; awaiting TradingView export |
| Ease of Movement | `eom` | Volume | Ported; awaiting TradingView export |
| Elder Force Index | `efi` | Oscillators | Ported; awaiting TradingView export |
| EMA Cross | `ema_cross` | Moving averages | Ported; awaiting TradingView export |
| Envelope | `env` | Bands and channels | Ported; awaiting TradingView export |
| Fisher Transform | `fisher` | Oscillators | Ported; awaiting TradingView export |
| Historical Volatility | `hv` | Volatility | Ported; awaiting TradingView export |
| Hull Moving Average | `hma` | Moving averages | Ported; awaiting TradingView export |
| Ichimoku Cloud | `ichimoku` | Trend | Ported; awaiting TradingView export |
| Keltner Channels | `kc` | Bands and channels | Ported; awaiting TradingView export |
| Know Sure Thing | `kst` | Oscillators | Ported; awaiting TradingView export |
| Least Squares Moving Average | `lsma` | Moving averages | Ported; awaiting TradingView export |
| MA Cross | `ma_cross` | Moving averages | Ported; awaiting TradingView export |
| MACD | `macd` | Oscillators | Ported; awaiting TradingView export |
| Mass Index | `mass` | Trend | Ported; awaiting TradingView export |
| McGinley Dynamic | `mcginley` | Moving averages | Ported; awaiting TradingView export |
| Moving Average Adaptive | `kama` | Moving averages | From Kaufman's definition (efficiency ratio, fast 2 / slow 30); seeded with the price when the window fills; awaiting TradingView's source or export |
| Moving Average Channel | `ma_channel` | Bands and channels | SMA of highs and of lows, own lengths and offsets; awaiting TradingView export |
| Moving Average Hamming | `hamming` | Moving averages | Hamming-window weighted average (0.54 − 0.46·cos); awaiting TradingView export |
| Momentum | `mom` | Oscillators | Ported; awaiting TradingView export |
| Money Flow Index | `mfi` | Volume | Ported; awaiting TradingView export |
| Moving Average Exponential | `ema` | Moving averages | Ported; awaiting TradingView export |
| Moving Average Simple | `sma` | Moving averages | Ported; awaiting TradingView export |
| Moving Average Weighted | `wma` | Moving averages | Ported; awaiting TradingView export |
| On Balance Volume | `obv` | Volume | Ported; awaiting TradingView export |
| Parabolic SAR | `psar` | Trend | Ported; awaiting TradingView export |
| Price Oscillator | `ppo` | Oscillators | Ported; awaiting TradingView export |
| Price Volume Trend | `pvt` | Volume | Ported; awaiting TradingView export |
| Rate Of Change | `roc` | Oscillators | Ported; awaiting TradingView export |
| Relative Strength Index | `rsi` | Oscillators | Ported; awaiting TradingView export |
| Smoothed Moving Average | `smma` | Moving averages | Ported; awaiting TradingView export |
| Standard Deviation | `stdev` | Volatility | Ported; awaiting TradingView export |
| Stochastic | `stoch` | Oscillators | Ported; awaiting TradingView export |
| Stochastic RSI | `stochrsi` | Oscillators | Ported; awaiting TradingView export |
| Supertrend | `supertrend` | Trend | Ported; awaiting TradingView export |
| Triple EMA | `tema` | Moving averages | Ported; awaiting TradingView export |
| TRIX | `trix` | Trend | Ported; awaiting TradingView export |
| True Strength Index | `tsi` | Oscillators | Ported; awaiting TradingView export |
| Ultimate Oscillator | `uo` | Oscillators | Ported; awaiting TradingView export |
| Volume | `volume` | Volume | Ported; awaiting TradingView export |
| Volume Oscillator | `vosc` | Volume | Ported; awaiting TradingView export |
| Volume Weighted Moving Average | `vwma` | Moving averages | Ported; awaiting TradingView export |
| Vortex Indicator | `vortex` | Trend | Ported; awaiting TradingView export |
| VWAP | `vwap` | Trend | Ported; awaiting TradingView export |
| Williams %R | `willr` | Oscillators | Ported; awaiting TradingView export |
| Williams Alligator | `alligator` | Trend | Ported; awaiting TradingView export |
| 24-hour Volume | `volume_24h` | Volume | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Average Day Range | `adr` | Volatility | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Chaikin Oscillator | `chaikin_osc` | Volume | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Chande Kroll Stop | `ckstop` | Trend | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Chop Zone | `chop_zone` | Trend | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Connors RSI | `crsi` | Oscillators | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Klinger Oscillator | `kvo` | Volume | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Moon Phases | `moon` | Trend | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Moving Average Ribbon | `ma_ribbon` | Moving averages | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Net Volume | `net_volume` | Volume | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Pivot Points High Low | `pivots_hl` | Trend | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Rank Correlation Index | `rci` | Oscillators | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| RCI Ribbon | `rci_ribbon` | Oscillators | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Relative Vigor Index | `rvgi` | Oscillators | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Relative Volatility Index | `rvi` | Volatility | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| SMI Ergodic Indicator | `smi_ergodic` | Oscillators | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| SMI Ergodic Oscillator | `smi_ergodic_osc` | Oscillators | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Standard Error | `stderr` | Volatility | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Standard Error Bands | `stderr_bands` | Volatility | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Stochastic Momentum Index | `smi` | Oscillators | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Time Weighted Average Price | `twap` | Trend | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Trading Sessions | `sessions` | Trend | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Forex Sessions | `fx_sessions` | Trend | Ours (issue #69): shades `FX_SESSIONS` (Sydney 07–16, Tokyo 09–18, London 08–17, New York 08–17, local time); the Calendar's session clock uses the same table and colours |
| Trend Strength Index | `trend_strength` | Trend | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Volatility Stop | `volatility_stop` | Volatility | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Williams Fractals | `fractals` | Trend | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Woodies CCI | `woodies_cci` | Oscillators | Ported (wave 2); Pine twin matches; awaiting TradingView export |
| Zig Zag | `zigzag` | Trend | Ported (Phase 10, draws); pivots match TradingView's source (ZigZag library 9) on BTCUSDT 1D |
| Auto Fib Retracement | `auto_fib` | Trend | Ported (Phase 10, draws); Zig Zag's last leg, deviation = multiplier × ATR(10) as % of close; matches TradingView's source |
| Auto Fib Extension | `auto_fib_ext` | Trend | TradingView's own pivot search (no deviation; the last leg retraces 0.236–1 of the one before); levels matched its chart to the cent |
| Median | `median` | Bands | TradingView's plots and colours (median red, bands lime/fuchsia, EMA blue, fill median–EMA) |
| Majority Rule | `majority_rule` | Oscillators | Ported (Oct 2026); Pine twin matches; % of the last 14 bars whose close rose, to verify |
| Pivot Points Standard | `pivots_std` | Trend | Ported (Phase 10, draws); all six types; Traditional levels matched TradingView's chart on BTCUSDT 1D |
| Linear Regression Channel | `linreg_channel` | Trend | Ported line by line; values and colours match TradingView's source |
| Volume Profile Visible Range | `vpvr` | Volume | Phase 11, drawn by the chart (`app/src/chart/profile.rs`); method from TradingView's help pages |
| Session Volume Profile | `vpsv` | Volume | Phase 11, drawn by the chart; method from TradingView's help pages |
| Visible Average Price | `vap` | Trend | Phase 11, drawn by the chart (mean close of visible bars); to verify |
| Seasonality by Year | `seasonality` | Trend | Phase 11, its own pane, % from the prior year's last close (see below) |
| Fixed Range / Anchored Volume Profile | drawing tools | Volume | Phase 11, drawing tools (Forecasting group); 24 rows, 70% value area |
| Anchored VWAP | drawing tool | Volume | Phase 11, drawing tool, hlc3 VWAP from the anchor bar |

Notes on wave 2: Williams Fractals uses the strict rule (equal highs/lows on either side
don't count; TradingView's script tolerates some ties). Standard Error is the standard
error of the least-squares fit over the window; the bands are that fit ± multiplier ×
error, smoothed. ADR on intraday charts uses completed days (as `request.security` with
lookahead off does on history). Moon Phases follows Meeus (minutes accurate). Trading
Sessions shades Tokyo, London and New York regular hours.

Bundled Pine built-ins (`crates/app/assets/scripts/`, listed in `sources::BUNDLED`):
they need another symbol's bars, which only scripts can ask for. They run through
the script pipeline under the path `@opentern/<file>` (source from the app, never
the disk), show among the built-ins in the Indicators dialog, and open read-only
in the editor.
- Correlation Coefficient (`@opentern/correlation_coefficient.pine`, Oscillators):
  `ta.correlation(src, request.security(symbol, timeframe.period, src), length)`,
  defaults NASDAQ:GOOG, close, 20; lines at 1, 0, −1. Checked against a Pearson
  correlation worked out independently (`correlation_coefficient_is_built_in_and_right`).
- Open Interest (`@opentern/open_interest.pine`, Volume): candles of the chart's
  perpetual's `…_OI` ticker (a spot pair: the same exchange's perpetual; none
  elsewhere), `format.volume`, its own pane (`open_interest_is_built_in`).
  The data is in `docs/notes/data.md` → Open interest.
- Cumulative Volume Delta (`@opentern/cumulative_volume_delta.pine`, Volume): candles
  (or a line of their close: its Style input, ours, not TradingView's; discussion
  #144; the input stays off the legend) from `requestVolumeDelta` in TradingView's `ta/14`, restarting each anchor period
  (1D); the bars inside are 1 minute on intraday charts, 5 minutes on daily ones and an
  hour above (a second on seconds charts), or the interval picked. Checked against sums of the same intrabars worked out apart.
- Bollinger Bars (`@opentern/bollinger_bars.pine`, Bands and channels): two
  `plotcandle`s, the whole bar in blue and its body over it, the same values and
  colours as TradingView's source (19 Dec 2026).
- Up/Down Volume (`@opentern/up_down_volume.pine`, Volume): columns of up volume above
  zero and down volume below, a notch at their sum, from `requestUpAndDownVolume` in
  TradingView's `ta/14`. Intervals inside as Cumulative Volume Delta's, which is
  TradingView's documented rule. Checked against the same sums worked out apart
  (`up_down_volume_is_built_in`). Colours as in TradingView's source (19 Dec 2026).
- Seasonality (`@opentern/seasonality.pine`, Trend): TradingView's monthly table and
  expected-move box, written anew; every cell, average, StDev (sample) and the
  expected price matched its chart on BINANCE:BTCUSDT (20 Dec 2026). It reads the
  symbol's own monthly bars (`@all:`, `docs/notes/scripts.md`), so it's whole on any interval.
- Technical Ratings (`@opentern/technical_ratings.pine`, Oscillators): TradingView's
  `TechnicalRating/3`, coloured strong past ±0.5 and neutral within ±0.1.

Still to port:
- Need data Opentern doesn't fetch yet: Advance/Decline Line and Ratio (market
  breadth), Cumulative Volume Index (breadth).

## Defaults to double-check against TradingView

Inputs, colours and levels were written from TradingView's built-in scripts as
remembered, not copied from them. When you make the exports, also check these
(they're the ones most likely to differ):
- Checked against TradingView's sources (19 Dec 2026): HMA and DPO truncate
  (`ta.wma(x, 9/2)` is the 4-bar WMA, `m[21/2 + 1]` is `m[11]`), the Zig Zag's
  "Pivot legs" is the total (half each side), Auto Fib's level 0 is the end of
  the leg, extend Right by default, and the levels on by default.
- RSI: the "RSI-based MA" (SMA 14) is on by default, `color.yellow`.
- Majority Rule: the default length (14 here) and whether a level is drawn at 50.
- Volume: inputs, colours and defaults match TradingView's dialog (20 Dec 2026).
- Volume profiles (a paid feature there, so checked against its help pages, not a
  chart, 20 Dec 2026): built from smaller bars (`chart/profile.rs` `need`): for a
  range the smallest of 1, 5, 15, 30, 60, 240 and 1D with under 5,000 bars in it; for
  sessions by the chart's interval (1 up to 15m, 5 to 30m, 10 to 1h, 15 to 2h, 30 to
  4h, else 60). At most 20,000 are loaded back from now, else the next size up. Rows
  are whole ticks (`row_ticks`). **On purpose different:** our value area holds at
  least its 70%; TradingView's stops at the row that would pass it, so holds less.
  Still from memory: the colours (up #2962FF / down #FBC02D at 30%, POC red) and
  Session VP's 70% width.
- Visible Average Price: mean of visible closes, as TradingView's source.
- Seasonality by Year and the bottom tab's lines start from the prior year's last close,
  **on purpose different**: TradingView's Seasonals page starts from 1 January's close,
  which leaves that day out (BTCUSDT 2024: 111.81% to the year's real 121.31%). Its
  monthly table matches ours; both show the last 6 years at first (the indicator 3).
- Pivot Points Standard: the Auto rule (≤15m → D, intraday → W, D → M, else 12M)
  and one colour (#FB8C00) match TradingView's source. Periods of several years
  start in years that divide by their length. "Use daily-based values" (on by default) takes the levels from the
  symbol's daily bars and the chart's trading day; off, they come from the chart's own
  bars with periods in UTC. Once the market has closed for a period's last
  session, the next one's levels show in the chart's next slot (not Woodie's, which need
  the open). Compared with TradingView on 19 Dec 2026 (AAPL, RELIANCE, GC1!, both the
  current and the next session): the same. EURUSD is about 5 pips off: other prices.

## Making a golden test (TradingView export)

1. On TradingView, open a chart of a public symbol (e.g. BINANCE:BTCUSDT 1D or
   4h) and add **only** the indicator, with the inputs you want to check.
2. Chart menu → **Export chart data…** → Time format "UNIX timestamp" → Export.
3. Save it as `crates/series/tests/golden/<name>.csv`, or, if it shouldn't be
   committed, in a folder outside the repo pointed to by
   `OPENTERN_PRIVATE_CORPUS`.
4. Next to it, write `<name>.json`:
   ```json
   {"study": "rsi", "interval": "1D", "inputs": {"length": 14}, "skip": 300,
    "columns": {"RSI": "RSI", "RSI-based MA": "RSI-based MA"}}
   ```
   `columns` maps each plot title (left) to the CSV column header (right).
5. `cargo test -p opentern-series --test golden -- --nocapture` compares every
   bar (relative 1e-6, and `na` must match `na`).

The first bars of an export start mid-history (TradingView computes from
earlier data you don't have), so for recursive indicators (EMA, RSI, ATR…) the
early values legitimately differ until the warm-up washes out. Export at least a
few hundred bars more than the indicator's length, and set `"skip"` to the
number of warm-up rows to ignore.

## Community scripts (licence-checked)

Bundled Pine libraries (`crates/pine/libs/`, used through `import`, unchanged
apart from line endings):

| Library | Author | URL | Licence | Versions |
|---|---|---|---|---|
| `TradingView/Color` | TradingView | https://www.tradingview.com/script/Fa4lStNd-Color/ | MPL-2.0 | 2 |
| `TradingView/RelativeValue` | TradingView | https://www.tradingview.com/script/cZnSLls2-RelativeValue/ | MPL-2.0 | 2, 3, 4 |
| `TradingView/RiskMetrics` | TradingView | https://www.tradingview.com/script/oOgZRqiM-RiskMetrics/ | MPL-2.0 | 2, 3 |
| `TradingView/Strategy` | TradingView | https://www.tradingview.com/script/mCOgJC67-Strategy/ | MPL-2.0 | 4, 5 |
| `TradingView/ta` | TradingView | https://www.tradingview.com/script/BICzyhq0-ta/ | MPL-2.0 | 5, 7, 8, 9, 10, 12, 14 |
| `TradingView/TechnicalRating` | TradingView | https://www.tradingview.com/script/jDWyb5PG-TechnicalRating/ | MPL-2.0 | 3 |
| `TradingView/ValueAtTime` | TradingView | https://www.tradingview.com/script/FjIfbP3i-ValueAtTime/ | MPL-2.0 | 1, 2 |
| `TradingView/ZigZag` | TradingView | https://www.tradingview.com/script/bzIRuGXC-ZigZag/ | MPL-2.0 | 7, 8, 9 |
| `PineCoders/Alerts` | PineCoders | https://www.tradingview.com/script/ukFhL5WK-Alerts/ | MPL-2.0 | 1 |
| `PineCoders/ConditionalAverages` | PineCoders | https://www.tradingview.com/script/9l0ZpuQU-ConditionalAverages/ | MPL-2.0 | 2 |
| `PineCoders/getSeries` | PineCoders | https://www.tradingview.com/script/Bn7QkdZR-getSeries/ | MPL-2.0 | 3 |
| `PineCoders/lower_tf` | PineCoders | https://www.tradingview.com/script/UxiDkNg0-lower-tf/ | MPL-2.0 | 4, 5 |
| `PineCoders/Strings` | PineCoders | https://www.tradingview.com/script/rYX3lueB-Strings/ | MPL-2.0 | 1, 2 |
| `PineCoders/Time` | PineCoders | https://www.tradingview.com/script/tyeeNU9I-Time/ | MPL-2.0 | 2, 4, 5 |
| `PineCoders/VisibleChart` | PineCoders | https://www.tradingview.com/script/j7vCseM2-VisibleChart/ | MPL-2.0 | 4, 5 |
| `jdehorty/KernelFunctions` | jdehorty | https://www.tradingview.com/script/e0Ek9x99-KernelFunctions/ | MPL-2.0 | 1, 2 |
| `jdehorty/MLExtensions` | jdehorty | https://www.tradingview.com/script/ia5ozyMF-MLExtensions/ | MPL-2.0 | 1, 2, 3 |

No indicator ports yet. Only MPL-2.0 (or more permissive) open-source TradingView scripts may
be ported; record author, URL, licence and version here, and keep the port's
file under MPL-2.0 with the credit in its header. See docs/design.md §6a.
