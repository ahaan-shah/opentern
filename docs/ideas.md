# Ideas for later

Ideas the maintainer wants kept but not built yet. Don't start one without
their go; when one is built, move its notes into the right `docs/notes/` file and delete it here.

## More bundled Pine libraries (a reminder for every few versions)
The maintainer wants the set to keep growing: add MPL-2.0 (or freer) Pine libraries
that are big and super useful. Fifteen official ones are in since 0.3.25,
jdehorty's KernelFunctions and MLExtensions since 17 Dec 2026
(`docs/notes/scripts.md` → Bundled libraries has how to add one; the table is in
`docs/indicators.md`).
- Look for new versions of the ones we have (`ta` above all) and new ones from
  TradingView and PineCoders first. Community ones only if the maintainer says so.
- Check the licence in the file's own header; ship it unchanged with its tests.
- Waiting on data: `TradingView/LibraryCOT` (CFTC reports), `TradingView/Request`
  (imports LibraryCOT; FRED, FINRA, crypto metrics). They're the only two of
  TradingView's ten we lack, and both also need `syminfo.cftc_code` to compile.
- **Candidates, licences checked on TradingView (17 Dec 2026)**, from each
  source's own header. Recheck the header of the version you actually ship.

  | Library (latest import) | Licence | Can we ship it? |
  |---|---|---|
  | `TradingView/Request/4` | MPL-2.0 | Yes, once we have the data it asks for |
  | `TradingView/LibraryCOT/6` | MPL-2.0 | Yes, once we have CFTC data |
  | `jdehorty/EconomicCalendar/4` | MPL-2.0 | Skipped (the maintainer, 17 Dec 2026): its dates are typed in, so each copy goes out of date |
  | `PineCoders/LibraryStopwatch/1` | None in the header | Only if PineCoders confirm a licence; it's only for script developers anyway |
  | `Trendoscope/ZigzagLite/4`, `abstractchartpatterns/11`, `basechartpatterns/9` | CC BY-NC-SA 4.0 | No: non-commercial doesn't fit MIT. Users can paste them as their own libraries |
  | `HeWhoMustNotBeNamed/DrawingTypes/2`, `DrawingMethods/2`, `ZigzagTypes/5`, `ZigzagMethods/6` (Trendoscope) | CC BY-NC-SA 4.0 | No, same reason |

  Copies under other names (e.g. `ajitgorde121/ZigzagLite`, `bootcampuk2505/chartpatterns`)
  carry Trendoscope's CC BY-NC-SA header too.

## Strategies: bar magnifier and every-tick recalculation (Nov 2026)
Waiting on outside pull requests for issues #5 (`calc_on_order_fills`) and #6
(Strategy Report Overview chart); the maintainer reviews them first. These two
follow on from #5:

- The bar magnifier is built (Dec 2026, `docs/notes/strategies.md`).
- **Every-tick recalculation (`calc_on_every_tick`)**: on the live bar, rerun
  the strategy on each price update rather than once at the close, so it can
  act before the bar closes (as on TradingView live; history still runs at
  closes). The engine already recomputes the forming bar on a clone
  (`Instance::update`); the broker would need the same commit/rollback per
  tick that #5 needs per fill (ordinary variables roll back, `varip` keeps).
- Today it's only noted in the script's log ("Opentern doesn't simulate …").

## News sentiment from a provider the user adds (Dec 2026)
A sentiment summary for a stock in the News panel (attention, positive/negative tone,
mention count over recent days), from any provider or score, not one vendor. From the
maintainer, after issue #24 (Adanos) was declined.
- **Settings → Data providers gets a News section**: the provider's key (OS keychain,
  as the other keys) and a switch for showing sentiment in the News sidebar.
- **Switch on:** the summary shows above the headlines for every supported stock.
- **Switch off:** News shows a folded "Sentiment" row for the stock; opening it is the
  only thing that fetches, for that stock only. No clutter, and no requests nobody asked for.
- **Rules worth keeping from #24's proposal:** nothing fetched by default, without a key,
  in demo mode or while News is closed; off the UI thread; reuse a recent result per
  symbol; no background polling; respect `Retry-After`; a reply for another symbol never
  replaces the current one; no data or an error never shows as "neutral"; separate from
  candles, strategies, alerts and trading.
- **Before picking a provider:** a free tier that's usable for one person, terms that
  allow showing and briefly caching the numbers, and a company likely to last.

## Star count on the website's GitHub button (Dec 2026)
Built and shelved 14 Dec 2026 (the maintainer's call: "remove it for now"). The
header's GitHub button showed a filled yellow star (`#E3B341`) and the repo's
star count on its left, behind a divider (the new tab stayed). The
count came from `api.github.com/repos/ahaan-shah/opentern` (`stargazers_count`;
60 requests an hour per visitor without a key, so `site.js` kept it in
`localStorage` for an hour) and stayed hidden until it loaded. A click can't
star the repo for the visitor (GitHub has no such link; it would need an OAuth
app), so it only opens the repo page. The patch and screenshots are in the
git-ignored `shelved/github-stars/` on the maintainer's machine
(`git apply shelved/github-stars/site.patch`).

## Stablecoin market caps (Dec 2026)
Add market caps for stablecoins, including USDT and USDC.
Add TradingView-style crypto market caps: TOTAL (top 125), TOTAL2 (excluding BTC),
TOTAL3 (excluding BTC and ETH), and TOTALES (excluding stablecoins).
- **Source: Yahoo** (already used, keyless): `v7/finance/quote` gives `marketCap` and
  `circulatingSupply` for crypto, and the `all_cryptocurrencies_us` screener ranks every
  coin by market cap. Filter its junk (a "MICRO30826" claimed $5.9T, Dec 2026) and
  staked/wrapped copies (stETH would count ETH twice).
- **No market cap history** from Yahoo: price history × today's supply, then save each
  day's real value so it becomes exact over time.
- **Not DefiLlama** (the maintainer, Dec 2026): it has stablecoin supply history but no
  other coins' supply, and its terms (personal use, no copying, steep fines) are too risky.

## Dictation in the agent panel (on hold, 17 Dec 2026)
A mic button in the agent panel's message box. On hold until the agent makers ship
solid voice input (the maintainer: "they are all still building it"). Checked then:
Claude Code 2.1.351's dictation only works in its own terminal (a private endpoint,
nothing on stream-json); Codex 0.178's app server takes audio input and has an
experimental realtime voice mode; Antigravity and OpenCode have nothing. The
fallback that works for every agent is local Whisper (`cpal` + `whisper-rs`, model
downloaded on request). Recheck the CLIs before picking.

## Robustness mode in Strategy Lab (on hold, 17 Dec 2026)
A fifth Lab mode that runs a strategy through tests the user picks (settings
nudged, other markets, start dates, back in time, chosen time windows) and
grades each run by rules the user writes. The full build guide is
`docs/robustness-mode.md` (git-ignored, on the maintainer's machine only):
read it before starting. Don't build it without the maintainer's go.

## Market breadth indicators (Dec 2026)
Advance/Decline Line, Advance/Decline Ratio and Cumulative Volume Index: how many
stocks in the whole market rose or fell, and the volume behind them.
- TradingView's read its own `USI:` breadth symbols; we have no source for those counts.
- Counting the S&P 500 or NIFTY 500 ourselves is possible (the market overview has both
  lists), but the history needs daily bars for every stock, and the result wouldn't match
  TradingView's, which count a whole exchange.

## Feature ideas (Dec 2026)
Raised after the performance rework. The bar magnifier is above, and live
trading is on the roadmap. Built since (Dec 2026, notes in `docs/notes/`):
editor completions, the Pine debugger, charts in their own windows, watchlist
alerts and alerts on percentage moves.

- **Footprint charts for order flow**: bid/ask volume per price inside each bar.
- **An order book liquidity heatmap**: resting depth over time behind the chart.
- **Big-trade bubbles on charts**: large prints from the trades stream.
- **Open interest and liquidations data**: for perpetuals (`data.md`: not yet).
- **Options chains with the Greeks**: for US stocks and NSE.
- **Phone push alerts through ntfy**: a server the user picks; nothing by default.
- **Import real holdings from brokers**: a CSV or statement, kept on the machine.
- **Market Profile (TPO) charts**: time at price per session.
