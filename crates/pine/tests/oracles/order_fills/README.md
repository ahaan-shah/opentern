# TradingView oracles

Run each script in Pine v6 on historical standard candles. Leave Bar Magnifier
and On history bar tick off. Use Pine Logs and the Strategy Tester trade list to
record the symbol, timeframe, bar timestamps, and each execution's position.
The Rust regressions assert the Opentern contract on synthetic OHLC.

TradingView results came in on pull request #8 (Nov 2026, BYBIT:SOLUSDT.P
history, Bar Magnifier off). `crates/pine/tests/oracles.rs` runs these
scripts and holds Opentern to them.

| Status | Script | TradingView observation to capture |
| --- | --- | --- |
| PARTLY | `closing_tick.pine` | Ladder: four fills on one bar (matches). On bar close off: A and its close both filled on the next bar at 171.80, with `immediately` too; Opentern fills a market close sent from a fill one tick later (the next vertex) unless `immediately`. Needs that bar's OHLC to tell whether 171.80 was only the open. The On bar close run wasn't reported. |
| DONE | `shared_tick.pine` | Cancel mode: both A and B fill before the callback can cancel B. Reversal: +1 → -1 → -1, no flat position in between (Opentern used to show one; fixed). |
| PARTLY | `conditional_state.pine` | First callback `local=1 previous=NaN object=1/1 aliasSize=1 sameSize=0`, next `local=2 previous=1 object=2/2 aliasSize=2 sameSize=0`. Matched except `sameSize`: TradingView keeps the var array and its varip alias apart; Opentern shares them. |
| DONE | `path.pine` | A, B and TP fill on the target bar; C only on the next bar, at the high already passed. |
