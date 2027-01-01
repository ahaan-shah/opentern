# Notes: shipping, releases, website

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## Phase 14: repo, CI, packages, screenshots

**Phase 14 (started 16 Oct 2026, the maintainer's go):** `ahaan-shah/opentern`
   on GitHub, **public since 21 Oct 2026** (v0.1.2, the maintainer's go after a
   full history scan for secrets and personal data: clean). CI runs leaks, `cargo audit`, fmt, clippy
   and tests on Linux, plus clippy and tests on macOS 15 and Windows
   (since 0.2.5). Pushes that only change Markdown or `docs/` (except
   `docs/scripting.md`, compiled in) skip `ci.yml`; the leak check is its own
   `leaks.yml` and runs on every push. `release.yml` on a `v*` tag builds Linux x86-64 +
   ARM64 tarballs (`scripts/package-linux.sh`), a universal macOS `.app` as
   `.dmg` + `.zip` (`scripts/bundle-macos.sh`, ad-hoc signed, not notarized),
   Windows x64 + ARM64 zips and an Inno Setup installer
   (`scripts/package-windows.ps1`, `packaging/windows/opentern.iss`; never
   change its AppId), plus `SHA256SUMS`, `install.sh` (Linux) and `install.ps1`
   (Windows). Asset names are a contract with the updater. Building on Linux doesn't need
   `libdbus-1-dev` since 0.4.2: D-Bus is zbus, in Rust. The file dialogs (`rfd`) open
   `libdbus-1.so.3` while running, with zenity when it isn't there, so the binary doesn't
   link to it either.
   `THIRD-PARTY-LICENSES.txt` (`scripts/third-party-licenses.py`; re-run after
   dependency or asset changes) ships in every package and in the binary
   (`opentern --licenses`).
   The updater falls back to the `gh` CLI on a 404 (private repo) for the check
   and the download, and now **requires** SHA256SUMS. Settings → About: logo,
   version, Check for updates, the automatic-check toggle (on launch, then every 6 hours). Screenshots (README
   and website) are `site/media/*.webp`: demo data, taken with `OPENTERN_STILL`
   plus `OPENTERN_STILL_NOINPUT=1` (ignores mouse and keys, so no stray
   crosshair or typed keys), a fresh `--data-dir` per shot, `theme:<name>` for
   the theme deck; 2160x1350 grabs scaled to 1880x1175 WebP. Release history is
   in `CHANGELOG.md`. The macOS and Windows builds have been tested on a real
   Mac and PC and work. Website shots
   of a tiled window: a temporary Hyprland rule floats new opentern windows
   at 1080x675 (`hyprctl eval 'otShot = hl.window_rule({ name =
   "opentern-shot", match = { class = "^opentern$" }, float = true, size =
   {1080, 675}, move = {17, 59} })'`, then `otShot:set_enabled(false)`); grab
   only after `hyprctl activewindow` shows your own pid; `widget:none` closes
   the side panel. Still to do: notarizing the macOS app.

## Updates and the install lines (0.3.6)
- **The updater never waits without a limit** (`update::Limits`): 10 s to
  connect (ureq shares it across a host's addresses, so one that doesn't
  answer falls through to the next), 30 s for a response, and downloads in
  2 MB HTTP ranges with 90 s each, a stalled or dropped piece asked for again
  from the byte it got to (four tries without progress). Before 0.3.6 there
  were no limits: one of GitHub's four download addresses not answering on the
  maintainer's network held each request for Linux's ~2 min TCP timeout, and
  the bar sat at 100% while `SHA256SUMS` was fetched. Tests: `update::tests`
  (a local server that stalls, drops, ignores ranges, never answers) and
  `live_release_download` (ignored; the real release through GitHub's redirect).
- Steps (`update::Step`) show in Settings → About and on the update pill in the title row; a
  failed install is `Phase::Retry` with the reason in words
  (`updater::reason`) and Try again. Work folders of interrupted updates
  (`.opentern-update-<pid>` beside the binary) are cleared on launch.
- **`install.sh`**: curl with `--connect-timeout 10 --retry 4 --speed-limit
  1024 --speed-time 30`; a download or unpack that can't be saved in
  `$TMPDIR` (a full `/tmp`, or a per-user quota) moves to the cache folder;
  curl's exit codes are said in words. **`install.ps1`**: the same logo, bar
  and ticks when `$Host.UI.SupportsVirtualTerminal` (ASCII source: the logo's
  characters come from `[char]` codes, since 5.1 reads a saved copy in the
  code page; never write `` `e `` before a word, it's ESC in PowerShell 7);
  plain lines and a thrown error otherwise. 30 s timeouts per request,
  four tries, `%LOCALAPPDATA%` when the temp folder is full, `SHA256SUMS`
  required. CI's `installers` job runs both for real on every push (Linux with
  a 1 MB temp folder).
- `bundle-macos.sh` sizes the `.dmg` itself: `hdiutil`'s own guess fell short
  once the app grew (0.3.5's first tag).

## Website
**Screenshots (all retaken 31 Dec 2026, but `overview`, which still matched: 24 Dec):** demo data in a workspace whose
`scripts/` holds `scripts/site-shots/trend_rider.pine` (a Supertrend strategy with an
EMA filter and ATR stop and target; its inputs give the Lab something to vary, and it
calculates on every tick so the legend shows its values) and `volume_profile.pine` (a
profile drawn with boxes, POC tagged), a fresh folder per shot (no saved layout, or
studies double up). A floating 1280x800 window on ws10 (a Hyprland rule with `float`,
`size = {1280, 800}`, `workspace = "10 silent"`), `OPENTERN_STILL_NOINPUT=1`, grabbed
with `grim -T`, then `magick -strip -resize 1880x1175 -quality 86` to WebP. Stills:
- home and themes: `script:trend_rider.pine,script:volume_profile.pine,add:macd,workspaces,widget:watchlist,theme:<Name>`
  (`home-dark` is Tern Dark, `home-light` Tern Light, the rest `themes/`). The other
  shots have `widget:none`, except the agents' and the desks'.
- Four features on a desk of their own, so desks show up across the page (the
  maintainer, 24 Dec 2026; the rest stay on TernDesk): `script:trend_rider.pine,desk:write,open:trend_rider.pine`
  (`editor`), `script:trend_rider.pine,desk:lab,lab:heatmap` (`lab`),
  `symbol:NASDAQ:AMD,desk:screen,screener-run:BIGTECH` (`screener`) and `desk:markets`
  (`overview`). `overview:us:1Y,analysis:all` on TernDesk is `overview-charts`. No Hotlists in a picture: their demo prices don't match the rest.
- desks: `script:trend_rider.pine,desk:trade` (`desks`), `script:trend_rider.pine,desk:hold`
  (`desk-builder`), and `desk:agent,open:trend_rider.pine` with Claude's turn below
  (`desk-research`).
- `text,favbar,alert-lines`, `position` and `fib:levels` without the strategy in the
  folder; `tab:strategy r,max` with it on the chart; `grid-mix,script:trend_rider.pine`;
  `symbol:NSE:RELIANCE,tf:1D,tab:seasonality,max,season-years:12`.
  In Settings, never show the Folders rows (their paths would leak).
- `tab:indices,max`, and the Screener's above, from a database with
  sample indices in the setting `custom_indices` (each with its `mark`: icon and colour).
  Open the Indices tab on it once first: an index not built yet has no card in the Screener.

**The agent section** has a tab per agent with its logo (`site/media/agents/`: Claude's
Simple Icons mark in its colour, OpenAI's Simple Icons glyph inline so it
follows the theme, Antigravity's lobe-icons mark; trademarks credited in the
footer; OpenCode's tab is its wordmark alone, light and dark sets swapped by
the page's theme, never with its logo or name beside it; 14 px tall to match the tabs' text,
under OpenCode's 21 px minimum, the maintainer's call) and a shot each,
`agent-<claude|codex|antigravity|opencode>.webp` (`agent.webp`, the README's and the
tour's, is Claude's): `widget-w:400,agent:<name>,claude:<msg>`
(+`claude-model:<exact id>` for Claude) with `OPENTERN_CLAUDE` / `OPENTERN_CODEX` /
`OPENTERN_AGY` / `OPENTERN_OPENCODE` pointed at a throwaway stand-in that speaks that
CLI's protocol and calls Opentern's real tools (over HTTP to the app's MCP server for
agy and OpenCode), so the screen shows real work: Claude writes and backtests
`trend_rider.pine`, Codex draws a Fib and a 1%-risk long from the last pullback,
Antigravity marks support and resistance from swing points, OpenCode (on a local
Ollama model) makes a desk for day trading and sets alerts at yesterday's high and low.
Each is caught with the agent's cursor at work (the maintainer, 28 Dec 2026): grab a frame
about every 0.2 s from launch and pick one, as the cursor fades a few seconds after the
last step (`agents-cursor.sh` beside the stand-ins).
OpenCode's stand-in must also answer `opencode models` (else the panel asks to sign in)
and `opencode api model.list|provider.list|model.default`, and give `name: "execute"`
with the script in an update on its steps. Codex's shot runs with an empty `CODEX_HOME`
so the user's own config doesn't show. Keep the stand-ins out of the repo; the last
set is in the git-ignored `video/shots/site-2026-12/` on the maintainer's machine.
**Link previews:** `site/media/card.png` (1200x630 PNG; X won't show a WebP
card) is the `og:image`/`twitter:image` with `twitter:card =
summary_large_image`. It's rendered from `scripts/site-shots/card.html` (site fonts, Tern
Dark colours, the home shot) with `chromium --headless --hide-scrollbars
--window-size=1200,630 --screenshot`; remake it when the home shot changes.
**Launch video (25 Dec 2026):** `site/media/opentern-launch.mp4`
is the web encode (0:49, 1080p60, ~36 MB: `-c:v libx264 -preset slower -crf 23
-profile:v high -level 4.2 -pix_fmt yuv420p -x264-params aq-mode=3 -c:a aac
-b:a 160k -movflags +faststart -map_metadata -1`; at CRF 26 the green gradients
turn blocky). It's the hero
on the site: `preload="none"`, the home shot in the page's
theme as its poster (`site.js` swaps it; 16:10 in a 16:9 frame, cropped at
the bottom), a play button until it starts, then the browser's controls. The master (CRF 14, ~235 MB, over GitHub's
100 MB limit) stays outside the repo. It's made in the git-ignored
`video/throughline-4/` (start with `video/README.md`); no company
or index logos in it beyond the app's own screens, by the maintainer's choice.
`site/` (static: `index.html`, `style.css`, `site.js`, fonts, `media/`) in
Spotsie's style and Opentern's theme colours, published by `pages.yml` to
https://ahaan-shah.github.io/opentern/ on pushes touching `site/`. Install lines
must match `install.sh` / `install.ps1` and the README.

## Releasing (only when asked; same as Magpie and Spotsie)
0. **Every fifth release, ask the maintainer whether to run a whole-app code
   review first** (their rule, 25 Dec 2026; the others go without asking). Next
   time to ask: the fifth release after 0.4.1 (0.4.6 if the numbers run on);
   move this on once asked. Only on a yes: review the entire app (not just the
   diff since the last tag), fix what it finds (into `## Unreleased`), report,
   and stop until they've looked and say go. On a no, carry on.
1. Bump `version` in `Cargo.toml` (workspace) and every `opentern-* = { version
   = … }` path dep in `crates/*/Cargo.toml`, README's `OPENTERN_VERSION=`
   example; `cargo update -w`.
2. **What's new notes**: an entry for the version at the top of
   `whatsnew::RELEASES` (a test fails without it). A small release gets up
   to 4 points; a big one gets more, one for each headline feature (the
   maintainer, Nov 2026: 0.3.8's four left out Indicators on indicators and
   the Fed funds rate). Order them by how big and useful each is. Then the
   `CHANGELOG.md` entry (`## X.Y.Z (date)`; if there's a `## Unreleased`
   section, rename it and check it covers everything since the last tag): a short plain summary, then New /
   Changed / Fixed / Removed, each item leading with a bold user-facing result.
   The release notes are cut from it (the publish job fails without one). Never
   placeholder notes.
   Released around Christmas or New Year? Their cards can come back, New Year's with that
   year in candles (`charts-ui.md` →
   Festive cards).
3. **Exchange holidays (yearly, and when an exchange announces next
   year's):** `uv run --with exchange_calendars scripts/exchange-holidays.py`,
   add one-off announcements to its `EXTRA_*` lists, check the diff of
   `venue_days.rs`; add NSE's new year to `NSE_HOLIDAYS` by hand.
   If dependencies or bundled assets changed: `python3
   scripts/third-party-licenses.py`. Run `cargo audit` (CI fails on advisories).
4. **Rust:** CI and the release builds use a pinned version, the one Arch
   has (`dtolnay/rust-toolchain@…` in `ci.yml` and `release.yml`), so a new
   lint shows here first. After a system update, if `rustc --version` is
   newer, raise all five together and run clippy before pushing.
   Then fmt / clippy / test / `scripts/check-leaks.sh`, plus the cross-checks
   against second sources (`cargo test -p opentern-data --test crosscheck --
   --ignored --nocapture --test-threads=1`: US closes = the consolidated tape's (Alpaca SIP; set `ALPACA_KEY` and `ALPACA_SECRET`, skipped otherwise) to the cent,
   Binance vs Coinbase, NSE vs BSE listings, old prices pinned). Then commit, push `main`, and
   **wait until every CI job is green on that commit** before tagging
   (CI covers Linux, macOS and Windows since 0.2.5). Also look at the
   annotations of the last CI and Release runs (`gh run view <id>`) for
   runner-image deprecation notices: 0.2.5's first tag hit a scheduled
   macOS 14 brownout (GitHub retired it 2 Nov 2026) and its macOS job
   was cancelled before it started. Images are pinned; move `ci.yml` and
   `release.yml` together when one is announced for retirement.
5. `git tag -a vX.Y.Z -m "Opentern X.Y.Z" && git push origin vX.Y.Z`; watch
   `release.yml` with `gh run watch`. A `workflow_dispatch` run builds every
   platform without publishing (do one after changing packaging).
6. Don't install the new version locally (`install.sh` or otherwise) unless
   the maintainer asks.
**Gate before step 5 (tagging): the maintainer tests it** (their rule, 24 Nov 2026):
   build (`cargo build --profile fast`), open it for them on workspace 10
   (see `CLAUDE.local.md`), and wait for their go. Skip only when they
   say so, and even then suggest they try it first.
   **Once it's out:** in `docs/ideas.md`, move the next version's items to
   `todo.md` (and rename its "Next release" heading), delete that version's
   heading and add a new empty one at the end.
7. Asset names are a contract with `install.sh`, `install.ps1` and
   `update::asset_name`. Don't rename them.
