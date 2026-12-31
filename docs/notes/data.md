# Notes: data providers, prices and market data

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## How data flows
`App` sends `Request::Open { chart, symbol, tf }` → the hub starts a session thread, or joins
the one that's already there (below): cache →
publish → network tail → publish → stream (Binance WS / Yahoo poll / demo / formula legs),
reconnecting with backoff; `More` loads older history (cache first). Events come back over
a channel and wake the UI (at most ~30 times a second, `app::stream_frame`: a frame within
33 ms of the first one waiting, never put off by the next; egui takes 1/60 s off any delay, so
it's added back). Only drawing is paced: every tick reaches the bars, and paper orders and price
alerts see each price of a batch in turn (`App::take_events` → `feed_prices`). They're
drained in `App::run_logic`, eframe's `logic` hook, which runs while the window is hidden
too, so no backlog builds up (PR #42 found the freeze; Renko and the other built-from-all-bars
chart types now rebuild once per batch in `Chart::settle`, not per tick). **Each (re)open gets a new chart id** (`App::open_chart`);
events for old ids are dropped. Studies update incrementally: `Instance::update` steps
closed bars once and recomputes the forming bar on a clone. `Chart::data_version` bumps on
every data change (scripts re-run on it). A chart's last close is copied into the
watchlist's quotes (`App::poll_data`) **only once the chart is `Status::Live`**: before
that it shows the cache, whose last close is old (it flashed in the watchlist on open).
**One session for charts that show the same thing** (`shared.rs`, Dec 2026): charts,
comparisons and alerts on the same symbol, interval, EXT, time zone and source
(`hub::FeedKey`) share one thread, one stream and one download. `Shared` keeps the bars and
its viewers; each viewer has its own stretch of history (`Viewer::from`), so scrolling back
on one chart doesn't lengthen the other, and what one loaded the other gets without a
request. Someone who joins gets what's in at once, and wakes a session that waits to retry.
It ends with its last viewer. A changed index or symbol setting is another key. Events go
out under `Shared`'s lock (so in order); no request is made while it's held.

**No hole after sleep or a drop** (Dec 2026). `awake` counts the times the process stood still
(15 s or more of wall clock); a session that notices one leaves its stream (likely dead without
saying so) and downloads again at once. It also downloads again when a candle ended between the
download and the stream's first price, and, while the stream works but the download failed, every
10 s to a minute. `Event::Loaded { pauses }` tells each viewer its bars are whole, and since which
pause (`None`: they may have a hole). Alerts wait for it (`docs/notes/alerts.md`).

**One-off fetches are made like a chart** (`hub::Like`, Dec 2026): `Request::Fetch { like }`
can ask for extended hours (cached apart, `#ext`) and for bars adjusted for a list of
dividends and splits. Weeks and months are then built from adjusted days: a dividend on a
Wednesday moves that week's Monday and Tuesday only. `Adjust::id` is the list's fingerprint.
**A daily bar's stamp is its date** (`yahoo::dater`): read as a moment, 00:00 UTC is the
evening before in New York, so ADJ scaled the ex-date's own bar on US daily charts, and a
split was looked for a day late (fixed Dec 2026).
**ADJ on a chart of 2D, weeks or months** needs the days too: `App::daily_need` asks for them
(the feed built-ins read, `Chart::daily`) and `yahoo::dividend_adjust_by_days` rebuilds the
bars a dividend falls in, the forming one on every tick as well; scaled whole until the days
are in. For ADJ alone they're refreshed only until they reach the newest dividend, and while
its bar is the newest. KO's weeks, months and quarters equal its adjusted days put together
(`yahoo_weeks_adjusted_by_days`, live).
**Yahoo's candles of 2h and more with EXT** come from half hours (`Yahoo::extended_long`):
its hourly bars start again at 9:30, so the 8:00 candle of 4h had 12:00 to 12:30 in it. Half
hours go back 60 days; before that it's hourly bars still, in one series cached as
`<id>#long#ext` (so half hours seen once are kept). `yahoo_long_candles_with_ext` (live)
compares them with 5m bars. When the hours don't come, `latest` gives the half hours alone and
`before` asks for the hours again (issue #169). Away for longer than half hours go back, `since`
starts with three hours cut in two (`first_halved`), laid over the last cached half hours, so a
split since then is seen.

**Currency pairs quote to a tenth of a pip:** `opentern_core::forex_tick` (5 decimals,
3 for yen pairs) for pairs from Yahoo search, `Symbol::bare("FX:…")` and OANDA; the
symbol cache lowers a saved pair's cent step on load, and `precision()` never shows
a pair with fewer.

## Phase 9 (done): providers, calendars, dividends
- New adapters in `opentern-data`, one file each, all on the `Provider` trait:
  `bybit.rs`, `okx.rs`, `coinbase.rs`, `kraken.rs` (public data; **verified live**:
  history, paging, UTC-midnight days, streaming through the hub, symbol lists),
  `alpaca.rs` (US stocks, IEX/SIP trades → bars), `oanda.rs` (forex, HTTP pricing
  stream, UTC day alignment), `upstox.rs` (NSE/BSE, v3 candles, instrument list
  download for keys, quotes polled 1/s), `ibkr.rs` (Client Portal gateway, snapshots
  polled 1/s). Live volume on both is the change in the day's total
  between polls: a poll without a total counts nothing (it used to read
  as 0, and the next poll's change was the whole day). IBKR's history
  volumes come divided by the reply's `volumeFactor` (40 for AAPL,
  confirmed against TWS in issue #15) and are multiplied back; its live
  total is field 7762 (87 is rounded for show, "1.2M", and its changes
  made 100x bars). Whether 7762 needs the same factor is unconfirmed. The keyed providers have recorded-reply tests. Alpaca's IEX history
  endpoint was also checked live: send exactly one `limit` per request
  (a duplicate returns HTTP 400), including on later pages.
  Alpaca without EXT drops pre- and after-hours bars from each page, so
  `latest`/`before` page back (`Alpaca::newest`, `gather`, at most 20 pages)
  until they hold the bars asked for (issue #52, Dec 2026).
- **Resampling rules** (`resample.rs`, checked 30 Nov 2026): intervals a
  source lacks are built from the longest native one that divides them,
  a whole-hour base first for whole hours (Yahoo's 90m keeps 60 days, its
  1h 2 years: 12h from 90m stopped in September). Intraday days start at
  their first bar (a stock's session open; 04:00 with EXT, also when the
  first trade comes later: `calendar::us_counted_from`), for crypto
  at midnight (`resample_on`, `hub::day_starts`: a fetch from 12:01
  put the first day's 3m bars off Binance's grid), and for `Market::opens_evening`
  (pairs, OANDA, the futures) from 17:00 New York
  (`resample::Day::Forex`, Dec 2026): pairs and OANDA count from 17:00 sharp
  (`bartime::forex_grid`; issue #119: Yahoo has no Sunday-evening bars, so
  counting from the first bar put Monday's 4h on midnight UTC), the futures
  from their first bar then (`Day::Futures`, an 18:00 reopen); Pine's
  `request.security` uses the same day and anchor (`G::day_key`, `G::anchor`): 4h at 17, 21, 01 ... like TradingView
  and MetaTrader, a future's at its 18:00 reopen. Before, a pair's day was
  its zone's (Yahoo: London; the starter list: UTC), so 4h opened at 00:00
  London, out of step with every broker. **OANDA's days** run 17:00 to
  17:00 New York too (`dailyAlignment=17`, its own default; were UTC, which
  made a two-hour Sunday "day"), dated by their trading day
  (`resample::forex_date`; `since` asks from 7 h earlier), hour bars on the
  same grid, weeks and months built from the days (OANDA's own W/M are not
  asked for: their alignment is unclear; months were refused until Dec 2026,
  see below), live bars by
  `BarBuilder::forex_days`; the cache drops its old 2h–1M bars once
  (`oanda_forex_day`). Tested on made-up replies only. **Yahoo's days for pairs (`=X`) close
  where the next opens** (`yahoo::fix_forex_days`, issue #118): since
  2010 Yahoo's daily close for a pair is about its own open (on EURUSD 9
  days in 10 in 2023–25), while its open, high and low match the London
  day's hours; no other kind of symbol does this (checked Dec 2026:
  indices, futures, stocks, crypto, funds). The latest day closes at
  `regularMarketPrice`. **Yahoo's days are
  not otherwise changed:** they're London dates and its 1h keeps only 2 years, so
  17:00 days would cost the history (the maintainer's call, Dec 2026). Longer than a session
  (7h, 9h, 12h on a US stock): one bar a session. Weeks start Monday,
  months on the 1st, 3M/6M/12M on quarters, halves, years.
  `odd_intervals_keep_every_bar_once_and_start_where_they_should` checks
  3/7/9/13/45m, 2/3/5/7/9/12h, 2/3/5D, 1/2/3W, 1/2/3/6/12M on a US stock
  (Thanksgiving, the early close, the clock change) and crypto;
  `resampled_bars_match_the_sources_own` (live) builds Binance's 3m, 2h,
  6h, 8h, 12h, 1w, 1M and Yahoo's 90m, 1h, 1W, 1M from shorter ones and
  matches them bar for bar. **Several days** (2D, 5D): round the clock,
  calendar days from 1970; otherwise weekdays from 1970
  (`weekday_bucket`), stamped at each bar's first session, so a stock's
  2D holds 2 sessions (holidays aside) and never starts on a weekend
  (calendar days made Saturday bars with one session). No source to
  match: Binance counts its own 3d from each pair's first day (BTC and
  ETH on one grid, SOL and PEPE on others), Yahoo's 3mo from wherever the
  request starts, its 5d is irregular. 3M/6M/12M stay calendar quarters,
  halves and years (stable however much history loads). The time axis:
  `scale::every_time_label_is_true_of_its_bar`.
- **Yahoo sends a currency pair's latest price at the weekend as a day of its own**
  (seen Saturday 19 Dec 2026). `fix_forex_days` closes Friday with it and drops it; Sunday
  evening's is dated Monday. On a Saturday the day change is Friday's (`quote_from`).
- **Weeks and months from days** (issue #85, Dec 2026): `choose_base`
  builds months (and 2M/3M/6M/12M) from 1D when a source has no months
  (Coinbase, Kraken, Bitfinex, Gemini, OANDA, custom indices with
  several segments); never from weeks. `base_per_bar` asks 31 days a
  month. Sources' own weeks and months are used only where they are
  Monday weeks and calendar months: **Kraken's weeks run Thursday to
  Thursday and Hyperliquid's too; Hyperliquid's "1M" is 30 days from
  wherever** (3 Nov to 2 Dec 2026), so both build theirs from days
  (Kraken: about 2 years of weeks, its 720-day limit). Checked live
  (`resampled_bars_match_the_sources_own`: every exchange's days against
  its hours, OKX/Bybit/Binance/Yahoo weeks and months against ours;
  `weeks_and_months_from_days_through_the_hub`: what charts get).
  **The oldest period is left out until it's whole**
  (`resample::whole_periods`): while older history exists (`Session::
  complete` false, or a one-off fetch as long as asked for), a fetch
  starting mid-week or mid-month would build that period from its last
  days (wrong open, high, low, volume), and a stock's first fetched day
  puts its 2h/4h on the wrong grid. A listing's first period shows once
  the history's start has loaded. **Sources that serve only their newest
  bars** (Kraken, Gemini, Hyperliquid, OANDA, IBKR, Yahoo intraday) say so
  with `Provider::whole_history` = false: a short reply or an empty
  `before` from them is not the listing's start (issue #100). A new
  provider whose `latest` doesn't page back to the listing overrides it.
  Days and weeks are built only from single days (or weeks from weeks),
  never from a source's own 3D bars, which follow its own grid.
- **Coinbase lost one bar in every 300** until Dec 2026: each window
  covered 299 intervals and the next page started 300 back
  (`page_back_at_once` wants `(end - span, end]`), so bars at seams not
  on the grid went missing (days built from its hours were off). The
  cache dropped Coinbase's bars once (`whole_history`), with Kraken's and
  Hyperliquid's own weeks and months.
- **Yahoo's extended-hours bars carry stray prints** (NVDA 1h: 148 of
  12,105, wicks to 19 on 54, 306 on 219, an unadjusted ~1000 near the June
  2024 split): `yahoo::trim_bad_prints` fixes an open or close more than
  10% from agreeing neighbours, then trims wicks that far beyond the body
  and neighbours, outside regular hours only. Yahoo gives no volume
  there (0).
- Shared: `builder.rs` (`BarBuilder`: trades/prices → bars on the resampler's grid),
  `provider::{page_back, page_forward, ws_candles, get_json_with, split_pair, …}`,
  `creds.rs` (`Credentials`, `Debug` redacts). Routing in `hub::provider_for` by
  exchange prefix: `BYBIT:`, `OKX:`, `COINBASE:`, `KRAKEN:`, `BITFINEX:`, `GEMINI:`,
  `OANDA:`, `IBKR:`; US
  stocks → Alpaca and NSE/BSE → Upstox when their keys are set, else Yahoo.
  **Sources per market** (PR #127, widened Dec 2026): Settings → Data
  providers → Sources picks each market's source (`creds::Market`, settings
  `source_us`, `source_india`, `source_forex`): US stocks (NASDAQ, NYSE,
  AMEX, ARCA, BATS) Yahoo, Alpaca or IBKR; NSE/BSE Yahoo, Upstox or IBKR;
  `FX:` pairs Yahoo or OANDA. Auto (the default) is the keyed source once its
  keys are saved, else Yahoo; IBKR only when picked. A pick without its keys
  says so on the chart: no silent fallback. `hub::market_provider` serves
  charts, EXT (Alpaca and IBKR only), quotes and Settings' Test (two daily
  bars of `Market::sample`, off the UI thread, with the unsaved form).
  Explicit `IBKR:`/`OANDA:` symbols keep their own route and cache. IBKR as a
  market's source takes only the exact listing on that exchange
  (`ibkr::exact_contract`; untested live, and IBKR cuts long NSE tickers, so
  some won't be found). Remove saved keys (Alpaca, OANDA, Upstox) is staged
  until Save; switching never removes keys.
  `Provider::cache_id` keeps Alpaca (IEX/SIP), Upstox, OANDA and IBKR bars
  apart from each other and from Yahoo's. Changing
  credentials restarts open chart sessions. Quotes for non-Yahoo, non-Binance symbols
  come from two daily bars every 30 s.
- **Symbol lists (`lists.rs`, Dec 2026):** every source search keeps a list for is one
  entry in `lists::SOURCES` (name, whether it's coins, its key, its fetch). Each list is
  fetched on its own thread and stamped on its own (`symbol_list_at_v8:<name>`; bump
  the version when a list's contents change): daily, the coin lists sooner when a search
  found a new coin (a coin search with no match asks Binance's exchangeInfo for that pair
  at once, alongside Yahoo's search), and a keyed list as soon as its key is set or
  changed, and once per run. A failed list waits 30 min. The key is compared in memory
  only, never stored, and a list fetched with a key changed meanwhile isn't saved. A
  list that lands re-answers the last typed search only if it was under a minute ago.
  Sources: Binance/Bybit/OKX/Coinbase/Kraken/Bitfinex/Gemini spot, the perps,
  Hyperliquid, and OANDA. Ties prefer Binance, Coinbase, Bybit, OKX, Kraken,
  Bitfinex, Gemini; `EXCHANGE:` narrows,
  and `EXCHANGE:` alone lists that exchange (`hub::browse`: major coins first, up to 500).
- **Key checks (`check.rs`, Dec 2026):** Settings → Data providers checks every keyed
  provider that has a key when the page opens and after Save (one cheap request each, in
  parallel, off the UI thread; not in demo or headless runs) and shows what's wrong under
  its section: key refused, can't reach it (IBKR: the gateway isn't running), the IBKR
  gateway not logged in, or the service's own message. Nothing shows when it's fine.
  **A new keyed provider** gets a `check::Keyed` variant (the compiler then asks for its
  name and check), its keys in `Credentials` and the providers form, and, with a symbol
  list, a `lists::SOURCES` entry; the module comment has the steps. Saving keys also
  fetches the keyed lists at once (`hub::KEYS_CHANGED`), not at the next search.
- **OANDA in search** (PR #40): no public list, so the account's own instruments
  (`/v3/accounts/{id}/instruments`, source `oanda`, shown only while a key is set),
  classified by `type`: CURRENCY → forex, METAL → commodity, a CFD → crypto (`BTC_USD`),
  commodity (`BCO_USD`) or index (`SPX500_USD`; bond and yield CFDs have no kind of their
  own and sit here too). `oanda::instrument` cuts before the last three letters
  (`HK33HKD` → `HK33_HKD`), letters and digits only. All OANDA symbols, coins too, keep
  forex hours: OANDA's crypto CFDs trade Sunday to Friday like forex (its hours pages,
  Dec 2026). Anything else is offered as typed.
- **IBKR in search:** `IBKR:VOD` asks the gateway's `secdef/search` (only with a gateway
  set) and lists each stock listing on an exchange we know the hours of:
  `IBKR:VOD` (US: NASDAQ, NYSE, ARCA, AMEX, BATS) and `IBKR:VOD.LSE` elsewhere
  (`calendar::ibkr_venue`: venue and currency; `Market::of` gives the hours). A space in
  IBKR's ticker is a dot (`IBKR:BRK.B` is "BRK B"). Search keeps each listing's contract
  id, so the chart opens the one picked; without it `Ibkr::conid` picks the listing on
  the suffix's exchange, else the US one, else the first. Written from IBKR's docs,
  **never run against a real gateway**; the "as typed" `IBKR:X` stays as a fallback.
- **OKX gotcha:** `www.okx.com` is unreachable from some networks (it is from this
  machine); the adapter falls back to `app.okx.com` / `my.okx.com` and remembers.
- **Yahoo hosts (Nov 2026):** `provider::get_json` sends every
  `query1`/`query2.finance.yahoo.com` URL through `yahoo_get`: the host
  that answered last gets 5 s, then the other (502s after 15 s on query1
  for NSE charts while query2 answered at once); a 404 = `provider::GONE`
  ("no data for this symbol"), and `hub::is_gone(id)` remembers it so
  index boards flag members whose cached bars still serve.
- **Error wording:** `Error::Offline` says "check your internet" only when
  nothing answered in 2 min (`provider::net_ok`, set by every reply and
  websocket message); else "Couldn't reach the data service"
  (`provider::UNREACHABLE`). Both point to the proxy (Settings → General),
  since a blocked network looks the same. `Error::Down`
  names a service that's failing. The chart shows the no-signal icon only
  for `provider::NO_INTERNET`. A session's status goes `Live` as soon as a
  load succeeds.
- **Region blocks** (PR #99): HTTP 451, to REST (`get_json_refusal`) or at a
  websocket's handshake (`provider::refusal`), is `Error::Blocked`
  (`permanent()`; "doesn't serve your region", `REGION_BLOCKED`). Binance
  answers the United States so, its mirror too, so the mirror isn't asked.
  A chart session and a watchlist feed wait `BLOCKED_RETRY` (5 min) before
  asking again, so another VPN server brings them back by themselves.
  Other drops reconnect after 1 s doubling to 10 s; a stream resets that
  only after carrying prices for 10 s (`STEADY`), or a network that cuts
  it after its first price would reconnect, and reload history, every second.
- **Custom index charts:** `ExprProvider::latest` fetches members through
  `hub::fetch_cached` (the bar cache, in parallel). Live, three or more of
  Yahoo's members go together (`basket.rs`: prices in batches of 20 every
  10 s, each one's own bars in turn once a minute; one by one, 50 members
  made 300 requests a minute); the others stream and retry on a thread
  each. `expr::Latest` puts the bars together by time: a member behind
  counts at its last close, one closing late is worked into the bar it
  closed. The stream ends (with the named error) only when every member
  fails. Live check: `an_index_of_many_streams_together`.
- **Symbol search:** known symbols (exchange lists, starter, the bundled
  S&P 500 and NIFTY 500 via `overview::listed_stocks`) answer at once with
  `Event::Search { done: false }`; Binance lookups and Yahoo search run on a
  thread, one typed query at a time (the latest waits), merged answer
  `done: true` (the agent waits for it). Enter opens a shown symbol whose
  ticker or id is exactly what was typed at once; otherwise it waits for the
  network at most `ENTER_WAIT`, 3 s, then takes the highlighted row (a 1 s
  wait opened a near match, ANTHEM for "ANT", when Yahoo was slow; Dec
  2026). Each symbol's search keys (`hub::Keys`: capitals, no accents, no
  punctuation, a coin's name) are worked out once per list change, and a
  query ranks them across the cores (`in_parts`): 5–18 ms for 80,000
  symbols, was 50–110 ms. Empty query: recent picks
  per tab (`App::recent_symbols`, settings key `recent_symbols`, 40).
  Ranking (`hub::rank`): exact ticker, ticker prefix, coin names
  (`feeds::COINS`: "bitcoin"), name start, a word of the name, then
  contains, words in any order (`loose_rank`), typos last (`typo_rank`,
  1 edit, 2 from 7 letters). The dialog lifts watchlist/recent symbols
  that match from the start. Rows show price and day change (the feed's
  quote, else `Request::Peek` → `Event::Peek` for the top 14:
  Binance trading-day batch, Yahoo spark, else two daily bars), the match
  in the accent, and a star (Shift+Enter) that toggles the open
  watchlist; Tab/Shift+Tab step the kinds. Still: `search:<query>`.
  **Binance gotcha (Nov 2026):** a 400/404 from one host is final
  (`provider::get_json_refusal`): falling through to `api.binance.com`
  on Jio meant an 8 s connect timeout per unknown-coin lookup, which held
  search's Enter.
- **Binance gotcha (Oct 2026):** Jio (India) points `api.binance.com` and
  `stream.binance.com` at a dead address, so charts silently stayed on cached
  bars. Binance goes to its public market-data mirrors first
  (`data-api.binance.vision`, `data-stream.binance.vision`; same data, checked
  byte for byte), falls back to the main hosts on any failure, and remembers
  which answered (`binance::get`; depth and hotlists use it too). Connects time
  out after 8 s (`provider::agent`, `provider::websocket`). Jio also resets
  some handshakes to `api.kraken.com` (SNI); not worked around.
- Secrets: `opentern_core::secrets` (the OS keychain, service `opentern`; never on the UI thread:
  `transfer-security.md` → Keychain); Settings → Data
  providers (☰ menu) saves keys there and non-secret options (`alpaca_sip`,
  `oanda_account`, `oanda_live`, `ibkr_url`) in settings; keys load on a background
  thread at start.
- `opentern_core::calendar`: NYSE holidays and early closes by rule, NSE holidays
  as announced, up to 2027 (**add 2028's when the NSE publishes them**, late in December
  2027; 2027's Muhurat times once announced), forex Sun 17:00–Fri 17:00 NY
  (Christmas and New Year's Day aren't kept: brokers differ),
  futures by contract, crypto always open. **When a bar ends** has one answer,
  `bartime::bar_closes` (the last its market trades inside it: hours, breaks, holidays,
  early closes, EXT, the end of its trading day); the app asks through `strategy::bar_end`,
  which knows Yahoo's days for pairs are London's. Never `time + tf.millis()`. The legend shows a market open/closed dot with the next open.
- Corporate actions: `yahoo::Corporate` (dividends, splits, from Yahoo for stocks and
  funds whatever the price source) → `Event::Corporate` → D/S markers at the bottom of
  the price pane (hover for details) and the ADJ toggle (dividend back-adjustment;
  Yahoo's prices are already split-adjusted). `ChartState.adj` is saved.
  Fetched once per symbol (`hub::shared_corporate`, issue #137): every chart
  of the symbol uses that answer for an hour, and one asking while another
  fetches waits for it. Before, each chart asked (a whole daily history plus
  two earnings requests), so three intervals of one symbol sent 9 extra Yahoo
  requests per switch and Yahoo blocked after three switches in a minute.
  Only an answer is kept; a refusal keeps the last one.
- Commodities (Oct 2026): `AssetKind::Commodity`, `opentern_core::commodities()`
  (gold, silver, platinum, palladium, copper, WTI, Brent, natural gas, RBOB,
  heating oil, wheat, corn, soybeans, coffee, sugar, cocoa, cotton, cattle) named
  like TradingView's continuous contracts (`COMEX:GC1!`), served by Yahoo's front
  month (`GC=F`; `ICEEUR:BRN1!` → `BZ=F`). Hours by contract
  (`calendar::Pit`, Dec 2026, issue #171: were forex's): the daily break, the grains',
  livestock's and softs' own sessions (checked on 60 days of Yahoo's 5m bars), and CME's
  holidays (shut New Year's Day, Good Friday, Christmas; other US holidays stop at midday;
  the grains' and livestock's early closes, 13:05, are from memory). CME's coins
  (`CME:BTC1!`) trade at weekends too: `Market::Crypto`.
  **Checked 22 Nov 2026:** Yahoo's daily closes equal the official settlements
  (gold, Brent, WTI), but intraday prices are delayed (CME: ≥ 10 min on free
  data), so the legend shows "Delayed 10 min" (`hub::delayed_minutes`). `BZ=F`
  is NYMEX's Brent Last Day Financial, a cash-settled copy of ICE Brent.
  Futures ≠ spot: futures sit above spot by the cost of carry. Spot comes
  from OANDA (`opentern_core::spot_commodities()`, `OANDA:XAUUSD` …; listed
  in search only with an OANDA key; search tags rows "futures"/"spot").
  No free keyless real-time source exists for either (CME blocks and forbids
  scraping its site). Icons: our own drawings in `assets/commodities/`
  (`scripts/make-commodity-icons.py`), keyed by `opentern_core::commodity_of`.
- Not yet: Dhan/Angel One/Zerodha, Upstox's protobuf websocket, IBKR TWS socket API,
  extended-hours shading, earnings markers.

- **Daily-or-longer bars are stamped at 00:00 UTC of their local date**
  (`resample`), so read their dates in UTC, never the symbol's zone (US
  months landed a month early in Seasonality until Nov 2026; `scale.rs`
  and `seasonal.rs` do it right). Intraday bars use the symbol's zone.
- A custom index with several segments has no native 1W/1M
  (`ExprProvider::natives`): its weeks and months are resampled from its
  own days, since weights change on a day, not at a month's start.
- **Indices and rates** (Nov 2026): `opentern_core::INDICES` is the one table
  (TradingView-style id → Yahoo ticker, name, currency, zone); `yahoo::ticker` /
  `id_for` map both ways; search knows them. `calendar::Market::Exchange(Venue)`
  reads each exchange's days from `core/src/venue_days.rs` (generated by
  `scripts/exchange-holidays.py` from `exchange_calendars`, Apache-2.0:
  regular hours, lunch, holidays with names, half days and special
  sessions; rule-based exchanges to 2031, lunar ones (HK, Shanghai, Seoul,
  Taipei, Singapore) as far as announced; past `until` = weekdays at
  regular hours). Announcements the project lacks go in the script's
  `EXTRA_HOLIDAYS`/`EXTRA_SPECIAL` (KRX Constitution Day 2026, SGX's noon
  half days). Checked Nov 2026: 2026 lists against published calendars
  (Shanghai, Taipei, Seoul, Singapore) and NSE's list = the project's XBOM.
  `Market::of` checks ids for `TVC:` ones. Icons: flags
  (`assets/flags/`, flag-icons MIT, `logos::flag_of`) for non-US/India
  indices, yields and DXY; badges for the rest.
- **The Fed funds rate** (`NYFED:EFFR`, Nov 2026, `nyfed.rs`): the New York
  Fed's markets API, keyless. `…/effr/search.json?startDate=2000-07-01&endDate=…`
  gives the whole history (~6,600 days, 1.5 MB) once per run; then
  `…/effr/last/10.json`. Every caller (chart, quotes every 30 s, alerts,
  search prices) goes through one memo (`nyfed::days`) whose `next_check` asks
  only after 9:05 and 14:35 New York on weekdays (every 15 min between them
  while the previous business day is missing; 5 min after a failure). Fields:
  `effectiveDate`, `percentRate`, `targetRateFrom`/`To` (before 16 Dec 2008
  only `From`: one target), `revisionIndicator` "r". Bars: O=H=L=C, volume 0,
  UTC midnight; weeks and months resampled in the provider; no intraday
  (`nyfed::DAILY_ONLY`). `since()` returns a week extra so revisions replace
  bars. The target band (`chart::ui::target_band`) and legend "Target …" read
  `nyfed::targets()` (never fetches). `opentern_core::daily_only(id)`: step
  line instead of candles, no market dot ("Daily" tag with the source and
  terms instead), never stale, change in bp. Search aliases:
  `opentern_core::search_aliases`. Terms checked 27 Nov 2026 (page updated
  9 Jun 2023): automated access OK if it doesn't burden the site; store and
  redistribute OK for personal or business purposes; the notice
  (`nyfed::NOTICE`, kept in English) wherever it's shown; no endorsement or
  name in advertising. Live test: `fed_funds_rate_from_the_new_york_fed`.
- **Fed funds futures** (`CBOT:ZQ1!`, Nov 2026): `opentern_core::futures()`, kind
  `Futures`, Yahoo's `ZQ=F` (Yahoo's search tags it `CBT`, `id_for` maps it back).
  Tick 0.0025 (CBOT's front month), hours and the 10-minute delay like the commodities,
  the US flag as its icon, search aliases "ZQ", "ZQ=F", "fed funds futures". Before
  this, `ZQ=F` opened only as a raw Yahoo ticker (no name, wrong tick, no delay tag).
- **Stock index futures** (Dec 2026): `CME_MINI:ES1!`, `NQ1!`, `RTY1!` and
  `CBOT_MINI:YM1!` (TradingView's names) in `opentern_core::futures()`, from Yahoo's
  `ES=F` etc. (search tags them `CME`/`CBT`; `id_for` maps them back). Ticks 0.25,
  0.25, 1, 0.1; hours as the commodities' (`CME_MINI`/`CBOT_MINI` → `Market::Forex`);
  the 10-minute delay by kind. Icons: their index's badge (`logos::badge`).
- **Perpetuals** (`….P`, TradingView's name): `Binance::perp()` (fapi; its
  market streams are under `/market/ws/` since late 2026: the old `/ws/`
  path connects and sends nothing), `Bybit::perp()` (`category=linear`),
  OKX `BTC-USDT-SWAP` (volume from column 6: column 5 counts contracts;
  its book counts contracts too, turned into coins with the instrument's
  `ctVal`, `book::venues::Okx::swap`). Lists saved as
  sources `*_perp` (meta `symbol_lists_at_v2` forced a refetch). Quotes via
  per-pair streams. `Request::Funding` → legend "Funding +0.0034% 3h 11m"
  (`App::poll_funding`, once a minute). Perpetuals never get a spot
  `successor`. Open interest: see the section below.
- **Perpetuals on shares, commodities and currencies** (issue #48, Dec 2026):
  Binance lists them as `contractType: TRADIFI_PERPETUAL` (its `underlyingType`
  EQUITY, COMMODITY, FX; HK/KR/TW/CN equities and pre-IPO ones too), Bybit as
  `symbolType` stock/ETF/commodity/forex, OKX as `instCategory` 3/4/5. All stay
  `AssetKind::Crypto` (TradingView: crypto swaps; 24/7). What they follow is kept
  in the description, `opentern_core::perp_description` → "NVDA / USDT Stock
  Perpetual", read back by `perp_follows`, so it travels into watchlists; the
  logo is then the company's (`logos::us_share`), the commodity's drawing or the
  currency flags. Only US equities are tagged on Binance (others have no logo to
  find); OKX's category 3 has some non-US names that fall back to a letter.
- **Hyperliquid perpetuals** (`hyperliquid.rs`, Nov 2026; verified live by
  `live::hyperliquid_perpetuals`): everything is a POST of JSON to
  `api.hyperliquid.xyz/info` (`provider::post_json`): `candleSnapshot`
  (by start/end time; asked in pages of 4000, under the 5000 a reply holds),
  `metaAndAssetCtxs` (the list, list source `hyperliquid_perp`, and funding:
  hourly, paid on the hour), `l2Book` (the DOM, 20 levels a side). Live bars
  from `wss://api.hyperliquid.xyz/ws` (`candle` subscription, `{"method":"ping"}`
  every 30 s: it drops a connection quiet for a minute). Ids are
  `HYPERLIQUID:<coin>USDC.P` (USDC, as Hyperliquid's app names them) with the coin's own case (`kPEPE` is 1000 PEPE).
  **Only the newest 5000 candles of each interval exist** (1m ≈ 3.5 days);
  paging back stops there. Tick size isn't published: five significant
  figures, at most `6 - szDecimals` decimals, whole numbers always
  (`opentern_core::hyperliquid_tick`). The list stores the step at the mark
  price when it's fetched; after that it follows the price: `Symbol::tick_at`/
  `precision_at` work it out from the price and the lot step (`min_qty` =
  `10^-szDecimals`), and a chart (and each compared symbol) calls `retick` on
  every new bar, so the scale, DOM, paper orders and `syminfo.mintick` keep up.
- **Hyperliquid builder dexes (HIP-3)**: `perpDexs` names them (xyz, para, io,
  km…); each dex's `metaAndAssetCtxs` takes `"dex"` and names its markets
  `xyz:GOLD`. Ids put the dex before an underscore, `HYPERLIQUID:XYZ_GOLDUSDC.P`
  (a hyphen would read as a formula's minus), quoted in the dex's collateral
  (`collateralToken`, a `spotMeta` token index: USDC, USDH, USDE, USDT0).
  Candles, the stream and `l2Book` take `xyz:GOLD` as the coin; funding asks
  that dex. Search ranks them by the name after the underscore. The same asset
  can be on several dexes (NVDA on xyz and io). Kind is `Crypto` (they trade
  around the clock). Spot is still left out. Hyperliquid lists only tickers,
  so `hyperliquid::name_of` names the ones a ticker doesn't explain (SpaceX's
  SPCX, OpenAI, gold, crude oil) in the description; a US company in the
  results (Yahoo's "tesla" → NASDAQ:TSLA) brings its perpetuals right after
  it (`hub::with_hyperliquid`, by `hyperliquid::underlying`). Logos: the app
  draws what a market follows (`logos::stand_in`: gold's picture, EURUSD's
  flags, the S&P's badge, the company's logo tried on NASDAQ, NYSE and AMEX);
  private companies and crypto gauges keep a letter. Prices checked against
  spot on 27 Nov 2026 (gold 3,649.50 vs Binance's gold index 3,650.66; COMEX
  futures sit higher by their premium).
- **Delisted pairs:** Binance keeps listing pairs it stopped (status
  BREAK, e.g. XMRUSDT): `ticker/price` and `24hr` still return the last
  trade from years ago, klines end then, and a `tradingDay` batch with any
  unknown pair fails whole. Never guess a Binance pair: the exchange lists
  (refreshed daily, trading pairs only; Kraken filtered by `status`) are
  the truth. `hub::successor` moves a pair missing from its exchange's list
  to the same coin elsewhere (`Event::Replaced` → `App::pair_replaced`:
  watchlists, charts, price alerts, one note). The overview fetches
  Binance's list itself before the lists are in, bisects refused
  `tradingDay` batches, and ignores closes older than 4 days.
- **Hotlists and the crypto map skip delisted pairs** (20 Dec 2026):
  Binance's `ticker/24hr` keeps a dead pair's last day with its volume
  (CREAMUSDT stayed the top gainer at +65% for 20 months), so a pair
  counts only when it's in its exchange's list of trading pairs. The crypto
  hotlist reads Binance's, Bybit's, OKX's, Coinbase's (Advanced Trade's public
  `market/products`; the Exchange API has no all-pairs ticker) and
  Bitfinex's tickers side by side (10 s at most; a slow one is left out),
  only for exchanges whose list is in, and keeps each coin once from where it
  trades the most, at $1M a day or more (`feeds::crypto_movers`). Kraken's
  ticker has today's open, not 24 hours, and Gemini's no volume: left out.
  A pair with no successor is marked (`hub::is_delisted`, rechecked when
  lists arrive) and its legend says "Delisted"; the bar countdown shows only
  while the last bar is forming or just ended. The India hotlist reads NSE's
  NIFTY 50 list (`overview::nifty50`, weekly, bundled copy as fallback).
- **Search finds delisted pairs** (21 Dec 2026): Binance's own lists of
  pairs it stopped (`exchangeInfo?symbolStatus=BREAK`, and perpetuals not
  `TRADING`/`PENDING_TRADING`) are the sources `binance_delisted` and
  `binance_perp_delisted`, daily. `Cache::symbols` leaves them out (hotlists,
  successors and `stopped` see trading pairs only); `Cache::delisted` gives
  them to search, which ranks them after trading pairs and tags them
  "Delisted" (`hub::is_delisted`). One picked from search is opened as it is
  (`hub::keep`), not swapped for the same coin elsewhere; the swap still
  applies to saved pairs. Other exchanges aren't covered yet.
- **Logos resolve on two threads** (0.3.2): `logos` answers bundled,
  drawn (commodities, flags) and kept logos at once (`local`); only misses
  go to `NET_WORKERS` (4) `logos-net` threads. With one queue, the crypto map's 150 coins and the
  world indices' members kept bundled logos as letter circles for minutes.
- **Logo pictures are binary `.png` files** (`BUNDLED_IMAGES`, `include_bytes!`),
  never base64 in a text `.logo`: long base64 matches the leak check's API-key
  shapes. Runtime sources keep base64 only in `<workspace>/logos/`. logoapi.sh
  answers stand-ins (favicon, name tile, wordmark) with 200 + `X-Logo-Fallback`:
  treat those as no logo. Coin logos: web3icons, then cryptocurrency-icons
  (both MIT; about 240 of Binance's ~525 USDT coins). Checked and not used:
  Trust Wallet's token lists (MIT, 389 tokens, adds ~8), ErikThiart's set
  (MIT label, but "sourced from CoinMarketCap").
- Formulas: subtraction needs spaces (`AAPL - MSFT`) because `-` can be part of a
  ticker (`BRK-B`); bare tickers resolve via known symbols, crypto quote suffixes →
  Binance, else `YAHOO:`.

## Special sessions: Muhurat trading and Saturdays (0.2.11, Nov 2026)
- **Yahoo's bars skip some sessions NSE and BSE hold on holidays and
  weekends** (Muhurat trading on Sunday 8 Nov 2026 is missing from its
  daily *and* intraday bars; also 2010–2016's Muhurat sessions, 12 Nov 2023,
  the 1 Feb 2020 budget Saturday and the three 2024 disaster-recovery
  Saturdays; it has the others). Its *quotes* count them (`fulldayChange`,
  the hotlist; matched NSE for all NIFTY 50 stocks), so bar-based numbers
  disagreed with the hotlist. **Yahoo's figure was right; I first "fixed"
  the hotlist the wrong way** (reverted). Check the exchange's own data
  (by hand) before calling a reputable source wrong.
- **NSE's terms forbid fetching its files from the app** (Terms of Use,
  updated 29/10/2025, §9: no "systematic or automated data collection";
  §8: no storing without written permission, and no use "for any gaming,
  virtual trading or simulation activities", which paper trading and
  backtests are). A fill from NSE's and BSE's end-of-day files was built,
  verified to the paisa, and removed before release for this reason (the
  maintainer's call). Don't add automated NSE/BSE downloads back; a
  licensed source (a broker API the user signs up for, e.g. Upstox) is the
  way to get the missing sessions. BSE's terms weren't found. The
  overview's NIFTY 500 list fallback to `archives.nseindia.com` went with
  it; niftyindices.com (NSE Indices, own terms, not checked) and the
  bundled `nifty500.csv` remain: check their terms.
- `calendar::NSE_SPECIAL` lists every special session (date, trading
  windows, name; windows empty for old ones whose times aren't on record).
  Every date was confirmed by hand in NSE's files. `session`/`state`/
  `last_close_in` use it (breaks between windows count as closed); the
  Calendar widget shows them. **Add each new one when the exchange
  announces it** (with `NSE_HOLIDAYS`).
- **While a skipped session runs, and until the next one:**
  `yahoo::skipped_day` adds the day's bar from the quote (high, low,
  close, volume right; open = previous official close, as Yahoo gives
  none); `yahoo::OwnBar` builds intraday bars from the quote in `stream`
  while it's fresh and the exchange is in a session (or it's a weekend or
  holiday: an unlisted special session). Yahoo's own bar always wins. The
  cache keeps what it saw; Yahoo's history never gets these days, so a
  machine that wasn't running then has a gap. Indian weeks and months are
  resampled from daily bars. Indian quotes' previous close is Yahoo's
  `fulldayChange` (`quote_from`); the overview's India 1D is spark's
  `fulldayChangePercent`. `Session::upsert` inserts an older bar it lacked
  instead of dropping it. Never seen live yet: the next Muhurat session is
  the first real test.
- **Yahoo's daily history for most BSE tickers is a single bar** (SBIN.BO,
  RELIANCE.BO, INFY.BO, ITC.BO; TCS.BO fine), whatever the period asked: a
  Yahoo problem; the chart says so (see "Robustness pass").

## Pre-market and after hours (0.2.12, Nov 2026)
- As TradingView with EXT off: candles, the watchlist and every 1D stay
  on the regular session; the extended price is only shown beside it.
  `calendar::us_extended` (04:00 to the open, the close + 4 h, trading
  days only). The quote worker sends `Event::Extended` for US stocks and
  funds in `Request::Quotes` (one spark call per 20; `None` once the
  hours end); `follow.rs` adds US stocks on any chart
  (`watchlists::has_extended_hours`). `Chart::extended` /
  `extended_now()`: the legend's sun/moon (price in the tooltip) and an
  amber/blue price label and dotted line (Chart settings → Scales and
  lines, `ext_price_label`/`ext_price_line`), included in auto-scale;
  hidden with EXT on (the bars show it), except where they leave it out
  (`chart::leaves_out`: daily and longer bars, and nights without candles).
- **Name and colours** (issue #175): the session's name stands beside its icon in the
  top line (`show_session`, Chart settings → Status line → Session name). It only takes
  room nothing else needs: `title_block` with and without it must put every value on
  the same row, else only the icon shows; once gone it comes back with 24 px to spare,
  so it doesn't blink as the values change width. Each of the hours has two colours
  (Canvas → Extended hours; issue #187): `pre_market_color`, `after_hours_color` and
  `overnight_color` for the background (`ChartStyle::session_stripe`, always faint),
  `…_label_color` for the price label, its line, the icon and the name
  (`session_color`). The background's keep their names from when one colour did both, so
  a colour saved then is the background's and the label is the theme's. All six are
  `ThemeColors`: each theme keeps its own, None is the usual (the label's is
  `chart::extended_color`, whose amber is the theme's; the market overview always uses
  it). Tests and stills set `Chart::still_session`.

## Overnight (issue #150, 0.4.0, Dec 2026)
- **The session:** `calendar::Extended::Night`, 20:00 to 04:00 New York, only
  before a trading day (`us_night`); it belongs to that next day
  (`us_night_start`), so day anchors (VWAP, `study::sessions_from`) turn over
  at 20:00. Blue Ocean trades from 20:00; the exchanges themselves from 21:00
  since 6 Dec 2026. Pine's `session.ismarket` is false at night.
- **The price is Yahoo's for everyone** (`night.rs`): `v7/finance/quote` with
  `overnightPrice=true` gives it with the time it traded. Spark's
  `fulldayPrice` has it too but not when, so a stock with no trade that night
  would show its after-hours price as "Overnight": never use it at night.
  Live test: `stocks_have_an_overnight_price`.
- **Candles, EXT on:**
  - Yahoo has none (checked 24 Dec 2026, every interval and option). It's
    asked every 5 minutes at night, and as often as by day once one comes.
  - Alpaca: SIP has them from 21:00 (`NIGHTS_FROM`). A free plan (IEX) may ask
    for SIP bars 15 minutes old, so its nights come 16 minutes late
    (`nights()`, merged by `with_nights`). Blue Ocean's own feed isn't used.
  - IBKR: history with `outsideRth=true`; when that has no night bars, asked
    once more with `exchange=OVERNIGHT` (a failure is remembered 30 minutes),
    and live from `conid@OVERNIGHT` once it moves.
  - **Neither has been run against a real account**, and IBKR's part is a
    reading of its docs. Everything falls back quietly to no night bars.
- The cache dropped Alpaca's and IBKR's EXT bars since 6 Dec 2026 once (meta
  `us_nights`) so they're fetched again with the nights.
- IBKR's live bars keep to the listing's own hours (`live_hours`): EXT drew
  flat bars while shut, and EXT off cut non-US listings to US hours.

## Days Yahoo sends empty (Dec 2026)
- Yahoo lists some symbols' last session without numbers for a day or more
  (INDIASHLTR and UNOMINDA, 23 Dec 2026; 2 of 38 NSE stocks), so the day's
  change read from two sessions back (-3.7% for -1.2%).
  `Yahoo::fill_days` puts such a day together from its hourly bars:
  the last week only, one request, kept for the run. Its close is the last
  trade's, not NSE's official one, until Yahoo sends the day itself. Live
  test: `no_day_is_missing_on_the_daily_chart`.

## Candles that can't be true (issue #186, Dec 2026)
- **The cause was Yahoo's reply** (seen live, 31 Dec 2026, 06:00 UTC): from midnight New York the new
  day's row of ES, NQ, CL and GC was 0, 0, 0 and the latest price, with volume 0, and
  still an hour and a half later, though trades came. DXY, stocks, indices and yields were fine. Our `keep_forming` then
  held on to the 0 as the day's low until a row with volume came.
- **One check for every source** (`sane.rs`): `sane::Checked` goes around the provider in
  `hub::provider_for` and `extended_provider`, so history, live bars, formulas' legs and one-off
  fetches are covered, before the cache. A new source gets it by being listed in `source_provider`.
  Quotes pass `hub::possible`.
- What counts as wrong: not a number; 0 or less for shares, funds, coins and currencies
  (`Prices::Above`, by the exchange in the id: a symbol often comes as `Symbol::bare`, whose kind
  says Stock for a future); anywhere else only a 0 the candle's other prices rule out. So oil on
  20 April 2020, yields at 0 and spreads stay. Formulas, custom indices and open interest are only
  checked for not being numbers.
- **What's missing is never made up.** Yahoo's recent days get their open, high and low from their
  hours (`fill_days`, one request, asked again every 5 minutes for the day still trading). With no
  hours, and for every other source, the candle is flat at its close: a price that did trade, with
  the day there for scripts and the change. (Leaving it out would put today's price on yesterday's
  candle.) No close: no candle. A live candle keeps what was seen of it.
- High and low take in the open and close (GC settles outside the day's range on 441 of its days).
- **The right day replaces ours:** opening asks from three bars back as ever; a Yahoo daily stream asks for
  the day before the newest too, and `Session::tick` sends the series again when an older day changed.
- Saved ones were put right once (`Cache::mend_impossible_bars`): days since Oct 2026 are downloaded
  again from the first bad one, the rest mended in place.
- Early in a future's day `range=5d` has no rows at all, and spark none either: `quote_at` then asks for a month
  (`chartPreviousClose` was two sessions old, -1.4% for -0.2%).

## Robustness pass (0.2.12, Nov 2026)
- **Websockets go silent when a network dies without a close** (sleep,
  Wi-Fi change): reads only time out. `provider::Alive` pings after 30 s
  of silence and drops the connection when no pong comes within 20 s;
  every `read_text` takes one. Polling sources rely on HTTP timeouts.
- **Stale prices are said, never hidden:** `Chart::stale_for` (legend,
  5 min without the newest bar changing while `chart::steadily_open`),
  `App::stale_quote` (watchlist, by `quote_at` or a chart of the symbol),
  the overview header (`Overview::got`). Each requests a repaint every
  30 s, since a stalled feed sends nothing that would wake the UI.
- **`BarBuilder` continues the history's grid** (`phase` from the last
  bar): stocks' hourly history starts at the open, not on the hour.
- **Yahoo's daily (and weekly) history is one bar for most BSE listings**
  (INFY.BO, ITC.BO, HDFCBANK.BO, LT.BO; TCS.BO whole; intraday fine;
  checked 12 Nov 2026). `Chart::data_gap` says so, and says when a recent
  special session is missing. Don't build BSE days from hourly bars: the
  official close is the last 30 minutes' VWAP, so they'd be subtly wrong.
- **Cache:** checked once per run (`PRAGMA quick_check`), a damaged file
  is moved to `bars.db.broken`; Settings → General shows its size and
  clears it (`cache::clear`: VACUUM, then checkpoint). The workspace gets
  `backups/daily-<date>.opentern` once a day (`transfer::daily_backup`,
  7 kept, off the UI thread); the can't-open error points at them.
- Live-tested 12 Nov 2026: US closes matched Nasdaq for 33 sessions on 4
  symbols; Binance vs Coinbase median gap 0.13%.

## Empty answers and failed saves (issues #128, #130, #131, Dec 2026)
- **An empty answer is an answer, not an update.** `Session::load`, `fetch_bars_from` and
  `feeds::store_feed` keep the bars they have when a source replies with none; the cache
  is cleared for a split only once the new bars are in.
  **Bars that meet cached ones are always compared** (`history_changed`; issue #169): on
  opening, when a chart away too long scrolls back to its cache (`older`), and in one-off
  fetches. The forming bar of a longer interval is split-adjusted on every tick too
  (`shared.rs`, `forming`). `Status::Live` with no bars draws
  "No bars yet", so whatever opens a session sets `Status::Loading` itself.
- A resampled series whose days don't fill one period asks for older bars by itself
  (`Session::load`): a chart with no bars never asks.
- **Pine feeds** are refreshed by the chart whose scripts read them (`read_feeds`), with
  that chart's bar count. A feed nobody reads stays in `reqs`, idle.
- **Failed saves** go through `App::saving(Unsaved::…, result)` (`app/src/saving.rs`):
  one red card until it's all in, retried every 2 s and on exit. Never drop a store
  error for something the user made; a one-off (a template) uses `couldnt_save`, a small
  setting `App::save_value` (never `let _ = store.set_value`). Nothing
  leaves a layout whose save failed (`save_if_auto` and `save_layout_now` return false).
- **Anything saved that can't be read is kept aside** (`app/src/kept.rs`, issue #169): at launch,
  before anything loads, what doesn't read of the desks, their workspaces, watchlists, flags,
  paper accounts, custom indices, shortcuts, the Screener's and the Lab's setup is copied to
  `<key>_unreadable` (then `:2`, up to 10; never over an earlier copy), only the odd entries where
  the rest of a list reads. While a copy can't be written, nothing is saved under that key
  (`Store::keep_aside`). Once a copy reads whole its entries go back where they were, unless one
  with the same id is there (a paper account always comes back, under a free name), and the copy is emptied (the last three are only kept). A new saved
  list adds a `kept::Kind`.
- **A layout that can't be read** is said (`unreadable_layout`) and never saved over: if
  it's the only one there at launch, an Untitled one opens instead.

## Request limits and one quote worker (issue #76, Dec 2026)
A user switching coins a few times got blocked by Bybit: every
`Request::Quotes` (sent on each chart switch, since charted symbols are
quoted) restarted the quote worker, so every watched pair reconnected and
asked REST for its daily bars again, and Yahoo and keyed symbols were all
asked again at once.
- **One quote worker for good** (`hub::quote_worker`, `QuoteCmd::Set`):
  a new list changes what it follows. The same list does nothing. Yahoo's
  and the keyed providers' threads read the current list each round
  (`List`) and keep each symbol's last ask, so a symbol back on the list
  is asked for when due, not at once. `Quoter::wanted` drops a late answer
  for a symbol taken off; new formulas are worked out at once from legs
  already quoted.
- **One connection per exchange** (`pricefeed.rs`): Binance spot and
  perps, Bybit spot and perps, OKX, Coinbase, Kraken, Bitfinex, Gemini and
  Hyperliquid each get one websocket for every watched pair (`Feed`: the
  exchange's subscribe/unsubscribe messages and parsing; another
  connection only past `capacity`: Bitfinex 25, Binance futures 200).
  A new pair costs one subscribe message and one REST request for its
  previous close (`daily_snapshot`, on a thread of its own); the others
  are untouched. Binance spot uses the day's open as its base (as before)
  and asks REST only if the stream is silent for 5 s. A pair the stream
  hasn't moved for 2 min (a quiet market, a dropped subscription) is asked
  over REST, at most every 2 min; while the connection is down REST keeps
  every pair going. Prices go out at most every 250 ms per pair. Trade
  feeds (Coinbase, Bitfinex, Gemini) skip trades older than the newest
  taken. Gemini's `l2` is the only way to its trades and is heavy (≈2,500
  book messages in 30 s for BTCUSD), and BTCUSD there trades rarely (2
  trades in 30 s), so its quotes move slowly; that's the market.
  Live check 10 Dec 2026 (`exchange_quote_streams_follow_list_changes`):
  all eleven feeds streamed, and the ETH pairs joined without a pause in
  the BTC ones (Binance perps and Kraken reachable that day).
- **Every request waits its turn per service** (`limits.rs`): `fetch_json`,
  `post_json` and `get_json_with` go through `limits::wait` (spacing from
  each service's published limit, per IP, shared by charts, quotes and
  search) and `read_json` (429, 418, Bybit's 403, and bodies that mean
  "too many": Bybit `retCode` 10006/10018, OKX 50011, Kraken
  `EGeneral:Too many requests`, Bitfinex 11010). A limit pauses every
  request to that service for `Retry-After`, else 2 min doubling to 15
  (Bybit 10: its ban; it says more than 30 min may be permanent; a 403
  whose page says it's the visitor's country or region
  (`blocks_the_country`; one only mentioned isn't, issue #145) is its country block (the US and
  mainland China), read as a region block like a 451: `REGION_BLOCKED`,
  no pause; the page's wording is from reports, unverified: no blocked
  network to try). Issue #137 (Dec 2026): a Bybit ban after 3 synced
  switches of 3 charts; measured ~15 Bybit requests a switch, peak 21 in
  5 s against 600, so it came from elsewhere on that IP (a shared VPN or
  proxy exit, another app). During
  a pause requests fail at once with "{name} is limiting requests. Trying
  again in N min."; streams already open carry on and exchange feeds don't
  reconnect. Unknown hosts get a service each (per host and port).
  This replaced `provider::Cool` (Yahoo only) and `provider::Pace`.
- **A closed chart stops downloading** (`SessionHandle::stop` sets its
  flag; `limits::set_cancel` on the session's thread, passed to
  `page_back_at_once`'s threads): its next request fails with
  `limits::STOPPED`, and the session says nothing more.

**Refreshes nobody waits for** (`hub::spare`, Dec 2026; the live Screener): one budget
for the whole app and each service, a quarter of its rate (Yahoo: 20 a minute), after whatever
is queued, and nothing while a service is limiting us or in the minute after. Yahoo's price
polling slows down past 300 symbols (`yahoo_every`), so it never asks more than 30 times
a minute. `limits::needs` says which services a symbol's refresh counts against (open interest
has two: its history's and the exchange's own).

**Anything that asks for data has to hold for every provider** (the maintainer, 25 Dec 2026),
with a long list, several charts and the live Screener at once: Yahoo, the crypto exchanges,
Alpaca, Upstox, IBKR and OANDA. The keyed ones (Dec 2026; from their docs and simulated
requests, no account here to try):
- **A quota** (`Service::quota`) counts requests over a longer time. Lists, screens and
  refreshes get three fifths of it, charts (threads with a `set_cancel` flag) all of it. A turn
  more than a minute off is refused with "Trying again in N min".
- **Upstox:** 50 a second, 500 a minute, 2,000 per 30 minutes. `upstox::quotes` asks for up to
  500 instruments in one request, shared by every chart (every 2 s; 5 s once 65% of the quota is
  used; a minute while the market is shut) and by lists (30 s: watchlists, a custom index's
  members, the Screener). The previous close is `last_price - net_change`. An instrument it refuses
  (400) is found by halves and left out for an hour, then asked for on its own; one it has no
  price for falls back to daily bars. A look takes at most 24 requests (`TRIES`; the rest are found
  the next time). When everything is refused no instrument is blamed: nothing is asked for a
  minute, doubling to an hour (`Board::down`), and charts take their bars once a minute meanwhile
  (issue #169). The Market overview's Binance batches are halved on a 400 only, too.
- **Alpaca:** 200 a minute; a list of `n` is asked for every `n` seconds from 30 on (`keyed_every`).
- **IBKR:** 10 a second, 50 history requests a minute, 5 at once (`GATEWAY`, `GATEWAY_HISTORY`,
  by the gateway's path wherever it runs; `ibkr::Turns`); a list every `3n` seconds. History counts
  under both (`Service::within`).
- **Nobody holds something others need while waiting for a limit** (issue #169): `limits::wait_for`
  takes a turn (one of IBKR's four, Upstox's one shared request) and the limit's place together,
  or neither; only for the pace does it stand in line with what it holds (`IN_LINE`, 3 s), or a list
  would go before it forever. A list used to sit on IBKR's turns for up to a minute, with charts behind it.

## One Yahoo price feed (0.2.13, Nov 2026)
- **The quote worker's threads** (`hub::quote_worker`, issue #52, Dec
  2026): each source runs on a thread of its own, so a slow one never
  holds up another's prices. The exchanges' streams (`pricefeed`) send
  into one channel; the worker's own thread hands each price on as it
  arrives (`hand_on`: quote, then the formulas using it). Yahoo
  (`yahoo_quotes`) and the keyed providers (`keyed_quotes`, one each: `KEYED`)
  are asked on threads of their own; all get every polled symbol and pick theirs each
  round (`yahoo_routed`: keys can change while running). The `Quoter` is
  shared behind a mutex, never held across a request. Before this,
  Binance and the other exchanges' prices waited for every Yahoo and keyed
  request (up to 20 s each). Live check 8 Dec 2026
  (`every_source_quotes_together`): Binance every ~2 s throughout, Bybit
  and Kraken live, Yahoo every 30 s, the coin/stock formula on both legs.
- **Quotes** (`hub::YahooQuotes` in the quote worker): every Yahoo-routed
  symbol followed (`follow.rs`; a custom index brings its members) goes in
  one spark batch (20 a request), every 30 s
  while its market trades (`calendar::trading`, US incl. extended hours),
  once more after the close (`calendar::closed_between`), else every
  5 min. `Spark::quote` = regular price vs the session before (Indian:
  Yahoo's day change, snapped to the close it rounds from). The same
  spark gives the extended-hours price. **Forex (`=X`) stays on
  `Yahoo::quote`: spark rounds it to 4 decimals.** A ticker spark leaves
  out is asked on its own. Formulas/indices are recomputed once per batch.
- **A Yahoo chart's live poll** (`yahoo::poll_due`, Dec 2026): every 10 s
  while the symbol's market trades, every 5 min while it's shut. That is
  every chart session: each pane, compared symbols and the alert watcher's
  feeds (the maintainer's call; the watchlist batch stays at 30 s). Both
  this and the quote worker count as trading from 5 min before the open
  to 5 min after the close (`calendar::near_trading`, `MARGIN`).
  Keyed quotes (`hub::keyed_due`) follow the same hours at each provider's
  pace (`keyed_every`): OANDA 10 s; Alpaca, Upstox and IBKR 30 s, Alpaca and
  IBKR slower for long lists ("Request limits" above). Live check 1 Dec 2026: 30 US charts at once,
  every gap 9.6–10.7 s for 95 s, no errors.
- **Yahoo's shared pause** (`limits::YAHOO`, Dec 2026; every service has
  one now, see "Request limits" above): the first 429 on any Yahoo
  request (`yahoo_get` or `fundamentals::text`) pauses them all for 2 min
  (doubling on each block in a row, up to 15; an answer resets it),
  without trying the other host. Afterwards requests go out 0.5 s apart
  for a minute. Yahoo publishes no limits; community reports say blocks
  follow bursts and last minutes to an hour, so its requests leave at
  least 100 ms apart (issue #137: three charts asked in the same
  millisecond).
- **Yahoo leaves the forming intraday bar empty** (1m: the whole minute)
  and sends the live price as one extra point stamped `regularMarketTime`.
  `fold_now_point` starts the forming bar from that point, on the session's
  grid (only when the last bar is in the same session), and the stream's
  `keep_forming` keeps its open, high and low across polls until Yahoo's
  own bar (with volume) replaces it. Before Dec 2026 the point was dropped,
  so a 1m chart's price moved only once a minute.
- **A future's evening is the next day's** (issue #179, Dec 2026): from 18:00 New York
  Yahoo stamps the running session's daily row with the latest price's time, so its date
  is the day just over (or a Sunday). `yahoo::row_day` dates rows by the calendar for markets
  that open in the evening (`evening_market`; not `=X` pairs, London's days), and
  `quote_from` counts the change the same way. "Sundays" saved before are dropped once
  (`Cache::drop_weekend_days`).
- **Late prices** (`hub::delayed_minutes`): the newest bar is one that's over on the clock.
  `strategy::countdown_at` then counts down the interval now trading, `forming_at` keeps
  the bar open until its last prices are in, and a stream's first poll starts that much
  earlier (`yahoo::stream_from`). `every_interval_agrees_on_whether_it_trades` sweeps
  the intervals over each kind of market; add a new kind there.
  Whatever builds a candle from a quote and the clock goes by when the price traded,
  `now - hub::late(sym)`: the Screener (`Row::late`), `basket::with_price`, an index's
  members (`MemberData::late`). Streams and `OwnBar` use the source's own times.
  A quote only says when it *came*: the feed itself can stand still (all of Yahoo's
  futures did for an hour at a time on 31 Dec 2026, answering with the same old price).
  So the Screener (`Row::take_price`) puts a price on the bar it came in, never the one
  the clock has reached since, and begins a bar only with another price; flat made-up
  bars also made it refuse the real ones (`take_bars`).
- **`overview::sparks` caches each reply for 15 s**, so the overview's
  30 s prices, its full board (`2y` answers `5d`) and the quote worker share
  fetches (`overview::spark_requests()` counts them). The quote worker also
  applies any spark the overview fetched (`overview::cached_sparks`, newer than
  `YahooQuotes::seen`) at once and counts its next turn from it, so the
  watchlist and the map change together.
  In the app, `App::spread_quote` passes every quote (and a chart's newer
  price) to the overview's tiles (`Board::quote`) and hotlist rows, so a
  symbol shows one price everywhere. The India hotlist uses `overview::sparks`.
  The other way: `share_board` (after overview prices or a board) and
  `share_hotlist` (a new hotlist) write symbols the feed doesn't cover
  (`Follow::has`) into `App::quotes` and on to the other view; covered
  ones take the table's price instead.
  Crypto hotlists rank by Binance's rolling 24 h change (only the price is
  shared there).
  Every charted symbol is in the quote subscription (not only US stocks).
  The crypto exchanges' pairs share one connection per exchange
  (`pricefeed`, above). Upstox's list goes in one quote request; Alpaca and
  IBKR use `daily_quote` a symbol at a time (Alpaca's free plan allows one
  websocket, the chart's). Charts still poll
  their own bars (spark has no volume or intraday bars).
- **Who is followed** (`crates/app/src/follow.rs`, 0.4.0): one place decides it on every
  logic pass, for the whole app and all its windows (`tend_quotes`, one `Request::Quotes`):
  what's on screen (the watchlist or flag list showing, the charts, the Indices tab), plus
  paper trades, alerts and what the agent asked for. A symbol that leaves the screen is
  followed for a minute more (`LINGER`). **A new panel that shows prices adds itself to
  `desk_watches`; a price that may be off screen is read with `App::quote`**, which gives
  none once it could be stale. `tend_charts` puts the chart of a desk that shows none to
  sleep until something reads it (`chart_used`).
- **Index members are live:** `App::indices_quote` → `MemberData::quote` puts each member's
  quote on the daily bar of the session it's from (`calendar::bar_day`: the last session's
  out of hours; currencies and futures by the date) and keeps the close it's measured
  against (`prev`), so 1D is the watchlist's. An auction's price before the open counts
  for no day. A price whose close before isn't the history's (a split, a day it lacks) is
  held until that member's bars were asked for again (`odd`). The board, the weights, the
  map, Compare and the list all read the one board (`index_now`), and the index's 1D is
  its members' by weight.
- **What the indices ask for** (`tend_indices`, on the logic, once a second or when data
  came in): every index's members while the tab shows somewhere, else only the indices
  followed (a chart, a watchlist, an alert), without fundamentals unless weights are due.
  Bars and fundamentals once a day (`due`), 8 and 3 at a time. Weights are settled once
  per pass, however many answers came (`unsettled`).
- **New weights reach everything:** `expr::customs_changed` tells the quote worker to read
  the formulas again (it compared ids only, so an index kept its old weights until the
  list changed), and `App::reweighed` starts its charts, comparisons and alert feeds over.
- **Members in different currencies** weigh what their caps are worth in the first one's
  (`exchange`, by `FX:` pairs' last daily close; pence count as pounds), and the index's
  ratios add up the same way. `IndexDef::exchanged` marks weights set so: older ones get
  new weights once, their level kept.
- **Index numbers are incremental** (Nov 2026; 63 indices of 575 stocks
  froze the app ~1 s per price). `Indices::refresh`: each member's
  `MemberData::{hist, stamp}` (from `Indices::touch`) says what changed;
  `MemberCalc` keeps its RSI/SMA state over closed days (`Steps`, the
  built-ins' own `ta::Rsi`/`ta::Sma`, so the numbers are theirs) and only
  adds today's step; `IndexCalc` keeps the index's series and redoes only
  from its newest day (`index_series_from`) unless the definition
  (`IndexDef::fingerprint`) or a member's history changed. Stale indices
  run side by side on rayon. Boards are `Arc`s (no per-frame copies).
  P/E and EV/EBITDA follow the live price from the one Yahoo took them at
  (`Fundamentals::price`, `at_price`). An index has no history while a member
  it holds today is loading (it ended years back). Tests: `incremental::live_prices_give_what_a_full_rebuild_gives`,
  timing `indices_timing` (ignored).
- The overview's 3-min full rebuild runs only while its market trades, plus
  once after the close.
- Live check (ignored; run while US stocks trade): `cargo test -p
  opentern-data --test live yahoo_quotes_are_batched -- --ignored --nocapture`.

## Splits in cached prices, index tick boxes (0.2.7, Nov 2026)
- **The cache kept pre-split prices** (it only ever appended), so a split
  read as a crash in 1M/3M returns. Every top-up now asks from three bars
  back (`hub::overlap_start`); if a closed cached bar's close moved > 2%
  (`history_changed`), the series is cleared and downloaded again. Both
  chart sessions and `fetch_once` (screener, indices, Seasonality, feeds).
  `yahoo::split_adjust` (applied in `Session::series` once corporate
  events are in) adjusts splits a source hasn't yet: only when the price gap
  across the date matches the ratio and the ratio is ≥ 1.2 (or ≤ 1/1.2).
  **Yahoo lists Indian bonuses as splits, and not always the whole action**
  (Bajaj Finance's June 2025 1:2 split + 4:1 bonus shows as 2:1, prices
  adjusted ×10), so never adjust by ratio alone. Markers read "Split or
  bonus" on NSE/BSE.
- **Yahoo sometimes adjusts a split only part of the way back** (Dec
  2026): TRENT's 4 Jun 2026 3:2 bonus is adjusted from 1 Jan 2026 only, so
  its daily bars drop ×1.5 that day and show no gap on the date (also
  CONCOR, GPIL, MOTILALOFS on 1 Jan of their split year; ANANTRAJ 2006).
  When the date shows no gap, `split_adjust` (`partial_adjustment`) looks
  back up to a year for an overnight gap within 3% of the listed ratio
  (ratios ≥ 1.25 only) and divides the bars before it. It does nothing
  if a jump *back* by the ratio sits anywhere from that year to a week
  past the date: Yahoo has one-day bad prints at ×2 or ×½ (M&M and TCS
  28 Jul 2005, VEDL 13 Oct 2004, L&T 27 Sep 2006, the day before its
  split) that must stay as they are. Checked against every NIFTY 500
  stock's whole Yahoo history: only those five change.
- **A US half day's closing auction is a bar of its own on Yahoo** (13:00 New York, with
  the day's volume that evening, none by the next day). `drop_close_prints` drops any US
  bar that starts at the close; elsewhere only one without volume. Cached ones went once
  (meta `us_early_closes`).
- **Yahoo ends intraday replies with a "now" point** (time =
  `regularMarketTime`, flat, no volume, off the grid). `fold_now_point`
  moves the last bar with it when it falls inside it, or right at its end
  outside the session (the closing print: the last bar ends at the
  official close, like the quote), and drops it anywhere else (kept, it
  also hid a skipped session from `OwnBar`, which then never built a
  bar). Yahoo's weekly and monthly bars do the same with today's whole
  day (a bar of its own, the week ending yesterday), so weeks and months
  are built from daily bars for every Yahoo symbol. Before Nov 2026 it was kept as a bar; the cache drops those once
  (meta `yahoo_now_points`). **In pre-market and after hours (EXT) the
  point isn't at `regularMarketTime`**: that stays the last regular
  trade's (seen live, AMZN 18 Dec 2026), and Yahoo's extended-hours bars
  have no volume at all. There the point is the flat bar off the grid,
  and the grid restarts at each session's start (hourly bars run 9:00,
  9:30, 10:30 … 15:30, 16:00 New York). Before Dec 2026 every poll left
  one as a bar of its own in EXT series (issue #15); the cache drops
  those once (meta `ext_now_points`).
- **Yahoo's hourly bars are adjusted by the listed split ratio only**:
  Bajaj Finance's 16 Jun 2025 hourly bars jump ×5 (daily ones are fine).
  `Yahoo::chart` asks `events=split` and runs `split_adjust`, which takes
  the listed ratio when the gap matches it, else a clean gap (a whole
  number or half, ≥ 2×, within 3%) on the split date. Cache meta
  `bars_version` 2 cleared every cached bar once.
- **Custom indices chain-link** (`indices::chain`, `IndexDef::chain` =
  `CHAIN`; older saves are rebuilt on load): the first segment holds the
  members whose prices start by t0 (the oldest first bar), and each
  other member joins in a new segment from the first
  common day after its first close (weights set at that close, level
  kept). `IndexDef::off` (tick box) leaves a member out. Any toggle =
  `IndexDef::rebuild` (segments cleared, rebuilt by `settle`), so past
  rebalances are rebuilt with today's shares. While any index has no
  segments, `poll` fetches members even with the tab shut (else its chart
  says "no longer exists"). Board: History column (`span_label`, "+"
  when `BARS` = 10,000 cut it short). Agent: `custom_index`
  `include`/`exclude`. **The per-member "Index starts" choice is gone**
  (Nov 2026, after 0.2.8; the maintainer disliked every label for it):
  every index reaches back to its oldest member, as NSE's do. Saves with
  the old `start` list are read once, cleared and rebuilt (`migrate`);
  `start` is never written. Don't bring the choice back unless asked.
- **Index math (audited Nov 2026):** new weights start on `start` and
  are set at `link`'s anchor = the last day before it the old weights
  valued (never a day lost or doubled); a member with no bar on a day
  another traded counts at its last close (`index_series` and the hub's
  `expr::combine_segs` alike; plain formulas still join strictly); index
  ratios weight each company by the slice held (`units ÷ shares`), with
  earnings = cap ÷ P/E (net income for loss-makers); 1M/3M are calendar
  months back from the last close.
- **Yahoo statement figures are in `financialCurrency`** (Infosys: USD)
  while caps are in the listing's; `fundamentals::parse` converts at the
  rate the P/E implies (no positive P/E: left out) and recomputes
  EV/EBITDA (Yahoo's mixes the two: 976 for Infosys).
- **Overview sector change** = change of the sector's total cap:
  weights are caps at the period's start (cap ÷ (1 + change)),
  `overview::weighted`.

## B3, Brazil's exchange (Nov 2026)
- Ids are `BMFBOVESPA:<ticker>` (TradingView's prefix); Yahoo serves them as
  `<ticker>.SA` (`yahoo::ticker`; search replies with exchange `SAO` map back
  in `id_for`), 15 minutes late. The Ibovespa was already `BMFBOVESPA:IBOV`
  (`^BVSP`, in `INDICES`). Sessions and holidays: `Venue::SaoPaulo`. B3
  follows New York's clock: 10:00–18:00 while the US is on standard time,
  10:00–17:00 during US summer time (`Venue::regular`, `us_summer`).
- **Yahoo's intraday B3 bars stop at 17:00 all year** (checked 30 Nov
  2026): in the US winter the last hour (17:00–17:55 and the closing call)
  is missing, so intraday volume falls short of the daily bar and the last
  5-minute close can differ from the daily close (PETR4, 26 Nov: 42.53 vs
  43.19). Daily bars are complete. Nothing to fix on our side.
- `opentern_core::b3`: `EXCHANGE`, `TIMEZONE`, `symbol()` and `symbols()`, a
  bundled list (`b3_list.rs`, ~140: Ibovespa members, the most traded ETFs,
  FIIs and BDRs) that search knows without the network. It's generated by
  `scripts/b3-symbols.py`, which checks every ticker on Yahoo and takes
  Yahoo's name; rerun it when the Ibovespa changes (tickers get renamed:
  ELET3 → AXIA3, EMBR3 → EMBJ3).
- **Yahoo's search misses some B3 tickers its charts have** (BOVA11 and other
  ETFs): hence the list, and `BMFBOVESPA:<ticker>` typed in search asks
  Yahoo for B3 listings only, then Yahoo's chart for that exact ticker
  (`Yahoo::b3_listing`), so only real tickers are offered. Search results include the odd
  lot (`PETR4F`) and Yahoo's `M`/`Q` variants; exact tickers rank first.
- Yahoo's B3 short names are padded columns ("PETROBRAS   PN      N2"):
  whitespace is collapsed. Search ranking ignores accents (`unaccent`), so
  "ITAUSA" finds "Itaúsa S.A.".
- Dividends and splits come through `corporate()` like US stocks; earnings
  aren't asked for (`earnings::applies` leaves B3 out).
- Onboarding has Brazilian Markets (PETR4, VALE3, ITUB4, BBAS3, BBDC4, B3SA3,
  ABEV3); Phosphor has no real sign, so its tile shows "R$". Not yet: a B3
  board in the Overview, B3 hotlists, logos for B3 companies.
- Verified live by `live::yahoo_b3`.

## Proxy (Dec 2026, issue #36)
- `opentern_core::net`: `route()` picks Direct or a proxy: the one typed in
  Settings → General → Proxy (`dialogs/proxy.rs`; moved from Data providers in
  Dec 2026, as it covers every connection) (settings key `proxy`, its password in the keychain
  as `proxy-password`) always; else the computer's (`ALL_PROXY`/`HTTPS_PROXY`/
  `HTTP_PROXY`, then `scutil --proxy`, GNOME's `gsettings`, Windows' Internet
  settings via `reg query`; looked up every 5 min) while it answers. Down means
  two TCP probes in a row failed (`DOWN_AFTER`; one is a proxy restarting);
  a verdict stands 30 s, or 3 s after a failure, and `route()` never waits
  for one (a stale verdict is asked again in the background; a proxy never
  asked yet counts as up). Reaching the proxy for a tunnel counts as a
  probe; a proxy that answers but refuses one site (CONNECT 403) is still
  up, or an office proxy blocking one exchange would send everything around
  it (PR #99). A typed proxy that doesn't answer is not bypassed (it may be
  there for privacy). `http://` (CONNECT) and `socks5://`/`socks5h://`; the proxy
  resolves host names (blocked sites' names are often answered falsely).
- HTTP: every agent starts from `net::agent_builder()` (it also overrides ureq's
  own env proxy, which had no fallback); long-lived sources hold
  `provider::Shared`, which derefs to the agent for the current route, so a
  change applies at once. Anything else that keeps an agent uses `net::Kept` (logos), and a
  library that connects by itself `net::forward` (email). A proxy that can't be built or
  read leads nowhere, never direct. Every way to start calls `dialogs::proxy::apply_saved`
  before its hub (the app, `--daemon`); the updater's `gh` gets the relay below. Not
  covered: what a Python script downloads itself. Live streams: `provider::websocket` dials through
  `net::dial` (CONNECT or SOCKS5 handshake, then TLS). IBKR's gateway on this
  machine, and anything on localhost, goes direct; a gateway elsewhere uses `Shared`.
- UI: never blocks on a check (`system_now`, `answering_now` ask in the
  background). `proxywatch.rs`: a thread asks every 10 s (`net::check`) and wakes the UI only when the answer changes; the frame then shows
  or clears a red notice (`App::notify_alert`/`clear_alert`, key "proxy"): typed
  proxy down = "nothing loads", the computer's = "connecting directly". It stays
  until put away or the proxy answers; put away, it's back only after the next stop.
- **The agent CLIs** (`claude/proxy.rs`, `core/src/relay.rs`): with a proxy set
  (typed, or the computer's), each CLI the panel starts gets `HTTPS_PROXY`,
  `HTTP_PROXY`, `ALL_PROXY` (both cases) = `http://opentern:<token>@127.0.0.1:<port>`
  and `NO_PROXY` = this machine (plus the computer's own exceptions, only for the
  computer's proxy). The relay speaks HTTP to them (Claude Code has no SOCKS; Codex's
  is partial) and `net::dial` onward, so it follows `route()` and the real proxy's
  password stays in the app. Hardening: binds 127.0.0.1 only, Basic token compared in
  constant time (407 without), CONNECT and absolute `http://` only (path-only onward,
  proxy headers dropped, `Connection: close`), 16 KiB heads, 15 s to send one, at most
  128 connections, one shared relay (`relay::shared`, a `Weak`) that stops when the
  last `Lease` (held by each CLI's session or short-lived command) goes. A typed proxy
  with a relay that won't start points the CLI at a dead port: no quiet direct path.
  Checked (Dec 2026) with the real CLIs, throwaway homes and made-up keys
  (`claude::proxy::tests::real_clis_go_through_the_relay`, ignored): Claude Code and
  Codex reached their APIs only through it (`ss` showed no other connection). agy
  went through it too, but **it finds the real sign-in even with a throwaway HOME and
  no D-Bus**: a test run sent one real "hi" on the account, so agy is out of that test.
  Its leak check was done once by hand (4 Dec 2026, a throwaway account, one "hi"):
  all 97 TCP connections of agy and its helpers went to the relay (`ss`, matched by
  an env marker). UDP (QUIC, DNS) wasn't watched. Tests: `net::tests` (both handshakes against fakes) and
  `provider::proxy_live` (ignored: Yahoo and a Binance stream through an in-test
  forwarding proxy; a dead typed proxy fails; a dead computer proxy goes direct).

## Turnover (PR #58, Dec 2026)

- `Bar::quote_volume`: the traded value in the quote currency, `None`
  when the source doesn't give it (cache column `qv`, nullable).
- Exact from Binance (kline column 7, stream `q`), Bybit (`turnover`),
  OKX (column 7, `volCcyQuote`, spot and swaps), Kraken (`vwap ×
  volume`, REST and stream) and Alpaca (`vw × v`; live trades add
  `price × size` through `BarBuilder::with_turnover`). Coinbase,
  Hyperliquid, Yahoo, Upstox, OANDA and IBKR give none.
- Resampling and the brick chart types (Renko, Kagi, Line Break, P&F)
  sum it only while every part has it; otherwise `None`.
- The Volume indicator's Show turnover falls back to hlc3 × volume
  where a bar has none, and the legend says "Turnover (est.)" when
  the newest bar has none.
- The cache dropped BINANCE/BYBIT/OKX/KRAKEN bars once (meta
  `turnover`) so their history comes back with it. US stocks weren't
  dropped (Yahoo can't give old intraday bars again), so an Alpaca
  chart's older cached bars stay estimated.

## Bitfinex and Gemini (Dec 2026)
Added as plain exchanges after reading their terms (9 Dec 2026): both allow
personal use and analysis, and storing and copying the data for it; neither
may go into an index or benchmark (so no aggregated prices; AGENTS.md).
Bitstamp was left out: its site terms forbid collecting its prices by
automated means. **KuCoin was left out too** (the maintainer, 11 Dec 2026;
Terms of Use updated 29 Oct 2026, no separate API or data terms): they grant
no personal use, and Art. 91 bans "systematically obtain[ing] the content
of the Platform" to create "databases" without written permission, and
"collect[ing] and us[ing] … prices". It also lists the US and others as
Restricted Locations (Art. 17). Add it only with KuCoin's written
permission.
- **Bitfinex** (`bitfinex.rs`): candles `[time, open, CLOSE, HIGH, LOW,
  volume]`, newest first, 10,000 a request back to the listing; 30 candle
  requests a minute (`PACE`, 2 s). Bitfinex says "UST" for USDT and writes
  `tAAVE:USD` when a side isn't 3 letters: tickers say USDT, no colon
  (`symbol`, `ticker_of`). Prices have 5 significant digits, so a pair's
  tick comes from its last price (`tick_at`; the list uses `tickers`).
  Live bars are built from the `trades` channel's `te` messages on the
  forming bar from REST: its `candles` channel updated a daily bar none in
  75 s.
- **Gemini** (`gemini.rs`): candles are finished bars only (a minute shows
  10–45 s after it ends, an hour or day once over), no paging (a day of 1m,
  ~a year of 1D), and the candle stream sends one a minute. So the forming
  bar is folded from its finished 1m candles (`fold`; Gemini's minutes add
  up exactly to its hours, checked 23/23) and live trades from the `l2`
  subscription carry on from the end of the newest minute (the first `l2`
  message's 100 latest trades cover REST's lag). Its list needs one
  details request per pair (tick, base, quote) at 120 a minute: ~3 min,
  daily, on the lists' thread; more than 3 failures fail the list, since a
  missing pair counts as delisted.
- **Books:** see `docs/notes/strategies.md` → Order flow. Live: 60 s, 0
  resyncs (Bitfinex's checksum every few seconds).
- **Coinbase fix found on the way:** asked for a candle window past now,
  Coinbase now returns bars from the future; `Coinbase::window` clamps to
  now and drops them.

## Open interest (Dec 2026)
Asked for by the GHOST Market State Reader (issue #78), which reads
TradingView's OI tickers. A perpetual's open interest is a ticker of its own,
TradingView's name: the perp's id and `_OI` (`BYBIT:BTCUSDT.P_OI`;
`opentern_core::oi_perp`, `open_interest`). `oi.rs` serves it (routed first in
`provider_for`); the bundled Open Interest indicator draws the chart's one
(below).
- **Terms (read 10 Dec 2026):** Bybit's API terms (no reselling or
  repackaging), Binance's (personal or internal use), OKX's API agreement
  §9.4 (personal use; no redistribution, no "aggregator") and Hyperliquid's
  (reasonable rates) all allow it for each user's own fetching. **No combined
  OI across exchanges**, for the same reason as no aggregated prices
  (AGENTS.md); a user's own script may add them up.
- **Units as TradingView's** (so scripts written there convert the same):
  Binance and Bybit in the coin, OKX and Hyperliquid in dollars
  (`oi_in_usd`); the symbol's currency says which.
- **Sources:** Bybit `/v5/market/open-interest` (5m–1D, back to 2020, 200 a
  request); Binance `/futures/data/openInterestHist` (5m–1D, last 30 days, 500
  a request; its own limit, `limits::BINANCE_FUTURES_DATA`); OKX
  `/api/v5/rubik/stat/contracts/open-interest-history` (5m–1D, latest 1,440
  each, `oiUsd`; `limits::OKX_STATS`); Hyperliquid: only now
  (`metaAndAssetCtxs`, `openInterest × markPx`).
- **Bars:** a bar opens at the reading at its start and closes at the next
  bar's (`to_bars`); the forming one closes at the open interest now. Months
  come from days.
- **Recorded:** what has no history (1m everywhere, all of Hyperliquid) is the
  live reading, polled every 30 s while followed, and the cache keeps it.
  `Provider::recorded()`: the cache is never thrown away for being behind
  (tops up at most 5,000 bars back), and a reading (O=H=L=C) goes into the
  bar it falls in (`oi::observe`, in `Session::tick`/`load` and
  `fetch_bars`), keeping its open.
- **Left out of:** price feeds (`feed_of`: watchlists ask for its daily bars),
  order books, spot `successor`, Binance's spot batch in `peek`, lot sizes.
- **Search:** "BTC OI", "SOL open interest" or `BTCUSDT.P_OI` lists the OI of
  the perps found (`oi_query`).
- **Scripts:** `feeds.rs` uppercases the exchange prefix, so TradingView's
  `"Binance:BTCUSDT.P_OI"` works.
- **Checked live** (`open_interest_from_each_exchange`): Bybit and
  Hyperliquid. Not from here: Binance's futures host is blocked on the Jio
  network, and OKX's www host too, while its other hosts answer the history
  endpoint with an empty list (the current value works, so an OKX OI chart
  records). Rerun on another network.

## What a market is about (`asset.rs`, Dec 2026, from PR #120)

One place says what any symbol is about; don't strip quotes by hand anywhere
else. `asset::coin(sym)` is a crypto market's coin, upper case: the
symbol's own `currency` first, then its description's base when the ticker
starts with it, then `opentern_core::split_quote(exchange, ticker)`; then
`1000`/`10000`/`1000000`/`1M` (and Hyperliquid's `k`) come off, and
XBT/XDG become BTC/DOGE. `asset::underlying(sym)` is what a perpetual or
token follows: a US share (`UsShare`), a commodity, index or currency pair
(`Listed`, its description the plain name) or something unlisted (a
private company, a gauge). News, logos (`stand_in` is a thin adapter), the
overview's tiles and the related-pairs lookup all read these.

- **One quote list** (`core::split_quote`), longest match wins. FDUSD, BUSD
  and TUSD count only on Binance: elsewhere `ARBUSD` is ARB in dollars and
  `DOTUSD` DOT (before, Coinbase asked for `AR-BUSD` and Kraken's stream
  for `AR/BUSD`). `provider::split_pair` takes the exchange.
- `Symbol::bare` marks every exchange in `CRYPTO_EXCHANGES` as crypto, not
  only Binance.
- News for a market that follows something is that thing's news (Yahoo and
  Google for TSLA, "Gold price", the S&P 500's); an unlisted one is searched
  by name. Forex news searches the pair ("EUR/USD").
- Search ranking's quote preferences (`hub.rs`) and the overview's
  USDT-only lists are about choosing pairs, not reading them: left as they
  are.

## Long lower-timeframe feeds load newest first (Dec 2026)

A study that reads a lower interval (Cumulative Volume Delta: ~75 pages of
1-minute bars for a 15m chart) waited for the whole history. `feeds.rs` now
asks for a short newest part as well (`first_look`: `LEAD` bars when the whole
is over `LONG`), shows that, then swaps in the whole. Strategies still wait for
the whole, or their trades would change. Binance spot pages come several at
once (`page_back_at_once`, 2 weight each, through `limits`); **perpetuals stay
one after another** (10 weight a page, near their 2,400 a minute). Measured on
BTCUSDT 15m: newest in 0.7 s, whole in 6.5 s (`volume_delta_loads_soon`,
ignored); it was about 30 s.

## Footprints (Dec 2026)
`data/src/footprint.rs`: what was bought and sold at each price inside each bar. **Exact or
nothing** (the maintainer): only exchanges whose trades say who started them, and a bar
with a minute missing gets none. So no stocks (Alpaca's and IBKR's trades don't say).
- Kept per minute and price tick in `bars.db` (`prints`; sums in hundred-millionths), so any
  interval from 1 minute to 1 day and any row size come from one download. About 600 MB
  at most, oldest days dropped; Clear price cache empties it.
- **Past days: the exchanges' daily files.** Binance `data.binance.vision` (spot times in
  microseconds, perpetuals in ms), Bybit `public.bybit.com` (spot and perpetuals have
  different columns), OKX `static.okx.com` (a day runs 16:00 to 16:00 UTC; perpetuals count
  contracts, × `ctVal`). Downloads have their own agent without the 20 s limit
  (`provider::download`).
- **Today and the newest minutes: trades by the page** (Binance, OKX, Kraken), up to an
  hour at a time. **Bybit lists only its latest trades**, so today's earlier bars stay
  candles until its file is out the next day.
- **The minute being traded** is asked for every 1 to 5 s, carrying on from the last trade's
  id; a gap drops that minute rather than guess. Kraken's `since` repeats the last trade:
  the id tells them apart.
- One look downloads at most 400 MB and 1,500 pages; scrolling further back starts again.
- `footprints_add_up_to_the_bars` (live, ignored) compares with the exchanges' own candles:
  Binance spot, Kraken, Bybit spot and perpetuals match on every bar (19 Dec 2026);
  Binance perpetuals too, files and trades API (21 Dec 2026), but **their candles
  aren't exact**: Binance's own 1m perpetual klines and aggTrades differ by a few fills
  a minute (up to 0.3%), so the test allows 0.1% there and the footprints keep
  following the trades. Binance perpetuals allow 2 trade pages a second, so they're
  paged 10 minutes at a time (`Source::span`), not an hour, or a busy pair shows
  nothing for over a minute. Not checked live: OKX's trades API (no route from this
  network); its files' columns are in `every_exchanges_files_read`.
