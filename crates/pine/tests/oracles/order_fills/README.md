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
| DONE | `closing_tick.pine` | Ladder: four fills on one bar (matches). On bar close off (2022-01-04 12:00 UTC, O 171.795, mintick 0.01): A and its close both fill at that bar's open, 171.80, with or without `immediately`; three passes (open 1, 0, 0). Orders carried into a bar fill before its open tick, so an order sent from their fill gets the open tick. On bar close on: A fills at the signal bar's close with no extra pass; the script sees it on the next bar, whose close fills the exit. One pass per bar. |
| DONE | `shared_tick.pine` | Cancel mode: both A and B fill before the callback can cancel B. Reversal: +1 → -1 → -1, no flat position in between (Opentern used to show one; fixed). |
| PARTLY | `conditional_state.pine` | First callback `local=1 previous=NaN object=1/1 aliasSize=1 sameSize=0`, next `local=2 previous=1 object=2/2 aliasSize=2 sameSize=0`. Matched except `sameSize`: TradingView keeps the var array and its varip alias apart; Opentern shares them. |
| DONE | `path.pine` | A, B and TP fill on the target bar; C only on the next bar, at the high already passed. |

Still open:

- **Passes on the public repro bar** (BYBIT:SOLUSDT.P 4h, 2026-11-29 08:00 UTC,
  O/H/L/C 70.69/70.87/69.07/70.46; the script is in PR #8): A short at the
  open, TP at 70.19, then B long at the low, 69.07. The fills match.
  TradingView runs the script 3 times on that bar (-1, 0, +1); Opentern runs
  it 4 (-1, 0, +1, +1: the closing calculation is separate). But on the
  closing_tick bar TradingView does run a separate closing calculation after
  the last fill (1, 0, 0), so the rule that skips it isn't known yet. It
  changes no trade.
- **`sameSize` in conditional_state** (see the table).
