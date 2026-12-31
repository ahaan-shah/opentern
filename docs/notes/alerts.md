# Notes: alerts, background alerts, earnings, EXT

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## Phase 8 (done): alerts
- `opentern_engine::alerts`: `Alert` (price / drawn line / study plot / script),
  `Op` (crossing, up, down, greater, less), `Freq` (only once, once per bar, once per bar
  close, every time ≤ 1/s), `Watch::feed` (pure, tested). DB v4: `alerts`, `alert_log`
  (latest 2,000).
- `app/src/alerts.rs`: evaluated every frame but only fed new (value, level, bar)
  triples; price alerts work for any symbol with a price (chart or quotes), plot alerts
  need the study on the chart; line alerts follow their drawing; script alerts
  (`alert()`, `alertcondition`) fire only for alerts newer than when they were armed
  (deduped by bar time and message). Fired → log, a notification (its card pops up; `notes.rs`), and a
  delivery thread: desktop notification (`notify-rust`; Windows: `tauri-winrt-notification`
  directly, for its dismissed event), the sound (`sound.rs`), webhook (JSON or text
  body; logs only the host), Telegram (bot token in the OS keychain,
  service `opentern`; chat id in settings `telegram_chat_id`; the message is
  `telegram_text`, in Telegram's HTML: a dot (green up, red down, orange either), a
  headline saying what happened, a blank line, then label: value rows
  (now, today, exchange, interval, list), each as inline `<code>` so they line up
  with no box or copy button (the maintainer's pick; `<pre>` and quotes looked heavy);
  today's change only when the app has the symbol's quote (not in `--daemon`); then
  the person's own message: design "E1", picked by the
  maintainer on 21 Dec 2026). Nothing is sent when
  `OPENTERN_HEADLESS` is set.
- **New alerts start with the last new one's "Notify me" choices** (the maintainer, 21 Dec
  2026): `NotifyChoices` (notification, sound, tone, repeat, webhook URL, Telegram,
  email) is kept under the setting `alert_notify` when the dialog creates an alert
  (`App::remember_notify`; editing doesn't), and `App::last_notify` starts the dialog's
  new alerts and the agent's (`alert_from`) with it. A Telegram or email no longer set
  up starts off, and the dialog still shows its "Set up … in Settings → Notifications"
  line (`AlertForm::not_set_up`). Not in export files (it can hold a webhook URL).
- UI: Create/Edit alert dialog (Alt+A, top-bar Alert, the widget's +), Alerts widget
  (state, sound, snooze, edit, delete on hover); its clock button swaps the list for the History of what fired (`Alerts::history`, bin clears it). There is no Alerts log tab any more: an arrangement saved with it opens with no tab (`shell::known_tab`).
- **What fired opens its chart** (`App::open_alert_chart`): a click on a
  History row, on the alert's card (or its entry in Notifications:
  `Note::fired`) or on the alert's row shows its chart **in a new
  workspace** (the maintainer, 14 Dec 2026: the charts in use must never
  change under a click on an alert). The active chart, or another
  workspace's active chart, already showing it is shown instead, so
  clicks don't pile up workspaces. The alert's row opens only once a
  double-click can't follow (`Alerts::open_soon`, egui's
  `max_double_click_delay`): a double-click edits it and opens nothing. A
  watchlist alert opens the symbol it fired on (its row, with no one
  symbol, opens nothing). An indicator's or a script's alert brings its
  interval; a price or line alert takes the chart's. The symbol's details
  come from the alert (`sym`, or the list's), else `Symbol::bare`.
- The dialog (redesigned 13 Dec 2026 from the maintainer's mock): an alarm in the
  title (`dialogs::frame_icon`), then two columns: Symbol (with its logo, or a list
  icon for a watchlist) | Watch; When it's | Value (the quote currency, or "%", at the
  field's end: `suffixed_field`); Trigger | Expires (a menu: Never, 1, 7, 30, 90, 365
  days, plus an edited alert's own); the message with no heading; Notify me; then a
  hairline and the buttons (`dialogs::footer_rule`). Watch is one list
  (`AlertForm::watch_entries`): Price, then each indicator's plots and alerts
  ("BB · Upper"; just the name when it has one), then each line (`AlertForm::groups`,
  `Source::item`). The price's unit at the value's end is a toggle (`suffixed_field`
  with `switch`): the quote currency is a level (When it's offers Crossing… only), "%"
  a change in % (Moving up / down / up or down only); a watchlist alert is "%" only. Plots kept
  off the chart (`PlotSpec::visible` false: `display.none`, data window only) aren't
  offered (the maintainer, Nov 2026).
- **Gotcha (hover flicker):** a row that shows buttons on hover must test
  `ui.rect_contains_pointer(rect)`, not `resp.hovered()`: the button takes the
  hover, the row hides it, and it flickers every frame.
- **Gotcha:** egui's `Event::Text` carries no modifiers; type-to-search must check
  `i.modifiers` or Alt+A/Alt+T also type into symbol search. Tests must send
  `Event::ModifiersChanged` to model held keys.
- Email (Oct 2026): `lettre` over SMTP with rustls (STARTTLS, or TLS on 465);
  password in the keychain (`email-smtp-password`), server/port/login/recipient
  in settings (`email_smtp_*`, `email_to`). Never tested against a real mail server.
  lettre knows no proxies: with one, it connects to a one-use port on this machine
  that leads through it (`net::forward`, Dec 2026), still checking the mail server's
  own certificate. A typed proxy that refuses the mail port means no email, never a direct
  one; the computer's own is asked first, then gone around (many are for web pages only).
- `opentern --daemon` and off-chart alerts: done Nov 2026 (see "Background
  alerts" above).

## Sounds, Settings → Notifications, delivery errors (issue #44, Dec 2026)
- **Settings → Notifications** (`notify_page.rs`, after Keyboard shortcuts): Sound
  (tone, repeat, volume), When Opentern is closed (moved from General), Telegram and
  Email setup with Save and a test send (moved out of the alert dialog, which keeps
  only the chips and says "Set up … in Settings → Notifications" when one isn't, and
  won't create the alert until it is).
- **`sound.rs`**: six tones made in code (Chime, Marimba, Harp calm; Ping, Beep, Alarm
  plain), repeat (Until I stop it, the default; 1, 2, 3, 5, 10) and volume (squared:
  ears hear it so). Settings keys `alert_tone`, `alert_repeat` (0 = until stopped),
  `alert_volume`; an alert may override tone and repeat (`Alert::tone`, `repeat`; its
  Sound chip shows two dropdowns, "Default (…)" first). Played by Opentern, not as the
  notification's sound, so Sound works with Notification off (the issue): Windows
  `PlaySoundW` from memory; macOS `afplay`; Linux the first of `pw-play`, `paplay`,
  `aplay` (no audio library linked: the app must start without one). Files in
  `<workspace>/cache/sounds/`. One player per process; a ring is keyed by alert id
  (a new firing replaces it); tests and headless runs make no noise.
- **App open:** the alert's card stays while it rings (top-right corner of the window,
  like every card now); × or a click stops the sound and puts it away; the mute button
  stops the sound and leaves the card until put away. Clearing its desktop
  notification stops it too (Linux, Windows).
- **App closed** (the background helper): clearing the system notification stops the
  sound (Linux `on_close` Dismissed; Windows `on_dismissed` UserCanceled or a click).
  Fixed with it: an alert ringing until stopped always gets a notification there, even
  with Notification off (else nothing could stop it); those notifications stay up until
  cleared (Linux critical + never expire, Windows reminder toast with a Stop button);
  the helper no longer quits while one rings (it used to stop the moment the last
  active alert fired); opening Opentern stops it. **macOS**: a ringing alert's
  notification goes through `mac-notification-sys` directly, with a Stop button, and
  is watched: a click, Stop, or clearing it from Notification Center (the library
  polls the delivered list) stops the sound. Its callbacks need the main thread's run
  loop: the app's turns anyway; the helper (`daemon::run` on macOS) watches alerts on
  a thread and keeps `CFRunLoopRunInMode` turning on the main one. Only if the
  notification can't be shown does a ring end by itself, after 10 minutes. Mac
  notifications are now sent in Opentern's name (`set_application` with the bundle's
  id, when run from the .app): the library's fallback was Finder, so a click opened
  Finder. Windows and macOS untested (no machine; not even compiled here: CI checks
  them).
- **Delivery errors on the row:** each send reports back (`Report`); a failure is kept
  on the alert (`Alert::failures`, saved, so the helper's show on opening) until that
  channel works again; the row's third line shows "⚠ Webhook: HTTP 502" (+n more),
  the tooltip each with its time. Reasons are short and keep no secret: HTTP status,
  Timed out, Host not found, Connection refused, Couldn't connect, Secure connection
  failed; Telegram's own description (token cut out); SMTP's first line (password cut
  out); Not set up.

## Quiet and Snooze all (issue #156, Dec 2026)

Two switches in the store (`alerts_quiet`, `alerts_snoozed`), which `--daemon` keeps to as
well. Quiet drops only `Delivery::sound`; the log, cards, notifications, webhook, Telegram and
email are as before. One alert's quiet is its own `Alert::sound`. Snoozed: `evaluate` returns
nothing, nothing is followed, and the background process doesn't start; waking clears every
`Watch`, so what crossed meanwhile doesn't fire. The rows' buttons are `w::live_button`.
A switch that's on shows with no alerts left too (issue #169); while all are snoozed the rows have
no Snooze of their own.

## Background alerts, earnings, EXT (0.2.5, Nov 2026)
- **`opentern --daemon`** (`daemon.rs`): watches alerts with no window.
  One evaluator per workspace: the app holds `app.lock` (std file locks,
  hence `rust-version` 1.89), the daemon `alerts.lock`; the daemon checks
  `app.lock` every ~200 ms and exits when the app opens (the app waits up
  to 1.5 s for it before loading alerts); it also exits when no alert is
  active. **One window per workspace** (`instance.rs`, Nov 2026): `main`
  takes `app.lock` before opening the window; a second launch finds it held,
  reads the port and token the first wrote to `<workspace>/instance`, asks it
  over loopback to come forward and quits. A restart (update, staged import)
  sets `OPENTERN_RELAUNCH` so the new process waits up to 15 s for the lock
  instead. The app spawns it on exit (own process group / detached) when
  `alerts_background` isn't "off" and an alert is active; `alerts_at_login`
  writes an XDG autostart file / LaunchAgent plist / HKCU Run value
  (macOS and Windows untested). Settings → General → Startup's "Open
  Opentern automatically when your computer starts" (`open_at_login`, issue #43) writes a second
  one for the window (`daemon::Login::App`; `opentern.desktop`, label
  `…opentern`, value "Opentern"; the dev copy's names carry `-dev`). Both
  may run at login: the daemon then sees `app.lock` and steps down.
  **The typed proxy** (Dec 2026; the daemon used to ignore it) goes in place with the
  app's own function (`dialogs::proxy::apply_saved`) before anything else, and the hub
  starts only once the keychain has answered (`read_keys`, on its own thread, so the app
  can still open meanwhile). A password it can't read: logged, the proxy is used without
  it (it refuses, nothing goes around it; what fires then fails like any send), and it's
  tried again every 30 s without asking to unlock. On macOS a try that can't ask
  never succeeds: it's the first read or the next start. The proxy only changes in the app,
  which the daemon never runs beside, so the next one reads it anew.
- **Sound** (issue #43): `alerts::SOUND` is the name each system knows:
  "Default" on Windows (notify-rust turns an unknown name into a silent
  toast), `NSUserNotificationDefaultSoundName` on macOS,
  `message-new-instant` elsewhere. `alerts_fired_away` counts fires for the
  app's "N alerts fired while Opentern was closed" note.
- **`watcher.rs`**: UI-free alert evaluation: a hub session per (symbol,
  tf) and the alert's study rebuilt from `Alert::study_spec` (built-in id
  or `pine:file`, inputs) via `pine_host::instance_for_file` (Pine with the
  folder's libraries, Luau/JS/TS; Python needs the app). It fetches the bars
  their `request.security` calls read into a store of its own
  (`Watcher::sync_series`, Dec 2026; they used to be `na`). The app uses it for
  alerts whose symbol or study isn't on the active chart. Alerts now save
  `sym` and `study_spec` (`App::fill_alert_context`, refreshed on exit).
  A feed keeps its day marks along with its ticks (`Feed::sessions`), and a
  study's whole-history run (new bars) goes to `chart/jobs.rs`'s pool: the
  alert sees `Probe::Nothing` until it's back, then it's stepped over the
  ticks since (Dec 2026). Alerts are checked in `App::run_logic`, so they
  fire while the window is minimized too.
  `Alerts::{evaluate, fire, save}` are shared by both.
- **Every price counts, in the app and in the daemon** (Dec 2026): when a batch of
  events holds several prices of one thing, price and line alerts are checked before
  the next one is applied (`watcher::Priced`, used by `App::take_events` and
  `daemon::take`). Plot, script and change-in-% alerts are checked once per batch, on
  the newest price. The price in the message is the alert's own feed's
  (`Watcher::price`): another interval's can be a price ahead or behind.
- **When a script's alert is news** (Dec 2026): `Alerts::since` holds the bar
  that was forming at the last look, and only what the script raised on it
  or later fires (`Raised::at`, the chart's bar it came on). A script runs over
  its history again when a feed or older bars come in and may say more about bars
  long over: all of that used to fire. "Once per bar close" goes by the
  script's own bar (`Raised::closed`): a week's, for one on "1W". While its
  bars are still on their way, or its whole-history run is out, a script or plot
  alert sees `Probe::Nothing` (`App::waits_for_feeds`); a feed that can't be
  loaded doesn't hold it up.
- **"Once per bar close" fires at the close** (Dec 2026, issue #171), not when the next bar
  comes (Friday's daily used to on Monday). `watcher::OnBar` says when the newest bar ends
  and when it has settled (`strategy::settles_at`: a minute later for the closing print, plus
  the delay of late prices; a daily alert with extended hours, after those). It fires on the
  settled values, once (`Watch::from`, `Alerts::since`): a later correction or the
  next bar is no news, nor is a bar that was over at the first look. While trading goes on the next
  bar usually comes first and closes it as before. `Alerts::next_close` wakes the app for it.
- **A candle is judged on its bar, not on the last look** (Dec 2026). `Watch::from` is the first
  bar not judged yet; a look (`watcher::Look`) brings the bars that closed since
  (`Condition::closed`: value and level at each close, the close before, the price as it
  traded), from the chart or the watcher's feed. `{{close}}` and the price in what's sent are
  that candle's (`Hit::price`). After a gap every candle that closed meanwhile is judged on its
  real close and the newest that met it rings, once; a script's likewise (two intervals or
  more at once: only the newest it raised). The last look counts as a close only where the bars
  have none (the night's prices), and never across a pause (`Watch::paused`).
- **After sleep or a lost connection nothing is judged until the bars are whole** (Dec 2026).
  `data::awake` beats once a second and counts the pauses over 15 s of wall clock (a sleeping
  computer, a stopped process). `Event::Loaded { pauses }` says a session's bars came from the
  provider whole, and after which pause; `awake::Fresh` hears a session's events and answers
  `price()` (a price since the pause: enough for a live price or line alert) and `bars()` (needed
  for closes, moves, plots and scripts: `watcher::needs_bars`). The chart and each watcher feed
  keep one. How the bars are fetched again: `docs/notes/data.md` → Data flow.
- **Where an alert's price comes from** (issue #46, Dec 2026): one live
  source at a time. The chart answers (`on_chart`) only while it's
  `Status::Live` and not replaying; a watcher feed only once its session
  said `Live` (`Feed::live`). Before that both hold the cache's bars, whose
  last close can be hours old, and a replay is the past: each fired alerts.
  Price and line alerts on the chart watch the traded price
  (`Chart::last_price`), as the watcher does, not a Heikin Ashi or Renko
  close. Quotes never move a chart's bars (see `docs/notes/charts-ui.md` →
  Prices).
  Plot and script alerts, like a change in %, are the chart's only while
  it shows the alert's interval (issue #52, Dec 2026): on another one the
  watcher runs the study on the alert's own bars (Python studies, which
  the watcher can't run, wait until the chart is back on that interval).
- **Earnings** (`data/src/earnings.rs`): Yahoo's visualization API
  (history, but stale after mid-2025) and one summary request
  (`earnings`: the last 4 reports, India too; `calendarEvents`: the next
  date), merged within 5 days. Reports are kept in the cache (`earnings`
  table, left alone by Clear cache), as those between the calendar's end
  and the last 4 can't be had again: AAPL's of July and October 2025 are
  missing for that reason. Nasdaq's site is no longer asked (Dec 2026: it
  drops our requests, and held up dividends and ADJ for 20 s); carried in `Corporate::earnings`, drawn as E markers.
  Demo stocks get made-up ones. Yahoo gives the moment too (`Earning::at`,
  kept in the cache; midnight means only the day is known, as 20 years
  ago), so `Earning::when` says before, during or after the session
  (issue #165, Dec 2026).
- **Where a mark goes** (`Chart::event_index`, issue #165): the bar its day
  is in; intraday, the bar of its moment, held to that day's bars; one to
  come, where the time axis has its date. Daily and longer bars' dates are
  read in UTC (in New York's zone every US mark was a bar late).
- `ChartStyle::event_marks` (Chart settings → Scales and lines → Time scale) hides
  every mark on the chart; the Calendar still lists them.
- **An answer with something missing** (`hub::shared_corporate`) serves for
  50 s, not an hour, and the session asks again after 1, 2, 5, 15 and 30
  minutes (`retry_corporate`, its own thread).
- **Rollovers** (`opentern_core::rollover`, R marks). Yahoo's front month (our
  bars) is the next contract from the first business day after the old one's last
  trading day. ES, NQ, YM, RTY: the Monday after the third Friday of March, June,
  September and December. Checked 31 Dec 2026 two ways: Yahoo's `=F` closes
  against the contracts it still has (exact, last few months only), and 1 to 5
  years of its daily changes against a far contract's (a switch shows as a jump on
  one day; "x of y" is how often the biggest jump within five days was the rule's day).

  | Future | Last trading day | Exact switches seen | Jumps |
  |---|---|---|---|
  | CL | [3rd business day before the 25th](https://www.cmegroup.com/rulebook/NYMEX/2/200.pdf) of the month before (before the last business day ahead of it when the 25th isn't one) | 21 Oct, 23 Nov, 22 Dec 2026 | 13 of 59 (oil's own moves hide most; no other day has more than 9) |
  | NG | [3rd last business day](https://www.cmegroup.com/markets/energy/natural-gas/natural-gas/specs) of the month before | 27 Nov, 30 Dec 2026 | 25 of 59 |
  | ZC | [business day before the 15th](https://www.cmegroup.com/content/dam/cmegroup/rulebook/CBOT/I/10.pdf) | 15 Dec 2026 | 12 of 15 |
  | ZW | [the same](https://www.cmegroup.com/market-regulation/rule-filings/2021/1/21-068.pdf) | 15 Dec 2026 | 4 of 7 |
  | KC | [business day before the 7th before the month's last](https://www.ice.com/publicdocs/rulebooks/futures_us/8_Coffee.pdf) | 21 Dec 2026 | 6 of 10 |
  | SB | [last trading day](https://www.ice.com/publicdocs/rulebooks/futures_us/11_Sugar_11.pdf) of the month before | 1 Oct 2026 | 5 of 8 |
  | CC | [11 business days before the month's last](https://www.ice.com/products/7/Cocoa-Futures) | 16 Dec 2026 | 3 of 5 |
  | CT | [17 business days from the month's end](https://www.ice.com/products/254/Cotton-No-2-Futures) | 9 Dec 2026 | 6 of 10 |
  | LE | [last business day](https://www.cmegroup.com/markets/agriculture/livestock/live-cattle/specs) of the month | 2 Nov 2026 | 5 of 5 |

  **Left out**, because a wrong mark is worse than none:
  - Gold skips October and moved on the first business day of the delivery month
    until Aug 2025, then on the last one of the month before (its first notice day;
    28 Nov 2025, 30 Jan, 29 May, 31 Jul, 30 Nov 2026), but a day later on 1 Apr 2026.
  - RBOB and heating oil fit "the last business day of the month before" (RBOB 21 of
    36), and soybeans "the business day before the 15th" (11 of 21), but on 31 Dec
    2026 Yahoo dropped all of the January contracts at once: a day early for the
    first two, two weeks for soybeans.
  - Silver, copper, platinum and palladium passed through January for a single day
    (30 Dec 2026), then went to March or April; their older switches don't show.
  - Brent (`BZ=F`, NYMEX's Last Day Financial) goes by London's business days, with
    exceptions for February and the New Year; 1 Sep 2026 didn't fit.
- **EXT**: `Request::Open { ext }`; the source that serves the symbol
  gives the extended bars (`hub::extended_provider`, issue #15, Nov 2026):
  Yahoo `includePrePost=true`, IBKR `outsideRth=true`
  (`Ibkr::outside_rth`), Alpaca everything (`Alpaca::extended`); cached
  as `<id>#ext`; `Chart::ext` (saved), shading in `draw_ext_hours`. Still
  `ext`. Chart settings → Symbol → Session (the maintainer, 30 Nov 2026:
  "a universal EXT"): the dialog sets this chart's (`App::set_ext`), or
  with "Apply to all charts in current workspace" its workspace's
  (`ext_in_workspace`, on Ok). Settings → Chart sets it for new charts
  (`new_chart_ext`), and with Apply to all charts every chart and the
  saved ones in other workspaces (`App::ext_everywhere`, at once). With EXT off, Alpaca's bars and trades and IBKR's live snapshots
  are cut to the regular session (`calendar::us_regular`), and Alpaca's
  1h/4h are built from 30 minutes so they start at 09:30 (its own start on
  the clock hour). `IBKR:` stocks are `Market::Us` (sessions, holidays,
  EXT). Neither IBKR nor Alpaca has been run against a real account; the
  issue's author has an IBKR gateway.
- **Alerts in extended hours** (issue #150, Dec 2026): `Alert::ext`, the
  dialog's "Extended trading hours" (US stocks). A new alert takes the
  chart's EXT; an older one keeps to regular hours (`Alert::extended`). The
  watcher (`beside`, `extended_symbols`) hears pre-market, after hours and the
  night from the `Extended` price where the source has no bars for them, in
  the app and in `--daemon`. The agent: `extended_hours`.
- **Journal: shelved** (the maintainer, 2 Nov 2026: "don't want it"). The
  module is in `git stash` ("shelved: trade journal"); its glue (tab, App
  field, `Snap::Journal`, notes' trade link) was removed. Don't bring it
  back unless asked.
- **Alert tags on the scale** (Dec 2026, on by default: `ChartStyle::alert_tags`): `App::alert_lines`
  fills `chart.alerts` when either `alert_tags` or `alert_lines` is on. Each alert's scale tag reads
  `ph::ALARM` (alerts' icon everywhere; the bells are notifications) and its price (the scale widens for the icon only while there are alerts); click it →
  `Action::EditAlert` → the alert dialog on that alert; drag it → `MoveAlert` (the line shows while
  dragging even with lines off); right-click → its menu. The line, its hover name and its own
  drag/right-click need `alert_lines`. The agent: `alert_lines {scale}`. Still: `OPENTERN_STILL=alerts`.
- **Undo for alert moves:** the chart's undo history holds `Step::Drawings` or
  `Step::AlertPrice(id, old)`; `App::move_alert` pushes the old price (`push_alert_undo`).
  Ctrl+Z/Y, Ctrl+Shift+Z and the top bar's buttons go through `App::undo_step`/`redo_step`,
  which set the alert's price and hand the replaced one back (`Chart::kept_alert`); an alert
  deleted since is skipped. Only moves on the chart (and the agent's `move`) are undoable,
  not edits in the alert dialog.
- **Alert lines** (Nov 2026, off by default: `ChartStyle::alert_lines`, with
  `alert_color`/`alert_width`/`alert_style` shared by all): `App::alert_lines` puts the
  chart's active `Condition::Price` alerts on `Chart::alerts` (rebuilt only when a hash
  of what they show changes; every grid chart via `poll_other_charts`). `chart/ui.rs`
  draws them under the scale tags with their price tag and, near the pointer, a name
  pill at the left; with the cross a line drags (`Action::MoveAlert` →
  `App::move_alert`) and right-clicks (`Action::AlertMenu` → `alert_line_menu`: edit,
  delete, colour, style, width). Their price tags do the same (`ChartUi::alert_tags`,
  the tags' rects as last painted, made clickable after the scale's own response so
  they win the press). The menu closes on a press only over a layer below
  `Order::Foreground` (`layer_id_at`), so the colour picker and tooltips never close it.
- **List titles** (Alerts panel): `title(a)` = the message's first line, else the name; the line
  under it is `condition_on` ("SPX price crossing 7788.6"). With neither, the ticker is the title
  and the condition has no ticker. The scale tag's hover name uses `title` too.
- **The bin** (Alerts panel, beside "+") opens a menu: **Delete only triggered**
  (once-only alerts that fired and turned off, as the list's Triggered; off when
  there are none, the count beside it) and **Delete all** (red). Choosing from
  the menu is the second step, so nothing arms any more.

## Intervals (PR #101, Dec 2026)
- A study's or a script's alert (`Condition::on_study`) picks its
  intervals in the dialog, beside Expires: Trigger keeps the left half and
  the two share the right (`widgets::halves`; the maintainer's call, the
  PR had a full row). `interval_picker`: ticks in a list that stays open,
  one at least, shortest first; `INTERVALS` plus the chart's. Each picked
  interval is an alert of its own (`AlertForm::per_interval`): nothing
  below the dialog changed, since the watcher already runs a study on an
  alert's own bars (issue #52). An edited alert stays itself on its own
  interval while that's ticked, else on the first. A price, a change in %
  (the day's) or a line has no interval to pick.
- **An indicator's alert looks like a price alert** (the maintainer, 14
  Dec 2026): When it's and Value side by side. Value is "Price" (a menu:
  Price / A value) or the number, whose caret opens the same menu
  (`suffixed_field` with a caret and no unit). No "Compared with" row.
- **No picker for a Python study** (`picks_interval` = the source's
  `anywhere`): only the chart runs Python, so on another interval the
  alert would only wait for the chart to show it (`waits_for_interval`).
  Its alert takes the chart's interval, as before.
- A study's or a script's interval shows with it (`alerts::interval`):
  after what it watches on its row ("… · 1h") and after the ticker in
  what fired ("BTCUSDT 1h · Mine").

## Change in % and watchlist alerts (Dec 2026)
- `Condition::Move { dir, pct, bars }`: the price up, down or either way by
  `pct`% from the close `bars` bars of the alert's interval back (1 bar of
  1D = today's change). `Condition::op()` and `move_values` turn it into a
  (value, level) pair for `Watch::feed`, so every trigger option works. The
  dialog makes it the day's change (1 bar of 1D, the maintainer, 13 Dec 2026: "a 5%
  move is enough"); there's no bars or interval picker. An alert made before with
  other bars or another interval keeps them when edited. On the chart it's answered from the
  raw closes (`Chart::raw_closes`: not Heikin Ashi or Renko bricks).
- `Alert::list` (`ListTarget`: the list's name and its symbols, at most
  `dialogs::alert::MAX_LIST` = 100, each a data session): checked on every
  symbol, each with its own `Watch` (`Alerts::subs`), study run and feed
  (the watcher keys them by (alert, symbol)); `evaluate` returns `Hit`s
  naming the symbol, and `fire` logs and titles each with it ("AAPL ·
  Mine"). `App::follow_lists` keeps the symbols in step with the list (by
  name; a renamed or deleted list leaves them as they were). Offered for
  what runs on any symbol (a change in %, built-ins, in-process scripts);
  never "Only once" (an "only once" one would stop at its first symbol).
- Fixed then: firing saved the alert and saving reset its memory, so "Once
  per bar" fired again on the next price and "Every time" wasn't limited to
  once a second. `Alerts::save` now keeps the memory unless what it watches
  (condition, trigger, interval, symbol, list, active) changed.

## Several conditions (issue #184, Dec 2026)
- Up to `MAX_CONDITIONS` = 4, all true at once, on one symbol and one interval.
  `Alert::condition` is the first and `Alert::more` the rest (`Also`: condition and study);
  read them with `conditions()`, `part(k)` and `spec(k)`, never `condition` alone.
- **Saved** as `"condition": {"All": […]}` with `"study_specs"`, so an older Opentern can't read
  the alert and skips it rather than ringing on the first condition alone. One condition is
  written exactly as before. Too many, or one that can't be read: the alert is skipped.
- **When it rings** (`Watch::feed_all`): a cross, or an alert a script raised, stays true until its
  candle closes; everything else counts as it stands. "Once per bar close" judges the closes
  (each on its own bar, as with one condition), other triggers the look itself. "Every time" rings
  once per time they come true together, or per new cross. Prices between two looks
  (`Watch::glimpse`) only add crosses. All are judged on whole bars of the one interval
  (`watcher::needs_bars`); the night's prices count only when every condition is on the price.
- **Who answers:** the chart, when it's on the alert's interval with every study on it and shows
  real candles (not Renko, Line break, Kagi or Point & figure); otherwise the watcher, which runs
  each (alert, symbol, condition)'s study and shares equal ones. A Python indicator needs the chart.
- One condition only on a watchlist and for one alert per interval: the dialog offers no
  "Add condition" there. Several take the default message or your own, not a script's.
- **Dialog:** one condition is laid out as before; from two on each is a row
  (`dialogs::alert::condition_row`), and Trigger goes to "Once per bar close" unless it was
  picked. In a row "Change in %" is an entry of its own beside "Price", counted on the shared interval.
- On the chart each price condition has its own tag and line (`AlertLine::id` = alert, condition);
  dragging moves that one. Undoing a drag is skipped if that condition has changed since.
- A drawn line that moves is saved with its alert (`fill_alert_context`), so it's followed with
  Opentern closed too.
