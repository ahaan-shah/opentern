<div align="center">

<img src="packaging/linux/opentern.svg" width="128" alt="Opentern icon">

# Opentern

**A fast, local-first market analysis terminal.**

TradingView-style charts, TradingView's built-in indicators, Pine Script®-compatible
scripting (plus Python, Luau, JavaScript and TypeScript), backtests with
TradingView's Strategy Report, alerts, paper trading and a coding agent beside
the chart. It's for analysis: it never places real orders. A native Rust app for Linux, macOS and Windows, with no account and no
telemetry. Your data stays on your computer.

[Website](https://ahaan-shah.github.io/opentern/) · [Install](#install) · [Features](#features) · [Scripting](#scripting) · [Your data](#your-data) · [Discussions](https://github.com/ahaan-shah/opentern/discussions)

<sub>────────────────<br>Made by Ahaan&nbsp;&nbsp;<a href="https://x.com/ahaanfrfr"><img src="site/media/x.svg" height="9" alt="X"></a><br>────────────────</sub>

<img src="site/media/home-dark.webp" alt="Opentern: a chart with a Supertrend strategy, a volume profile and MACD, the watchlist beside it and a row of workspaces on top" width="900">

</div>

## Features

**Laid out like TradingView.** Drawing tools on the left, symbol and interval in
the top bar, widgets on the right, and the Editor, Strategy Report and
Paper Trading along the bottom. Traders already know where everything is. It just
opens faster and asks your computer for less.

<img src="site/media/desk-builder.webp" alt="Building a desk: the agent held over the left side, with the charts, a watchlist and the Editor already on it" width="900">

**Or build your own desk.** Open a blank desk and drag in what you use: the charts,
the Editor, the agent, a watchlist, the order book, the Strategy Report and more.
Each panel snaps where you hold it, and one dropped on the middle of another shares
its tabs.
- Change it any time: drag a panel by its tab to move it, drag the gaps to resize,
  double-click a tab to fill the window with it, and collapse what you don't need for now.
- Make as many as you like, say one for day trading and one for writing strategies.
  Each has its own workspaces, and `Ctrl Alt PageDown` goes to the next.
- Open a desk in a window of its own, for a second monitor. It comes back there the
  next time you start Opentern.
- Or ask the agent to make one for you.

<table>
<tr>
<td><img src="site/media/desks.webp" alt="A desk for day trading: a chart with its Strategy Report, a watchlist and the order book"></td>
<td><img src="site/media/desk-research.webp" alt="A desk for research: Claude Code, the chart and the Editor side by side"></td>
</tr>
</table>

**Charts.**
- Candles, hollow candles, bars, line, line with markers, step, area, baseline,
  columns, high-low, Heikin Ashi, Renko, Line Break, Kagi, Point & Figure and, for crypto, footprint.
- Any interval, including custom ones like 7m, 45m or 2h, with scroll-back history.
- Log, percent and locked scales. Compare or overlay other symbols, or chart a
  formula like `BTCUSDT/ETHUSDT`.
- **Workspaces:** a row of tabs at the top of each desk, each its own set of charts
  (symbol, interval, indicators, grid), open panels, Editor files and agent chat.
  Only the one shown loads, so many stay cheap. `Ctrl Tab`, `Alt 1` to `9`, `Ctrl T` and `Ctrl W`, as in a browser.
- Up to 8 charts in one layout, with symbol, interval, crosshair and time kept in
  sync. Drag the edges between them to resize, and `Alt Enter` shows one alone.
- Bar replay: pick a date and play the market forward bar by bar.
- 40 drawing tools in TradingView's groups: trend lines, Fib, pitchfork, channels,
  Elliott waves and harmonic patterns, long/short positions, measures, anchored VWAP
  and volume profiles. Drawings are saved per symbol. Star your favourites for a bar of their own over the chart.
- Logos for coins and companies, as on TradingView.

<img src="site/media/position.webp" alt="A Long position sizing the trade from the account and the risk" width="900">

**Plan the trade on the chart.** Long and Short positions work out the quantity
from your account size and risk, and show what the stop risks and the target
wins. Pick your own Fib levels, write text along a line or inside a box, size and
turn it, and save a drawing's style as a template. Your price alerts can show as
lines you drag to move. Ctrl+click or box-select several drawings to move,
colour or delete them together.

<table>
<tr>
<td><img src="site/media/drawings.webp" alt="Text along a trend line, a demand zone, alert lines and the favourite drawings toolbar"></td>
<td><img src="site/media/fib.webp" alt="A Fib retracement with its Levels panel open"></td>
</tr>
</table>

**102 of TradingView's built-in indicators**, written in Rust from Pine-exact `ta.*`
primitives, so they match TradingView's numbers. They keep TradingView's default
inputs, styles, colours and levels, with settings dialogs, saved defaults and
indicator templates (star one to keep it in the top bar). They include the Volume
Profile family, Ichimoku, SuperTrend, Zig Zag, Auto Fib and Pivot Points.

<img src="site/media/report.webp" alt="The Strategy Report for a Supertrend strategy" width="900">

**Backtests checked trade for trade against TradingView.** On BTCUSDT 1D, with
TradingView's rules, every trade, the net profit, max drawdown and profit factor
agreed with its Strategy Report to the cent. Margin calls work like a real
broker's by default, or exactly like TradingView's (Strategy settings → Margin calls).
- A broker emulator with TradingView's fill rules: next-open fills, the intrabar
  path for stops and limits, pyramiding, brackets, margin, commission and slippage.
- The Strategy Report has TradingView's tabs and metric names: Overview,
  Performance, Trades analysis, Risk/performance ratios, List of trades and
  Properties. The List of trades exports to CSV.
- Entry and exit arrows on the chart with "Long +1" labels, as TradingView draws them.
- The **Strategy Lab**: a grid, random or Bayesian optimizer with a heatmap,
  walk-forward analysis, Monte Carlo and portfolio backtests across a watchlist or an index.

<img src="site/media/agent.webp" alt="Claude Code beside the chart, after writing a strategy and reading its Strategy Report" width="900">

**An agent beside the chart.** If you use [Claude Code](https://claude.com/claude-code),
OpenAI's [Codex CLI](https://github.com/openai/codex), Google's
[Antigravity CLI](https://antigravity.google/docs/getting-started?tab=cli) or
[OpenCode](https://opencode.ai), ask it to write a strategy, explain an indicator
or read your backtest. It sees the chart, writes scripts in your scripts folder,
checks they compile, puts them on the chart and reads the Strategy Report. It can do
the rest of what you do here too: draw, set alerts, run the screener, build an index
or arrange a desk. Add
the agents you use in Settings → Agents (the panel shows only those) and switch
any time; each keeps its own chats. With more than one Claude Code or Codex
account on your computer, pick which one it uses. Opentern starts the CLI already
on your computer, so it uses your own sign-in and plan. Opentern has no key of its
own, and nothing runs until you send a message. OpenCode also runs local models
(Ollama, LM Studio and others), so a chat can stay on your computer.

<table>
<tr>
<td><img src="site/media/editor.webp" alt="A desk for writing strategies: the Editor, the Strategy Report and the chart"></td>
<td><img src="site/media/lab.webp" alt="A desk for optimizing: the chart, the Strategy Report and the Strategy Lab's heatmap"></td>
</tr>
<tr>
<td><img src="site/media/multi.webp" alt="Four charts in one layout: BTCUSDT, ETHUSDT, SPY and NIFTY"></td>
<td><img src="site/media/screener.webp" alt="A desk for screening: an index and its members in the Screener, a chart and a watchlist"></td>
</tr>
</table>

<img src="site/media/indices.webp" alt="A custom Nifty Auto index: its own numbers, then every member's" width="900">

**Your own indices.** Pick any stocks, or a whole watchlist, and Opentern
builds an index the way NSE builds its own: weighted by free-float market cap
(or full market cap, or equally), starting at 1000, and rebalanced on 1 April
and 1 October without the level jumping. Give it an icon or an emoji in any colour,
and chart it like any symbol, with indicators and alerts. Its board shows the index's returns, P/E, EV/EBITDA,
revenue growth, margins, returns from a month to a year, RSI and moving averages, then every member's, as a
colour-coded table or a treemap. **Compare** puts all your indices side by side.

<img src="site/media/overview.webp" alt="A desk for the markets: the S&P 500 as a heatmap, a watchlist and the calendar" width="900">

**Overview.** One click beside the theme switch swaps the charts for a
heatmap of a whole market: the S&P 500, the NIFTY 500 or the 150 most traded coins.
Tiles are sized by market cap (coins by 24-hour volume), grouped by sector and coloured by the day's
change, or the week's, month's, quarter's, six months', year to date or year's. Click a
sector to zoom in, click a tile to open its chart. Your watchlists and the
agent stay beside it.

**Seasonality.** See how the chart's symbol did in every month of every year,
with a slider to pick the years and a count of rises and falls per month.

<img src="site/media/seasonality.webp" alt="Twelve years of monthly returns for RELIANCE" width="900">

**Paper trading.** Several simulated accounts with market, limit, stop,
stop-limit, trailing and bracket orders. Trade from the chart by dragging an
order's tag, or from the Order flow ladder.

**Alerts.** Alerts can watch a price, a drawn line, an indicator plot or a
script's `alert()`. They reach you as a desktop notification with sound, a
webhook, Telegram or email, and can keep running when Opentern is closed, even
after a restart. On US stocks they can watch the extended hours too.

**Markets.**
- **Crypto:** Binance, Bybit, OKX, Coinbase, Kraken, Bitfinex and Gemini. Free and live,
  most with deep history (Kraken and Gemini serve only their latest bars).
  Perpetual futures on Binance, Bybit, OKX and Hyperliquid too, with their funding
  rates, plus Hyperliquid's gold, oil, forex, index and stock perpetuals.
- **Indices worldwide:** the S&P 500, Nasdaq, Dow, Nikkei 225, FTSE 100, DAX, CAC 40,
  Euro Stoxx 50, Hang Seng, KOSPI, ASX 200, TSX, Ibovespa and more, plus US Treasury
  yields, VIX, India VIX, the MOVE index and the dollar index (Yahoo, free).
- **The Fed funds rate:** the US effective federal funds rate (EFFR), daily since
  July 2000, with the Fed's target range as a band behind it. From the Federal
  Reserve Bank of New York, free; search "fed funds".
- **NYSE and NASDAQ (stocks, ETFs), plus forex and commodities:** Yahoo by default, delayed.
  Add your own Alpaca, OANDA or Interactive Brokers keys for live data. US stocks show
  their pre-market, after-hours and overnight prices.
- **NSE and BSE:** Yahoo by default, or Upstox with your own keys.

**Symbol search** finds a symbol however you type it: by ticker, by company or
coin name ("bitcoin"), with words in any order ("NSE VIX"), and with a typo or two.
Each result shows its price and today's change, and a star adds it to your
watchlist without leaving the search.

Exchange calendars for fifteen exchanges (the US, India, London, Frankfurt, Paris,
Zurich, Tokyo, Hong Kong, Shanghai, Seoul, Taipei, Singapore, Sydney, Toronto and
São Paulo), dividends and splits are built in. Everything is free until you
choose to add a paid provider.

**Themes in pairs.** Six dark themes, each with a light partner: Tern Dark and
Tern Light, Midnight and Daylight, Tokyo Night and Tokyo Day, Mocha and Latte,
Graphite and Snow, Ember and Paper. The moon and sun button switches to the other
one of the pair, with a crossfade. Candles, the canvas and volume take the theme's
colours, and colours you set yourself are kept for the theme you set them in.

<table>
<tr>
<td><img src="site/media/themes/graphite.webp" alt="The Graphite theme"></td>
<td><img src="site/media/themes/snow.webp" alt="The Snow theme"></td>
</tr>
<tr>
<td><img src="site/media/themes/tokyo-night.webp" alt="The Tokyo Night theme"></td>
<td><img src="site/media/themes/tokyo-day.webp" alt="The Tokyo Day theme"></td>
</tr>
<tr>
<td><img src="site/media/themes/ember.webp" alt="The Ember theme"></td>
<td><img src="site/media/themes/paper.webp" alt="The Paper theme"></td>
</tr>
</table>

**Everything else.**
- 9 interface fonts.
- In English, German, Spanish, French, Portuguese, Swedish, Russian, Hindi, Japanese and Simplified Chinese.
- A screener over any of your watchlists or indices, with 1-week to 1-year
  performance, a small chart for every row, and columns and filters from any
  indicator or script.
- Watchlists with sections, laid out like TradingView's, plus hotlists (crypto,
  NYSE · NASDAQ and NSE · BSE), news, a calendar, order flow (depth of market) and an
  object tree.
- Named layouts, chart templates and indicator templates, all of which you can
  export and import as JSON.
- Opentern updates itself: a quiet **Update available** appears at the top right,
  and nothing happens until you click it.

## Install

### Linux & macOS (one line)

```bash
curl -fsSL https://raw.githubusercontent.com/ahaan-shah/opentern/main/install.sh | sh
```

What the script does on each platform:
- **Linux:** installs `opentern` into `~/.local/bin`, and adds a desktop entry and
  icon so Opentern shows up in your app launcher. x86-64 and ARM64.
- **macOS:** installs `Opentern.app` (universal, Apple Silicon + Intel) into `/Applications`.

The script checks every download against the release's `SHA256SUMS`. To pin a
version, set `OPENTERN_VERSION=0.4.1`.

Or download `Opentern-macos-universal.dmg` from the
[latest release](https://github.com/ahaan-shah/opentern/releases/latest), open it
and drag Opentern into Applications.

The app isn't notarized yet. If macOS refuses to open it the first time, go to
System Settings → Privacy & Security and click **Open Anyway**, or run
`xattr -dr com.apple.quarantine /Applications/Opentern.app`.

### Windows (one line)

In PowerShell:

```powershell
irm https://raw.githubusercontent.com/ahaan-shah/opentern/main/install.ps1 | iex
```

This installs Opentern just for you (no admin prompt) into
`%LOCALAPPDATA%\Programs\Opentern` and adds it to the Start menu, on x64 and
ARM64 PCs. To pin a version, run `$env:OPENTERN_VERSION = "0.2.3"` first.

Prefer a regular installer? Download
[`Opentern-windows-setup.exe`](https://github.com/ahaan-shah/opentern/releases/latest/download/Opentern-windows-setup.exe)
and run it. It isn't code-signed yet, so SmartScreen may say "Windows protected
your PC". Click **More info**, then **Run anyway**.

### NixOS (community)

On NixOS, you can use a flake made by a community member. To try Opentern
without installing it:

```bash
nix run github:weissmall/opentern-flake
```

To keep it installed, add the flake to your system or Home Manager setup;
[its README](https://github.com/weissmall/opentern-flake) shows how. It uses
our release files as they are and picks up new versions within a day. Update
it through Nix, not from inside the app. We don't maintain it, so report
problems with the flake itself on its repo.

To try changes before they're released,
[another community flake](https://github.com/JakeHPark/nix-opentern) also builds
the latest code from `main`. Its `opentern-dev` package keeps its own workspace,
apart from the released app's. We don't maintain this one either.

### Other downloads

The [latest release](https://github.com/ahaan-shah/opentern/releases/latest)
also has portable archives (`.tar.gz` for Linux x86-64 and ARM64, `.zip` for
Windows x64 and ARM64) and the macOS disk image.

**Uninstall:** on Linux and macOS, run the install line with
`sh -s -- --uninstall` in place of `sh`. On Windows, use **Settings → Apps**.
Your workspace is kept either way.

## Scripting

Every language runs on the same bar-by-bar engine with Pine's semantics: history
references like `close[1]`, persistent state, and a forming bar that recalculates
on every tick. So a script plots the same way whatever it's written in.

| Language | How it runs |
|---|---|
| **Pine Script® v5/v6** | A native Rust engine. Covers `ta.*`, `strategy.*`, `request.security`, drawings, arrays/maps/matrices, types, methods and libraries |
| **Python** | Your own interpreter, in a separate process, with the `opentern` SDK (pandas welcome) |
| **Luau** | Embedded and sandboxed, with instant startup |
| **JavaScript / TypeScript** | Embedded QuickJS, sandboxed |

Scripts live in your workspace's `scripts` folder. Write them in the built-in
editor or in your own: the chart reloads when you save. A script that fails
shows a plain error with the line number in its legend row, and never takes the
app down. See [docs/scripting.md](docs/scripting.md) for the Python, Luau and
JS API. Scripts others have shared are in
[Community scripts](https://github.com/ahaan-shah/opentern/discussions/categories/community-scripts).

```pine
//@version=6
strategy("MA cross", overlay=true)
f = ta.ema(close, input.int(9, "Fast"))
s = ta.ema(close, input.int(21, "Slow"))
plot(f, "Fast", color.blue)
plot(s, "Slow", color.orange)
if ta.crossover(f, s)
    strategy.entry("Long", strategy.long)
if ta.crossunder(f, s)
    strategy.close("Long")
```

## Keyboard

The shortcuts are TradingView's, and most drawing tools have one. The full list
is in Settings → Keyboard shortcuts, where you can change any of them.

| Keys | Does |
|---|---|
| Type anywhere | Symbol search |
| Type a number | Change the interval (`5`, `45`, `4h`, `D`) |
| `/` | Indicators |
| `Alt T` · `Alt H` · `Alt V` · `Alt C` · `Alt F` | Trend line · horizontal line · vertical line · cross line · Fib retracement |
| `Alt Shift R` | Rectangle (the other tools are `Alt Shift` and a letter) |
| `Alt L` · `Alt P` · `Alt U` | Log · percent · auto scale |
| `Alt A` | Create an alert |
| `Alt R` | Reset the chart view |
| `Alt S` | Save a snapshot |
| `Alt M` | Overview |
| `Ctrl Alt H` | Hide all drawings |
| `Ctrl T` · `Ctrl W` · `Ctrl Shift T` | New · close · reopen a workspace |
| `Ctrl Tab` · `Alt 1`…`9` | Next workspace · go to one |
| `Alt` + arrows · `Alt Enter` | Move to the chart beside · show the active chart alone |
| `Ctrl Alt PageDown` · `Ctrl Alt PageUp` · `Ctrl Alt N` | Next desk · previous desk · desk in a new window |
| `Shift F` | Full screen |
| `Ctrl Z` / `Ctrl Y` | Undo / redo |
| `←` `→` | Step one bar |
| `Delete` · `Esc` | Delete the selected drawing · cancel |
| `Ctrl V` (agent panel) | Paste an image from the clipboard |
| `Shift Enter` (agent panel) | New line in a message |

On macOS, use `Cmd` instead of `Ctrl`.

## Your data

Everything stays on your computer. There's no account, no sign-in and no
telemetry. Opentern only goes online for the market data providers you use, a
check for a new release on GitHub (you can turn it off in Settings), symbol
logos (also optional), and the agent CLI you choose, when you send it a message.
The Fed funds rate comes from the New York Fed (`markets.newyorkfed.org`), only
while it's on a chart, in a watchlist or in an alert, a few times a day.
The Overview, while it's open, also fetches the S&P 500 and NIFTY 500
member lists (weekly).
Sending your setup to another computer (Settings → Export and import) stays on
your local network and is encrypted. Opentern listens for nearby devices only
after you've paired one, answers only devices you've trusted, and Import →
**Findable by trusted devices** turns that off.
API keys are kept in your system's keychain, never in a file.

| | Linux | macOS | Windows |
|---|---|---|---|
| Workspace | `~/.local/share/opentern/` | `~/Library/Application Support/dev.opentern.opentern/` | `%APPDATA%\opentern\opentern\data\` |

The workspace holds the database (settings, layouts, drawings, alerts, paper
accounts and the bar cache), your scripts and your agent chats. To move to
another computer, copy the folder.

Want to look around first? `opentern --demo` opens a workspace of its own with
made-up prices. It doesn't go online and doesn't touch your real data.

## Building from source

```bash
git clone https://github.com/ahaan-shah/opentern.git
cd opentern
cargo run --release
```

Rust 1.89+ is required. On Linux you also need the usual GUI libraries (on
Debian or Ubuntu: `pkg-config libdbus-1-dev libxkbcommon-dev libwayland-dev
libgl1-mesa-dev libgtk-3-dev`). For day-to-day work, `cargo run --profile fast
-- --demo` builds quicker.

### Opentern Dev (Linux)

`scripts/dev-install.sh` builds your checkout and installs it as **Opentern Dev**,
next to the released app: `~/.local/bin/opentern-dev` and an entry in your app
menu. It's a separate app: its own workspace (`~/.local/share/opentern-dev`), its
own saved API keys, and it never updates itself. Run the script again to replace
it with a newer build; `scripts/dev-install.sh --remove` takes it away (its
workspace stays). The install command above always installs the released app,
with its own updates.

Opentern Dev is built from your copy of the code. Usually that's the same as the
latest release; if `main` has changes that aren't released yet, you get them early.

## License

[MIT](LICENSE). Indicators ported from MPL-2.0 Pine scripts stay MPL-2.0 file
by file, with their authors credited in [docs/indicators.md](docs/indicators.md).
The licenses of everything Opentern includes are in
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) (`opentern --licenses`).
Emoji are [Twemoji](https://github.com/jdecked/twemoji), CC BY 4.0.

**Scripts and agents run on your computer.** Python scripts run in your own
Python interpreter with the same access to your files, network and computer as
any program you start; Opentern doesn't sandbox them. The agent panel starts
Claude Code, Codex, the Antigravity CLI or OpenCode, which can read and write files, run commands and run
scripts on your computer, within the permissions you give it (Ask first or
Auto). Read a script before you run it, and only give an agent the access you'd
give any program. Opentern holds back Python scripts that arrive in an imported
workspace until you run them by hand, but it can't tell whether a script is
safe. As the [license](LICENSE) says, Opentern comes with no warranty, and you
use scripts, agents and their results at your own risk. Nothing in Opentern is
financial advice.

**The Fed funds rate** is the New York Fed's data, not ours: the MIT license
covers Opentern's code only. The Effective Federal Funds Rate is subject to the
Terms of Use posted at [newyorkfed.org](https://www.newyorkfed.org/privacy/termsofuse).
Source: Federal Reserve Bank of New York. The New York Fed is not responsible
for its publication in Opentern and does not endorse it; Opentern is not
affiliated with the New York Fed.

Pine Script® and TradingView® are trademarks of TradingView, Inc. Claude and the
Claude logo are trademarks of Anthropic. OpenAI, Codex and the OpenAI logo are
trademarks of OpenAI. Google, Antigravity and the Antigravity logo are trademarks of Google LLC. OpenCode and the OpenCode logo are trademarks of Anomaly. Opentern is an independent project, not affiliated with or
endorsed by any of them.
