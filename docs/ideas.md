# Ideas for later

Ideas the maintainer wants kept but not built yet. Don't start one without
their go; when one is built, move its notes into the right `docs/notes/` file and delete it here.

## Strategies: bar magnifier and every-tick recalculation (Nov 2026)
Waiting on outside pull requests for issues #5 (`calc_on_order_fills`) and #6
(Strategy Report Overview chart); the maintainer reviews them first. These two
follow on from #5:

- **Bar magnifier (`use_bar_magnifier`)**: fill stops, limits and exits along
  the real price path from a lower timeframe's bars inside each bar (as
  TradingView picks it: 1h → 1m, 1D → 5m and so on), instead of the guessed
  open → nearer extreme → other → close. The biggest accuracy gain for
  backtests, and it makes `calc_on_order_fills` trustworthy (its extra runs
  happen at real points rather than guessed ones). Needs lower-timeframe
  history for the whole range (the feeds `request.security_lower_tf` uses),
  so it's slower and limited by how far back intraday data goes.
- **Every-tick recalculation (`calc_on_every_tick`)**: on the live bar, rerun
  the strategy on each price update rather than once at the close, so it can
  act before the bar closes (as on TradingView live; history still runs at
  closes). The engine already recomputes the forming bar on a clone
  (`Instance::update`); the broker would need the same commit/rollback per
  tick that #5 needs per fill (ordinary variables roll back, `varip` keeps).
- Today both settings are only noted in the script's log ("Opentern doesn't
  simulate …").

## Send to a nearby device, AirDrop style (Nov 2026)
Instead of typing a six-digit code, Send shows a radar (rings pulsing out
from the centre, a dot with a name per device) of the Opentern apps nearby
that are on Import → From another device. Click one to send.

- **Discovery flips:** the receiver answers probes with its device name only
  while its import screen is open; the sender searches continuously and
  drops devices that go quiet. Reuses `core/src/handoff.rs` (broadcast,
  `PORT`, firewall help, encrypted transfer). Keep the typed-address fallback:
  broadcast fails on guest Wi-Fi, client isolation and some mesh routers.
- **Security: a click alone isn't enough.** With no code, nothing proves who
  is on the other end. A LAN device could announce itself as "MacBook" and get
  the workspace (watchlists, scripts, alerts with webhook URLs and the Telegram
  chat id, paper accounts; never keychain secrets), or sit in the middle.
  Planned fix, as Bluetooth pairing and AirDrop do it:
  - The receiver gets "<device> wants to send settings" with Accept / Decline.
  - Both screens show the same short code derived from the key exchange, to glance
    at and compare, not type (a mismatch means someone is in the middle).
  - Optional second step: remember a device after one confirmed send (keep
    each other's keys), so later sends are one click + Accept.
- Effort: about a day or two. The device-to-device transfer itself is still
  unverified across two real machines (Windows Firewall, macOS local network
  prompt); discovery leans on that even more.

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

## Feature ideas (Dec 2026)
Raised after the performance rework; none started. The bar magnifier is above,
and live trading is on the roadmap.

- **Autocomplete in the script editor**: built-ins and the script's own names
  (`design.md` planned it; not built).
- **A step-through debugger for Pine**: step bar by bar, see each variable.
- **Detach charts onto second monitors**: egui multi-viewport (`design.md`).
- **Footprint charts for order flow**: bid/ask volume per price inside each bar.
- **An order book liquidity heatmap**: resting depth over time behind the chart.
- **Big-trade bubbles on charts**: large prints from the trades stream.
- **Open interest and liquidations data**: for perpetuals (`data.md`: not yet).
- **Options chains with the Greeks**: for US stocks and NSE.
- **Alerts across a whole watchlist**: one condition, every symbol in a list.
- **Alerts on percentage moves**: "up 5% today", "down 3% in an hour".
- **Phone push alerts through ntfy**: a server the user picks; nothing by default.
- **Import real holdings from brokers**: a CSV or statement, kept on the machine.
- **Market Profile (TPO) charts**: time at price per session.
