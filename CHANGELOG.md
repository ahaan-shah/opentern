# Changelog

## 0.4.2 (2027-01-01)

Replay all your charts together, test a strategy over any dates you choose, and set alerts on several conditions at once. CSV files open as a table you can edit, drawings copy from chart to chart, and futures keep their own trading hours everywhere. Walk-forward in the Strategy Lab is fairer, so expect a lower Efficiency than before.

### Added
- **Replay all your charts together** (issue #184): with several charts, bar replay runs on all of them at the same moment. Step or play one and the rest go along, each on its own interval and symbol. The candle under way on a longer interval grows as it did then, and nothing from later shows. A button in the replay controls turns this off. Thanks to ajmz for this and the next two.
- **Bar replay stays when you change the interval** (issue #184), at the same moment and speed.
- **Past versions of your files** (issue #184): the Editor keeps the last 10 versions of every file, whether you, an agent or another program replaced it. Right-click a file and pick **Past versions** to see what differs from now and restore one.
- **Alerts with several conditions** (issue #184): **Add condition** in the alert dialog takes up to four, on the price, lines, indicators and scripts, and the alert goes off when all of them are true. A cross counts until its candle closes. They're checked with Opentern closed too, except Python indicators. Thanks to ajmz for this one too.
- **Presets for an indicator's or strategy's inputs** (issue #184): in its settings, **Defaults** saves the inputs under a name and applies them again on any chart with a click. A strategy's presets include its properties, like capital, commission and order size. Colours and styles stay as they are. Thanks to ajmz for this one too.
- **Test a strategy over the dates you choose** (issue #184): the dates button at the top of the Strategy Report takes 3 months, 1 year, 5 years, everything or two days you pick. The history is loaded for it, with some candles from before so indicators are ready on the first day, and trades and every number count only those dates. The Strategy Lab uses them too, and they're kept with the strategy. **Chart's candles** works as before. Thanks to ajmz for this one too.
- **Check a Pine script from the terminal** (issue #184): `opentern --check-pine <file>` compiles it and runs it on candles without opening a window, for scripts written in another editor, by an agent or in CI. Errors come as `file:line:column: message`, and the exit code says whether it's fine. `--bars` runs it on a CSV of your own candles, TradingView's exports included. Thanks to ajmz for this one too.
- **CSV files open as a table you can edit** in the Editor: type in cells, copy and paste to and from Excel or Sheets, insert, delete, sort and filter, with the tools in a bar under the tabs that folds away. Only the cells you change are written, so the rest of the file stays exactly as it was. The switch at the end of the bar shows the file as text.
- **One Export button in the Strategy Lab**, for CSV or JSON. A notification says it's saved, here and for the list of trades, and a click on it opens the file.
- **Mouse buttons as shortcuts** (issue #164): in Settings → Keyboard shortcuts, click the pencil and press the middle, back or forward button, with Ctrl, Alt or Shift if you like. It works on the chart, beside the action's keys. Thanks to depaled for this and the next one.
- **Earnings say whether they came out before the open or after the close** (issue #165), and on intraday charts the mark is on that part of the day: a report after the close is on the day's last candle, or on its own candle with extended hours on. Thanks to JakeHPark for this and the next one.
- **Rollover marks on futures:** the stock indices (ES, NQ, YM and RTY), crude oil WTI, natural gas, corn, wheat, coffee, sugar, cocoa, cotton and live cattle get an R where the chart moves on to the next contract, and one for the next time.
- **Hide the marks above the time axis:** Chart settings → Scales and lines → Time scale turns off dividends, splits, earnings and rollovers for a cleaner chart.
- **Undo a symbol change** (issue #166): `Ctrl Z` takes the chart back to the symbol before, in order with your drawings and moved alerts, and redo goes forward again. With symbols in sync, one undo brings every chart back.
- **Right-click cancels a drawing** (issue #166) you've started, on any tool. The menu opens only when nothing is being drawn.
- **Text on a rectangle has its own colour** (issue #167), apart from the outline, in its Text panel. The outline can be fully transparent with the text still there. A callout's text has one too.
- **Paper trading's take profit and stop loss show what they'd bring** (issue #167), on their labels on the chart, and take profit is green.
- **Auto and Log for each indicator pane** (issue #170): right-click the pane's price scale.
- **Shortcuts for the intervals a drawing shows on** (issue #180): only this one, this one and below, this one and above, or all, for the drawings you've selected. Pick the keys in Settings → Keyboard shortcuts. Thanks to JakeHPark for this and the next one.
- **Default visibility for new drawings** (issue #180), in Settings → Drawings: all intervals, or only the one you draw on, and those below or above it.
- **Copy, cut and paste drawings** (issue #182): `Ctrl C`, `Ctrl X` and `Ctrl V`, on one, several or a group, to any chart. On the same symbol they keep their dates and prices; on another one they do too if that's in view, otherwise they land in the middle with their shape kept. Thanks to JakeHPark for this and the next one.
- **Duplicate a drawing** with `Ctrl D`. You can change the keys in Settings → Keyboard shortcuts.
- **A right-click menu for drawings** (issue #182), on the chart and in the Object tree: cut, copy, paste, duplicate, visibility, order, group, lock, an alert on a line, and delete. Inside a filled shape, **Chart menu** at the bottom opens the chart's own.
- **The extended hours by name** (issue #175): Pre-market, After hours or Overnight beside the icon in the chart's top line, where there's room. **Session name** in Chart settings → Status line turns it off.
- **Your own colours for pre-market, after hours and overnight** (issues #175 and #187), in Chart settings → Canvas. Each has two: one for the background behind the candles, one for the price's label and line, the icon and the name.
- **NSE's, BSE's, Shanghai's and Singapore's holidays for 2027**, in the Calendar and wherever trading hours count.
- **The agent sees your charts wherever they are:** behind another tab, collapsed, or not on the desk at all. Its pictures are of the chart, and nothing on your desk moves for them.
- **The agent can pop a chart out over a desk that has none**, for a script or when you ask, work on it like any other, and put it away again. The desk stays as it was.
- **The agent can tidy the Editor's tabs:** it sees which files are open, switches between them and closes the ones it no longer needs. A file with unsaved changes stays open until you've said what to do with it.
- **A chart in its own window has the chart toolbar and date ranges** its desk has, for that chart alone. Right-click a bar or the chart to take one off or put it back; it's remembered with the window. Windows you already have stay as they are until you add them.
- **A button to collapse the bottom panel**, at the right end of its tabs. One click collapses it, at its usual height or filling the window, and one more opens it again.

### Changed
- **Every file in the Editor has its own Find:** what you look for, Replace, Go to line and the options stay with the file until you close it. Opening Find in one no longer opens it in the others.
- **The agent's cursor says which model is at work**, by its plain name: Opus, Terra, Gemini, Qwen. It used to say Claude, Codex, Antigravity or OpenCode.
- **Measure stays picked while "Stay in drawing mode" is on** (issue #163), like the drawing tools: the next click or drag starts a new measure, and a right-click or Esc puts it away. With it off, Measure goes back to the crosshair after one.
- **A new text or callout is typed straight away** (issue #167), without clicking its box first.
- **Drawing tools remember how you last set them up** (issue #167): colours, line, text size and wrap. **Reset to default** in Settings → Drawings puts one back.
- **Drag a callout by its bubble** (issue #167) and only the bubble moves. Its point moves the point, and the tail between them moves both.
- **Auto-scale off stays off** (issue #170) when you open another symbol or turn Log or % on or off: the chart is fitted once, then left alone.
- **A line under a filled drawing can be picked** (issue #180). Point right at it: lines, edges, levels and text come before the inside of a shape, whichever is in front. What lights up is what a click takes. Thanks to JakeHPark for this one too.
- **The agent's chat stays with you** when you go to another workspace or desk, new ones too, with what's typed in its box. It used to change to the chat that workspace had open. A new chat starts when you ask for one.
- **You notice when the agent is interrupted.** The Stop button and the agent's status answer at once, and "Interrupted" shows under what it wrote, its letters lighting up softly one after another, once. It was a small grey "Stopped.".
- **A message you steer the agent with is tagged "Steered"**, with an arrow of its own, as soon as you press `Ctrl Enter`.
- **On TernDesk the chart toolbar and date ranges are in the chart's card**, as on your own desks. The panels beside the chart start level with it, wherever you've moved them, and have the full height.
- **A new workspace opens on the layout you last used** (issue #168), on the symbols it was on, not on a blank chart. Its symbols and intervals are its own from there; the indicators and drawings are the layout's, as in every workspace it's open in. So does a symbol or an alert opened in a new workspace. For a blank one, pick **New layout** in the layout menu. Thanks to JakeHPark for this and the next one.
- **The chart toolbar and date ranges need charts on their desk.** Adding one to a desk without charts now says to add a chart first, and taking the charts off takes both with them; one undo brings everything back. A desk saved with them and no charts opens without them.
- **Paper orders keep market hours.** Placed while the market is shut, a market order, or closing a position, now waits for the open and fills at the first price then, gap included, instead of at once at the last price. It's with your other orders until then, so you can cancel it. Limits, stops, take profits and stop losses wait for the open too. US stocks fill in the regular session only, not on pre-market, after-hours or overnight prices. Crypto never shuts, so nothing changes there.

### Fixed
- **No more coloured dots while a chart loads** (issue #188). Until the candles were in, your drawings were piled up in one spot, so a flat line was a dot and callouts sat on top of each other. They now appear with the candles. Thanks to JakeHPark.
- **Pine errors name the exact line** (issue #184): in a statement written over several lines, the one the mistake is on, and in a function that stops while running, the line inside it. It was the line the statement or the call starts on.
- **With the drawing toolbar hidden, the chart lines up with the panels above and below it.** It started a few pixels further in.
- **A new day on futures and currencies starts in the evening** on intraday charts (issue #171): 18:00 New York on ES, 17:00 on EURUSD, as on TradingView. Session VWAP and everything else that restarts daily did so at midnight.
- **"Once per bar close" alerts fire at the close** (issue #171), about a minute after it so the closing price is in. On a daily candle, Friday's alert came on Monday morning, with the first price of the next candle. In the app and in the background, for price, indicator and script alerts.
- **"Once per bar close" alerts go by the candle that closed** (issue #184). The price in the message was the next candle's first. After your computer slept or the connection dropped, an alert could judge a candle on prices from before that, or never judge the ones that closed meanwhile. It now waits for the missing candles and goes through each at its real close; if several met it, it rings once, for the newest. With Opentern closed too, for every kind of alert. Thanks to ajmz.
- **`barstate.isconfirmed` is true on the last candle of a closed market** (issue #171), and `is_forming` false in Luau, JavaScript and TypeScript. An indicator that waits for the close drew Friday's signal only when Monday's first candle came. A weekly value it asks for is the last finished week's there too, as on every finished candle.
- **Strategies know when the last candle is finished** (issue #171). With extended hours on, a pre-market or after-hours candle counted as closed while it still moved, so a strategy that trades at the close could trade halfway through it. So did a week or month at night, and a day over Tokyo's lunch. Futures' and currencies' days counted as open until midnight.
- **Scripts know when futures and currency candles really start and end** (issue #171). `time` and `time_close` of a day or week go by the session, as on TradingView: Tuesday on ES opens Monday 18:00 New York and closes 17:00. A daily value asked for on a shorter chart is final with the day's last candle, not the next day's first. With extended hours on, candles that run past 16:00 end when they do, and `2D` or `3D` in a script has the same days as the chart.
- **The countdown stops when the candle does** (issue #171). A week on ES showed 8 hours to go on Sunday with the market shut since Thursday. It now runs to the last moment the candle can change: the close, an early close, the last day before a holiday, or the end of extended hours. After that there is none until the next candle. Months have a countdown too. Thanks to JakeHPark.
- **Futures have their own trading hours** (issue #171): the daily break, holidays and early closes, and the shorter days of grains, livestock and softs. The market dot said open through all of them.
- **Side panels open and close smoothly**, and so do the bottom panel, the Editor's file list and folded panels on your own desks. Notes and chats beside them no longer stutter or jump, and a note stays at the words you were reading.
- **Only the chat under your pointer is highlighted** in the agent's Chats list. The open chat and the last one you passed stayed lit, with broken corners.
- **The agent no longer mixes up layouts with the same name on two desks** (issue #169). Asked to delete, rename or open "Layout 1", it could take the one of another desk. A layout that a workspace on any desk has open can't be deleted now, from the menu either.
- **A deleted layout can't come back over a new one** (issue #169): reopening a workspace closed with it could save its old charts over the layout made next.
- **The agent says a desk is deleted only once it is** (issue #169).
- **Asking the agent for a panel brings it to the front and keeps it there.** With Charts and the Editor in one group of tabs, it said the charts were open while the Editor stayed in front. Its own work no longer covers the charts, its chat or a maximized panel either.
- **A file the agent is writing is never left half typed in its tab** when you click another window or go to another workspace meanwhile.
- **The agent keeps to the desk you're talking about.** If you go to another desk while it works, it no longer changes the chart you went to, and with desks in several windows it stays in the one you wrote in.
- **The layout menu lists your saved layout even when it's the only one** (issue #168). From a new, unsaved layout there was no way back to it.
- **Earnings, dividend and split marks sit on the right candle** (issue #165): they could be a candle late on daily and longer charts of US stocks, missing on monthly ones, and the next earnings years too far ahead.
- **Streaming prices and loading spinners take less of the processor.** A new price still shows within a thirtieth of a second, and paper orders and price alerts now see every price that comes in, also a short spike between two redraws.
- **Price alerts watched while Opentern is closed see every price too**, so a short spike no longer passes them by.
- **A double-click on Send no longer stops the agent.** Send turns into Stop in the same spot, so the second click could stop what the first had started. Stop now ignores clicks for its first half second. Likewise, a double-click on Stop no longer sends the messages it has just put back in the box.
- **Opentern stays light while an agent works.** The small animations in its chat kept a whole processor core busy for as long as it took.
- **Earnings that didn't load come by themselves.** When Yahoo turned the request down, they stayed away until you changed the interval.
- **Saved things a version can't read are kept and come back** (issue #169, thanks to ajmz for this list and the reading behind it). Go back to an older Opentern after making desks, watchlists, paper accounts, flags or indices with a newer one, and what the older one couldn't open was lost at its next save. A copy is kept now, it says so, and they return once a version that reads them opens the workspace.
- **Prices around a stock split** (issue #169): on 2D, weekly and monthly charts, the current candle jumped back to the old price in the week of a split when a new price came in. A chart you hadn't opened for months could also show a jump where its saved candles met the new ones.
- **2h and longer candles with extended hours load when Yahoo's hourly prices don't** (issue #169): you get the last 60 days, and the rest when it answers.
- **Upstox** (issue #169): when it turned everything down for a moment, prices stayed away until a restart, and looking for the cause used up its limit. It's asked again after a minute now, and charts carry on with their candles meanwhile.
- **IBKR** (issue #169): a long list waiting for its turn no longer holds up a chart, and history counts toward the gateway's limit of 10 requests a second.
- **The live Screener counts open interest and the Fed funds rate against the right service's limits** (issue #169), and works out one round of prices at a time.
- **A locked or slow system keychain no longer freezes the window** when you open or save your data providers, notifications or proxy in Settings, or make an alert. A proxy without a password now saves on a computer that has no keychain.
- **Unlock your keychain later and your keys work, without a restart.** If it was locked, slow or not there yet as Opentern started, your data providers, proxy password, Telegram and email stayed off until the next start, and it could ask for its password once for each key. It asks once now, and reads them by itself as soon as it's unlocked.
- **The live Screener no longer makes up candles** when a feed stands still or the connection drops. It could add flat ones until prices moved again, and start a new candle with the last one's price, so a row's RSI, change or cross differed from the chart's.
- **Snooze all and Quiet can be turned off with no alerts left** (issue #169). They used to disappear with the last alert, and the next one you made stayed silent.
- **Go to date leaves the chart alone when it can't get there** (issue #169): too far back for the interval, or no connection. It used to jump to the oldest candle loaded, or start the replay there.
- **Today in the calendars is your chart's timezone's** (issue #169), not the computer's.
- **Clear list while an import is running** (issue #169) ends the import, and `Ctrl Z` brings the list back.
- **Sharpe and Sortino count a backtest's first month**, from the initial capital, in the Strategy Report and the Strategy Lab. It was left out, so a strategy that lost 30% in its first month could still show a high ratio and come out first in Optimize. Thanks to the author of pull request #173.
- **Walk-forward's Efficiency compares like with like** in the Strategy Lab. It was often far too high, so expect a lower number than before for the same strategy: one that holds its trades for long could show 300% where about 100% is right. Three things made it so:
  - Trades still open counted out-of-sample but not in-sample. They count on both sides now, in In-sample P&L too. Thanks to the author of pull request #177.
  - Each in-sample part began with indicators that weren't ready, so it couldn't trade for its first candles. It now warms up on the candles before it, where there are any, without trading on them. Runs take longer for it, and other inputs may win a window.
  - With orders sized by % of equity, the out-of-sample part traded an account its in-sample part had already grown. Returns are compared now, the table shows them in percent, and the curve, Out-of-sample P&L and Max drawdown are one account's from start to end.
- **Monte Carlo fits orders sized by % of equity:** it shuffles each trade's return, not its money. Late trades of an account that had grown looked like ruin early in a shuffle, so drawdowns and Chance of ruin were far too high. Fixed sizes are as before.
- **A portfolio's Total P&L and Return are its symbols' added up**, closed trades only, as in the Strategy Report. They had open trades in them. In its JSON, symbols of markets that open at different hours now correlate; they always came out near 0.
- **The Strategy Lab's Bayesian search isn't thrown off by a lucky run** with no losing trade when it looks for the best profit factor or profit ÷ drawdown. It did no better than Random then. The heatmap keeps its colours too, and long searches no longer slow to a crawl.
- **Smaller Strategy Lab fixes:** ranges try exactly the values you set (0.125 was tried as 0.13), and a very long one no longer uses up the memory. A walk-forward you stop leaves out the window it was in, a short last window doesn't count in Profitable windows, a window's drawdown in the export starts from its first candle, and Smallest max drawdown no longer picks inputs that never trade.
- **The Strategy Lab fits small windows.** After a run, Export lay over Portfolio; the modes are a menu now when there is no room for them. Names on the result cards no longer run into the edge.
- **Monte Carlo waits for the strategy to finish calculating.** Run right after a change of inputs, it could shuffle the trades from before the change, or say there were none.
- **`risk_free_rate` in a Pine strategy** is used for Sharpe and Sortino. It was ignored, and 2% used instead.
- **Security update for notifications on Linux** (RUSTSEC-2026-0724): another program on the same computer could stop Opentern's desktop notifications until it was restarted. The newest version of that library is in too (RUSTSEC-2026-0752), though that problem never reached Opentern.
- **Futures show as trading on every interval** (issue #179). In the evening, ES on 5m and 1D had no countdown and a price that stood still, as if the market were shut, while 15m went on. The new day's candle also had the date of the day before, or a Sunday's.
- **The first move after switching the interval stays** (issue #181). Dragged to the right, the chart was pulled back as the rest of the candles came in.
- **A callout keeps the keyboard while you type** (issue #183), on any number of lines. It let go at the sixth line, and on the way back to the fifth.
- **A drawing lights up only where a click would take it.** It stayed lit with the pointer on an alert's line or off the chart, and lit up through the drawing's own bar.
- **Ellipses and extended Fibs are picked where they're drawn.** A click in the empty corner beside an ellipse took it, and a Fib's levels extended to the right couldn't be clicked there.
- **Shift-drag measures over drawings while they're all locked.** It did nothing there.
- **Price labels on bright greens and cyans can be read:** their text is dark there, not white.
- **Scripts and strategies wait for a late candle's last prices.** Futures from free sources are 10 minutes behind, and on short intervals the newest candle counted as closed while it was still changing.
- **A late price is on the candle it traded in**, in the live Screener, custom indices and symbol maths. Futures and Brazilian stocks could start their next candle 10 to 15 minutes early, on the last one's prices.
- **Charts come back exactly where you left them** when you return to a workspace: the empty space on the right, and monthly charts you had scrolled back. Another chart type shows the same days too.
- **Moving the chart while a date range loads** no longer jumps back to the range.
- **Escape and Enter leave an empty Text panel**, and undo while typing no longer brings in another drawing's text.
- **Alerts use your proxy while Opentern is closed.** The background alerts connected directly when the proxy was typed in Settings, and so did alert emails, even with Opentern open. When that proxy is down or refuses, they fail instead of going around it.
- **No more candles that fall to zero** (issue #186). Yahoo sometimes sends a futures day with a good close but 0 for the open, high and low, and it was drawn like that, down to the bottom of the chart. The day is now put together from its hours, or shown flat at its close until the real one comes. Candles already saved that way are put right by themselves, and every data source is checked, so scripts, alerts and the Screener never see one. The day's change on futures is right in the early hours too. Thanks to JakeHPark.
- **Correlation and Performance in January:** on YTD they had too few days to show anything. They show 1M and 1W until the year is long enough.

## 0.4.1 (2026-12-26)

The Screener can keep itself up to date, one layout can be open in several workspaces, charts and replays go straight to a date, and alerts can be quiet or snoozed. Your own intervals stay in the menu, and Pine scripts see a longer interval's whole history.

### Added
- **A live Screener** (issue #156): click **Not live** beside Run and it follows live prices, indicators and filters included, while volumes, highs and lows refresh in the background. Symbols you add to the list join by themselves, and it starts by itself the next time you open it. Click **Live** to stop. It's off to begin with, so it only uses your data provider's limits when you want it to.
- **The same layout in several workspaces:** a layout is now your setup (the grid, indicators, chart look and drawings), and each workspace keeps its own symbols, intervals, compared symbols, scroll and zoom. So one workspace can be on BTC and the next on AAPL with the same indicators. A change in one shows in the others, and your drawings on a symbol are there wherever that symbol is open. **Make a copy** in the layout menu is for changing one without the rest. Thanks to JakeHPark for asking (issue #161).
- **Hotlists in the Screener:** run it on the crypto, US or Indian gainers, losers or volume leaders. The symbols change as the market does.
- **Go to date:** the calendar after the date ranges (`Alt G`) takes the chart to a day, a range or the oldest candle, loading history on the way.
- **Start a replay from a date** or from the oldest candle, and step back a candle. While it runs, `Shift ↓` plays and pauses, and `Shift ←` and `Shift →` step.
- **Quiet and Snooze all** in the Alerts panel: Quiet turns off the sounds while alerts still fire, are logged and reach your webhook, Telegram and email. Snooze all pauses every alert until you resume them. Each alert has its own Quiet and Snooze too.
- **Your own intervals keep a place in the intervals menu** (issue #157): type one there or straight on the chart, say 6h or 3M, and it gets a row like the others, with a star that puts it in the top bar. The × on its row takes it out again. Thanks to JakeHPark for this and the next three.
- **Show a drawing on this interval and below** (issue #159): Visibility has "1h and below" beside "1h and above".
- **Several lines of text on drawings** (issue #160): Shift+Enter starts a new line. Drag the bar at the side of a text or a callout to set its width, and the text wraps to it; **Wrap text** in the drawing's bar turns that on and off. The agent can do both.

### Changed
- **Picking a layout opens it where you are**, also when another workspace has it open. It used to take you to that workspace. **Duplicate** on a workspace gives you another one on the same layout, not a separate copy.
- **One timezone for every chart.** The clock below the chart, Chart settings and Settings → Chart now show and set the same one. It's gone from Settings → General.
- **Longer intervals on Renko, Kagi, Line Break and Point & figure charts are the real candles** in Pine scripts, so a weekly average there is the symbol's own. They used to be put together from the bricks.
- **The price scale stays as you set it when you change the interval** (issue #158): auto-scaling stays off if you turned it off. If the new candles would all be off the screen, the scale moves to them. Another symbol still starts on auto.

### Fixed
- **Long lists stay within Upstox's, Alpaca's and IBKR's limits**, in watchlists, custom indices and the Screener. Upstox prices for a whole list and for every open chart now come in one request (charts update every 2 seconds, not every second), and its limit per half hour is kept to. Alpaca's and IBKR's prices refresh more slowly the longer the list, so charts keep loading.
- **Ctrl+Enter in the agent's box sends the message** on a desk with the Editor beside it. It used to run the open script and bring up the chart.
- **Renaming a chat in the agent's list** no longer pulls the next chat up over it.
- **After hours start at 1 PM on the US market's half days** (issue #155), such as Christmas Eve, and end at 5 PM: the shading used to start at 4 PM. Thanks to TheDifferentOne.
- **No extra candle after the close on a half day** on US stocks from Yahoo with EXT off.
- **Pine's `request.security` sees a longer interval's whole history** (issue #161): a 200-week average on a 4h chart was missing, because the weeks were built from the chart's own candles. They now go back to before the chart starts, and so do scripts with `indicator(timeframe = …)`, also with ADJ or EXT on. Thanks to JakeHPark.
- **The Strategy Lab's portfolio runs load what a strategy reads**: other symbols, other intervals and older weeks. Such strategies used to be refused.
- **A notification card's glow** poked out square past its two bottom corners.
- **OpenCode's new models show up by themselves**: the list used to be read once per launch.
- **ADJ on daily charts of US stocks** lowered the ex-dividend day's own candle as well.
- **The last year's earnings are back** on US stocks, and now show on Indian ones too. They came from Nasdaq's site, which stopped answering and also held up dividends for up to 20 seconds; Yahoo has them. Reports are kept on your computer once seen.
- **ADJ on weekly, monthly and other charts longer than a day** moves only the days before a dividend. It used to lower the whole candle the dividend fell in, its close too.
- **4h and other longer candles with EXT on** count from 4 AM on every day, also when a stock's first trade comes later. From Yahoo, those of the last 60 days no longer have half an hour of the next candle in them.
- **Charts on the same symbol and interval share one live feed**, so there's less to download and fewer requests count towards the exchanges' limits.
- **`barstate.*` and `last_bar_index` inside `request.security`** and in scripts with their own timeframe go by that timeframe's bars, not the chart's, and their drawings land on the right candles.
- **Longer intervals on a Heikin Ashi chart** were averaged twice. `ticker.standard` gives the real prices there now.
- **Alerts from a script no longer fire for candles long past** when more history or another symbol's data comes in, and "Once per bar close" waits for the script's own bar, say a week.
- **Alerts and Screener columns from Pine scripts that read other symbols** work: off the chart they never got that data.
- **The Pine debugger** shows what the chart does: `barstate.islast` was true on every bar, and other symbols were empty.

## 0.4.0 (2026-12-25)

Build your own Opentern: put the chart, the Editor, the agent and any other panel together on a desk of your own, and make as many desks as you like. Agents know their way around them, US stocks show overnight prices, the Screener runs on whole indices, watchlists can be pasted, and your own indices are live and correct everywhere.

### Added
- **Desks:** build your own Opentern. **New desk** (click the desk's name at the top left) opens a blank one; drag in the charts, the Editor, the agent, a watchlist or anything else, and each piece snaps where you hold it. Drop one on the middle of another and they share tabs. Press Enter and it's your desk, with its own workspaces and layouts. Make as many as you like, or start from a ready-made one.
- **Rearrange a desk any time:** drag a panel by its tab, drag the gaps to resize, and double-click a tab to fill the window with it. The drawing tools go to any side too, and the chart's toolbar and date ranges are part of its panel. TernDesk, the one with everything, works the same way: drag the side panel below the chart or the bottom panel beside it.
- **Collapse any panel** beside the main one: click its open tab and it folds to its icons, click an icon to open it again. A panel on its own has a button for it.
- **Desks in their own windows:** open one in a new window (`Ctrl Alt N`), say on another monitor. It comes back there the next time you start Opentern. `Ctrl Alt PageDown` and `Ctrl Alt PageUp` go through your desks.
- **Every workspace is its own:** it remembers its panels and what they show (the Overview's market, the Screener's filters), its Editor files and its agent chat. A new one doesn't ask for a symbol.
- **The agent knows your desks:** ask it to add, move, resize or remove a panel, or to make, switch or rename a desk. When a job needs a panel your desk doesn't have, it works in the background and tells you the result. If you have a desk for that job, it can take you there and bring you back when it's done.
- **Desks in Export and import,** with the layouts saved on them.
- **The agent's other tools work in Opentern:** Claude in Chrome (when it's on by default in your Claude Code), and in Codex the tools of your own MCP servers, which now ask you first instead of failing.
- **How full a chat is:** the agent's usage card shows its context as a bar beside your limits, and a line in the chat marks where it was compacted.
- **The agent can group drawings,** add to a group, rename it and break it up, as you can in the Object tree.
- **The agent keeps up with what's new:** it gives an index an icon or emoji in any colour, shows a date range, changes an alert in place (its message, how often, extended hours), reads overnight prices, hides the drawing tools, sets the default timezone and puts a script on another desk's chart while you stay where you are.
- **Run a script on a desk without a chart** and the chart comes up over it. Have a look and close it, or add it to the desk.
- **Run on:** the ⋯ menu beside Run lists every chart open on any desk, so you can edit a script on one desk and watch it on another. Run keeps to the chart you picked.
- **Hidden files in the Editor's explorer:** `Ctrl H` there shows and hides them.
- **Screen a whole index:** pick one of your indices in the Screener and it runs on the index itself, in a card of its own at the top, and on every member below, with your own scripts and indicators too. Filters only sort through the members.
- **Overnight prices for US stocks** (issue #150): from 8 PM to 4 AM New York time, the nights before a trading day, a moon with stars sits beside the symbol and a purple line shows the overnight price on the chart, like pre-market and after hours. The Overview shows it too, and price alerts on US stocks can watch the extended hours, night included. With EXT on, Alpaca and IBKR charts get the night's candles; Yahoo has none yet, and they'll appear by themselves if it adds them.
- **Charts open over a desk without one** wherever you click for them: a heatmap's tile, a Screener row, an index's member, a watchlist, an alert, a trade in the report. A chart behind another tab, folded, or under a panel that fills the window comes out.
- **Paste a watchlist:** the list's menu has Import, with File (as before) and Paste. Copy a list of tickers, a TradingView export or a table from a spreadsheet or your broker, pick Paste and press `Ctrl V`: what isn't in the list yet is added to it. In a sentence, only words written as tickers count. `Ctrl Z` takes a paste or a file's symbols out again. Thanks to the author of pull request #153.
- **An icon for each of your indices:** choose from over a hundred icons or any emoji, in any colour, when you make or edit one. Until you choose, it gets one that fits its name.
- **Date ranges say what they show:** rest the pointer on 1D, 5D and the others for the candles each one uses (issue #151).
- **Clear a watchlist without deleting it:** Clear list, beside Delete list in the list's menu, takes out every symbol and section and keeps the list's name, place and alerts. Handy before importing a file into it. `Ctrl Z` brings them back until something new goes into the list. Thanks to the author of pull request #152.
- **A default timezone** in Settings → General. Charts use it unless you gave them their own from the clock below the chart.

### Changed
- **A clearer Screener:** every row has the symbol's logo, its change in a green or red pill and a small chart of its last bars, and Add indicator sits beside Add filter and opens the list of indicators right away.
- **The Screener and Strategy Lab run on your own lists:** your watchlists and your indices. The three ready-made lists are gone.
- **The Indices tab is easier to read:** brighter numbers in the Screener's look, and how far back the index goes is beside its price.
- **Symbols without a logo** get a softly tinted disc with their first letter in the same colour.
- **Nicer tooltips** everywhere: a small card that points at its button, with shortcuts drawn as keys.
- **Markets go by their names:** NYSE · NASDAQ and NSE · BSE instead of US and Indian markets.
- **Themes fade into each other** when you switch, instead of flickering.
- **Everything that opens and folds glides** the way panels do: sections, filters, folders, the chart's legend.
- **Clearer greens and reds on the heatmaps:** small moves are a shade of the same colour, not a greyed one. Light themes go from pale to deep in even steps, so the size of a move shows at a glance, with text that reads on every tile.
- **Bar change and Volume in the status line** show on their own too, without the open, high, low and close.
- **Small panels fold their buttons** into icons and menus, so nothing overlaps or gets cut off.
- **Updates say so in the title row:** "Update available" beside the buttons at the top right, filling up as it downloads, then "Restart Opentern". It was a small icon in the right-hand bar. Notification cards now start below the title row.
- **Hidden drawing tools leave a small button** in the chart's corner. Rest the pointer on it and all the tools open over the chart; click it and the toolbar is back in its place.
- **A softer Send button** in the agent panel, in the shape of the app's other buttons.
- The rows at the top stand closer together, for a taller chart.
- **The bottom panels are one rounded card,** like the side panel. Short of room, its tabs are icons.
- **Market overview is now Overview.** It sits with the theme switch and Settings at the top right.
- Log, auto and % are only on the price scale now, not in the date range bar too.

### Fixed
- **OpenCode in Ask first** now asks before the tools of your other MCP servers too, and what you denied in your own OpenCode settings stays denied.
- **Custom indices show one value everywhere,** and it's live: the header, the table, the list, Compare and the map could differ. After a rebalance or an edit, an index's price kept its old weights until you restarted.
- **An index moves with all its members:** currencies, commodities and world indices in it stood still until the next day. A stock split no longer makes it jump, and members in different currencies weigh what they're worth.
- **Indices load without stalling the app,** and an index of many stocks on a chart makes far fewer requests, so everything else stays quick.
- **Prices no longer go stale** on desks in other windows, and Opentern only follows what's on screen (plus your alerts and paper trades).
- **Undo and Delete** no longer change a chart's drawings while the chart is out of sight, and a snapshot of a desk without charts is of the desk.
- **When the agent runs the Strategy Lab,** the best run no longer shows before its cursor presses Run.
- **The agent's limits** never read over 100%, or show the last window's figure after it has reset.
- **A day missing from Yahoo's daily candles** is put together from its hourly ones. It had left a gap on some charts and made that stock's change read from the day before.
- **IBKR:** charts with EXT on no longer add flat candles while the market is shut, and with EXT off, stocks outside the US keep to their own market's hours.
- The Screener showed cheap coins with only two decimals (TRX at 0.28).
- **Files that aren't UTF-8 in the Editor** (Excel's plain CSV, UTF-16) opened blank, and typing and saving replaced what was in them. They open as they read and are saved the way they came; a file that isn't text doesn't open.
- **CSV files** split at semicolons, tabs and bars too, whichever the file uses, and Excel's mark at the start or a quote nobody closed no longer upsets the columns. Large ones open about ten times faster and scroll smoothly.
- **Strategies** (issue #147): with strict margin, an order that only closes the position, or whose new side the largest position allowed makes smaller, is no longer turned away. A trailing stop doesn't carry over to the next position when that one opens right after. A reversal at the bar's close stops halfway when its closing side breaks a risk rule, as it already did within the bar.
- **A layout keeps scripts that can't run yet:** Python that is still starting, fails or waits for your yes, and Pine that doesn't compile, lost their inputs and colours, or their place in the layout, with the next save. A Python script that fails as a layout opens now shows why in the chart's legend.
- **Applying an indicator template** also replaces scripts that were still starting, and no longer runs a script twice (issue #147).
- **Layouts and desks that can't be read** are always named in a notification, also when none of them can (issue #147).
- **Pine:** `ta.valuewhen` passes on the type of its source, so calls that depend on it pick the right function; the same for `math.max`, `math.min`, `math.abs`, `ta.change`, `array.from`, `str.split` and `ta.pivot_point_levels` (issue #147).
- **The agent adds an indicator with a style in one step,** which always failed, and sets a script's inputs and style as it adds it (issue #147).
- **The agent's CSV files and tables:** headings with a comma are quoted, trades with a line break in their comment stay whole, a script's column in the Screener has its name, and small amounts and prices keep their decimals (a profit in BTC no longer reads 0.00).
- **JavaScript and TypeScript scripts** run on a newer engine, with memory bugs in the old one fixed (RUSTSEC-2026-0709).

## 0.3.30 (2026-12-22)

Agents can change far more of the app, with a glowing dot showing where they work, their own modes and `/` commands, and lighter, quicker messages; symbol search opens exactly what you type; hotlists cover every crypto exchange; indicator lines can be dashed or dotted; Telegram alerts are easier to read.

### Added
- **Crypto hotlists from every exchange:** the movers come from Binance, Bybit, OKX, Coinbase and Bitfinex. Each coin shows once, from the exchange where it trades the most, with that exchange's own price and change, and only coins trading at least $1M a day. Hover a row to see its exchange.
- **"Delisted"** shows in the legend of a pair its exchange stopped trading, so it's clear why the chart ends.
- **Symbol search finds delisted pairs** on Binance (spot and perpetuals), tagged "Delisted", so their old charts can still be opened.
- **Dashed and dotted indicator lines** (issue #148): each line in an indicator's Style tab has a Solid / Dashed / Dotted picker beside its colour and width, so lines like EMA 9, EMA 21 and VWAP are easy to tell apart. It's kept with layouts, templates and indicator defaults, and the agent can set it too.
- **New alerts remember how to tell you:** each new alert starts with the last one's "Notify me" choices (notification, sound and its tone, webhook, Telegram, email), so Telegram picked once isn't missed the next time. This includes alerts the agent sets. If Telegram or email isn't set up any more, it starts off and says where to set it up.
- Clicking the **Update available** notification makes the update button in the right-hand bar light up and breathe a few times, so it's easy to find.
- **The agent can do more of what you can:** change the chart and app settings (volume, countdown, time zone, margins, extended hours, logos, number style, alert sound, what happens when Opentern is closed), the font, multi-chart sync and how new charts start, the magnet, and hide or lock every drawing. It can also save or copy a chart picture. You see each change happen where it shows: the agent's cursor presses the button, the price tag or the clock, chart types melt into each other, and going to a date or zooming glides there.
- **Each agent's own modes:** Claude and Antigravity offer Ask first, Accept edits, Auto and Plan; Codex Ask first and Auto; OpenCode Ask first, Build and Plan. Each agent remembers the one you picked.
- **Slash commands in the agent panel:** type `/` and the agent's own commands show above the message box, narrowing as you type. Arrow keys pick one, Tab fills it in and Enter runs it, as in the agents' terminal apps. Codex gets `/compact`, `/review` and your skills.

### Changed
- **The agent's cursor** is a small glowing dot in the agent's own colour, its name beside it in a box of the same colour, clear of what it points at. It trails light as it moves and ripples when it presses.
- **Agents are cheaper and quicker on every message:** Opentern's tools take about a third of the space they did, the full how-to is read only when needed, and answers are compact. The agent gets only a few lines about Opentern, so a chat works like the same agent in a terminal.
- Telegram alerts look better: a coloured dot and a bold headline that says what happened ("🟢 BTCUSDT crossed up 45,627.68"), then lined-up rows with the price now, today's change (when the symbol is in a watchlist), the exchange, interval and list, and your own message below.
- A saved Telegram token, email password or data provider key shows as a filled box of dots, so it's clear it's there; paste over it to replace it. Saving a new Telegram token or email password says "Saved in your keychain."
- Buttons no longer get a ring under the pointer (it was cut off at the edges of some panels); their fill and border still change.
- Every number box (Strategy Lab, paper trading, Chart settings, colours, strategy properties, indicator levels) is the app's own: click to type, ↑ and ↓ to step. Units sit after the box.
- The India hotlist follows NSE's NIFTY 50 list, checked weekly. It had six companies that left the index and missed six that joined (Tata Motors' passenger car business, TMPV, was missing).

### Fixed
- **See-through candles** no longer make the open, high, low and close values, the bar change and the last price's label and line see-through too (issue #149).
- **Symbol search:** typing a ticker and pressing Enter opens exactly that ticker at once, instead of waiting a second and sometimes opening a near match. Results also show up about ten times faster as you type.
- **Hotlists and the crypto market map** no longer show pairs an exchange stopped trading (a delisted coin was the top gainer at +65%), and coins with the same change keep their places.
- The **bar countdown** no longer sits at 00:00 on a pair that stopped trading.
- **Footprints stuck loading** in the first hour after the computer starts (Windows and macOS; issue #147).
- **Footprints on Binance perpetuals** show up in seconds instead of over a minute on busy pairs like BTCUSDT.P: today's trades come in 10 minutes at a time, newest first.
- **Weekly and monthly volume profiles** on US shares counted each Monday in the week before (and the 1st of the month in the month before); issue #147.
- **Strict margin calls** match TradingView when a reversal can't cover its margin (say, sized at the close and filled at a slightly higher open): the order doesn't fill and the position stays, instead of reversing and trimming the new side.
- **Older bars for volume profiles** are asked for again after a failed download, instead of never (issue #147).
- **Trailing stops** (`strategy.exit` with `trail_points` or `trail_price`) no longer carry over from an earlier position: a position closed another way (a reversal, say) could leave its best price behind, and the next one exited on its first bar. A test strategy now matches TradingView trade for trade.
- **Backtests with stop or limit entries:** an entry's stop loss or target could fill at a price from before the entry, inside the same bar. Exits now see only the prices after it. `strategy.margin_liquidation_price` follows the margin rule you picked.
- **Paper trading in another currency:** until a position's exchange rate had loaded, the account could look out of money and a false margin call could close everything. Nothing is closed on a guess now. Flipping a position also drops the old side's stop loss and take profit, and the order form's prices follow the chart when you change symbol.
- **"Once per bar" price and line alerts** set on another interval than the chart's count that interval's bars.
- **Strategy Lab** gives the same numbers as the Strategy Report, a Bayesian search finds the same results on every computer, and Portfolio says so when it can't run a strategy on other symbols.
- **Screener filters** on closed bars use the last bar as soon as its market closes.
- **Custom indices:** a member whose prices only failed to load is asked for again after a minute instead of being taken for delisted; a new index waits for it; and an index whose member really is gone carries on without it instead of staying blank.
- **Seasonality** no longer crashes when you point at the chart with many years on it, and tries again after a failed download.
- **A layout that can't be read** says so instead of doing nothing, and is never saved over: if it's the one open at launch, you get an untitled layout.
- **Settings that couldn't be saved** (the Screener's, Strategy Lab's, Order flow's, the ones in Settings) say so and are tried again.
- **One damaged entry** no longer loses a whole watchlist, layout, paper account, index list or agent chat history: everything else opens. Custom indices and paired devices that couldn't be saved are saved once they can be.
- **The Editor** writes files whole, so a crash or a full disk can't leave half of one, and asks before Save replaces a file that was changed outside Opentern.
- **Python scripts** that don't load are tried less and less often, with one message instead of one a second, and long logs with accents or emoji no longer crash.
- **Renaming a script** is followed by charts in other windows and ones a smaller grid hides.
- **Panes and templates:** removing an indicator that shares a pane with a compared symbol keeps the pane, chart templates remember a compared symbol's pane, and Renko and similar charts stay where they are when older bars load.
- **Pine:** `chart.is_heikinashi`, `chart.is_renko`, `chart.is_standard` and the like say what the chart really is. `array.percentrank` with an `na`, `ta.alma` with a huge length and an input whose limits are the wrong way round no longer stop a script.
- **Stop** in the agent panel works while Codex, Antigravity or OpenCode is still starting. The agent can draw ahead of the latest bar, and deleting a watchlist for you no longer switches the one that's open.
- **Yahoo, Bybit and Interactive Brokers** (a gateway on another computer) follow a changed proxy without a restart, and symbol search has all of Bybit's pairs.

## 0.3.29 (2026-12-20)

Footprint charts show what was bought and sold at each price, volume profiles are built from smaller bars, Pine errors say what's wrong and how to fix it, pivots and Seasonality do more, and backtests count more like a broker.

### Added
- **Footprint charts** for crypto: pick Footprint in the bars style menu to see what was sold (left) and bought (right) at each price inside every bar, with the busiest price outlined, imbalances marked, and the bar's delta and total under it. They come from the exchange's own trades (Binance, Bybit, OKX and Kraken), never an estimate; a bar whose trades aren't all there stays a candle. Row size and imbalance are in Chart settings → Symbol.
- **Pine's `request.footprint`**, with the `footprint` and `volume_row` types: on those same markets scripts read the same numbers; anywhere else it's `na`, so scripts that only use footprints where there are any still run. Asked for in discussion #143.
- **Pinning files in the Editor:** right-click a file → Pin shows it at the top of the explorer too, for quick access; it stays in its folder.
- **Ctrl Shift T** in the Editor reopens the file you closed last.
- **Dots in the Editor:** green on a script that's on the chart, amber on a file with unsaved changes.
- **Coloured brackets** in the Editor: each pair in its own colour by depth, a stray one in red.
- **Up/Down Volume** is in Indicators: each bar's volume split into up and down by the smaller bars inside it, with a notch at the difference, worked out with TradingView's own code.
- **Seasonality** in Indicators is a table now, as on TradingView: each month's change by year, with the average, standard deviation and share of rises, and a box on the chart showing where an average month would end. The lines per year are still there as Seasonality by Year.
- **Bollinger Bars** are in Indicators: the open to close in green or red, the rest of each bar up to its high and low in blue, as on TradingView.
- **Pivot Points Standard:** pivots of 2, 3, 5 and 10 years, and "Use daily-based values", on by default as on TradingView: the levels come from the symbol's daily bars on any interval, so a stock's pivots on a 5-minute chart match its daily ones. Each level has its own switch and colour, and once the market has closed the next session's levels show.
- **Reordering the Editor's tabs:** drag an open file's tab left or right.

### Changed
- Closing Opentern with several unsaved files offers **Save all**.
- Settings → Editor: "Save files automatically" is now **Autosave**.
- Buttons light up clearly under the pointer.
- **Volume profiles** (Visible Range, Session, Fixed Range and Anchored) are built from the smaller bars inside the chart's, as on TradingView, so the volume sits at the prices where it traded. Rows are whole ticks high.
- **Clearer Pine errors:** common slips say what's wrong and how to fix it, on the right line: `=` instead of `==`, `&&`, `;`, a missing `=>`, an `else` without its `if`, an empty `if`. Misspelt names get a suggestion ("Did you mean ta.sma()?").
- **Pine is stricter where TradingView is:** declaring a name twice, the wrong number of names for a tuple, text where a number goes, or a number used as true or false (v6) are errors instead of running with odd results.

### Fixed
- **Antigravity in Auto** no longer asks before each of Opentern's own tools (its 1.6 update changed how it names them).
- **Script tables that fill their pane** stay clear of the indicator's name and values, and their text shrinks to fit thin rows.
- **The agent's undo across workspaces:** a change to a chart's indicators, drawings or symbol isn't forgotten when you ask from another workspace; it can be taken back once you switch to that one. New candle colours no longer make it think the indicators changed (issue #145).
- **"Apply to all charts"** reaches charts in their own windows in the other workspaces too.
- **Long histories on big intervals** (Binance and Coinbase, e.g. thousands of weekly bars) load instead of failing (issue #145).
- **Bybit's temporary bans** are no longer mistaken for a country block when the refusal page only mentions a region, so Opentern waits them out (issue #145).
- **Deleting a picture** also takes it out of notes in subfolders, and pictures linked by a full `file:///` path show on Windows (issue #145).
- **Renaming only the case** of a file or folder (notes.md to Notes.md) works on Windows and macOS (issue #145).
- **Importing and exporting** never touch a file of yours with a similar name (issue #145).
- **The agent's debugger** opens a script once whatever way its path is written, and only from the scripts folder (issue #145).
- **Arrays, maps and objects inside `request.security` with lookahead** no longer collect the same bar again on every chart bar.
- **A bracket that's never closed** is named, on its own line ("Missing ')'"), instead of "Expected ','".
- **A script that doesn't work yet isn't added to the chart** as an empty row: it opens in the Editor at the line with the error. One that worked before keeps running as it last did. Reported in discussion #143.
- **Strategies that reverse at full size actually reverse:** the short side of a long-and-short strategy at 100% of equity never opened (the exit commission left it a hair short of margin). It now opens at what the account can pay for, and orders are sized on equity after the open trade's commission.
- **Margin calls work like a broker's:** they come once equity falls below the maintenance margin (half the margin in use, as in paper trading), sell just enough to cover the full margin, and fill where equity crossed that line rather than at the bar's high or low. Strategy settings → Margin calls → Strict brings back TradingView's rules.
- **Strategy Report:** buy & hold runs from the first trade's entry and CAGR counts closed trades only, as on TradingView.
- **Auto Fib Retracement** finds its pivots with TradingView's ATR-based deviation, and **Auto Fib Extension** uses TradingView's own pivot search, so both pick the same legs as TradingView. Both have all 22 of TradingView's levels (the extra ones off by default), and their labels read like TradingView's.
- **Indicator colours as on TradingView:** Median (red median, lime and fuchsia bands, blue EMA, filled between the median and its EMA), Bull Bear Power (green above zero, red below, with a zero line), ADX (red), the Linear Regression Channel's lines and the RSI-based MA's yellow.
- **Currency pairs at the weekend:** Yahoo's latest price no longer makes a Saturday of its own on daily charts, and the watchlist shows Friday's change instead of 0%.
- **Pivot Points Standard's labels** are rounded to the symbol's price step.

## 0.3.28 (2026-12-19)

The Editor holds Markdown notes with images, text and CSV files as well as scripts, keeps your work with undo, autosave and a question before closing, and lets you arrange its files; the agent can set everything in an indicator's settings and do much more; Cumulative Volume Delta loads faster.

### Added
- **Cumulative Volume Delta as a line:** its settings have a Style, Candles (as before) or Line. Thanks to the people in discussion #144.
- **Editing queued messages in the agent panel:** while the agent works, Up in an empty box takes what's queued back into it. **Ctrl Enter sends now:** the agent stops what it's doing and gets your message at once.
- **The agent sets everything in an indicator's settings:** colours, line widths and styles, levels, fills, labels on the price scale, precision, the intervals it shows on, and the Defaults menu (reset, save as default, factory defaults). A source can be another indicator's plot. Undo takes each change back.
- **More for the agent to work with:** bars of any symbol or interval without changing your chart; a symbol's facts (exchange, tick size, session hours); an indicator's values bar by bar; writing bars, indicator values, a strategy's trades or the screener's rows straight to a CSV file in the scripts folder; running a Pine script in the debugger to see why it misbehaves; and alerts it sets for you that note in its chat when they fire (it hears of them with your next message).
- **Antigravity's models before the first message:** opening its model menu in a new chat lists them (it opens the chat's session, without sending anything), and picking one switches the chat at once.
- **Markdown notes, written as they read:** a .md file in the Editor is its own live preview. Headings, lists, tables, code, quotes, callouts and links look finished as you type, and the markup shows only where the cursor is. Tick a task by clicking its box; Enter carries a list on, Tab nests it, Ctrl B and Ctrl I make text bold and italic, and plain again.
- **Images in notes:** paste one, drop it on the note, or pick "Insert an image" in the Editor's ⋯ menu. They're kept in an attachments folder beside your files, at the bottom of the explorer, and open in a tab of their own. `![name|300](file.png)` sets a width, and `![[file.png]]` works too. Images on the web aren't loaded; they show as links.
- **Resizing images in notes:** drag an image's right edge, bottom or corner; a double click there puts its own size back. Deleting an image takes its whole line of markup with it, and deleting the file takes it out of every note that shows it.
- **Undo, redo and save buttons** in the Editor, beside its ⋯ menu. Ctrl Z undoes and Ctrl Y (or Ctrl Shift Z) redoes.
- **Ctrl T in the Editor makes a new file:** it asks which type, or always makes the one you pick in Settings → Editor.
- **Files can save themselves:** Settings → Editor → Save files automatically.
- **Unsaved changes are asked about** when you close a file or Opentern: Save, Don't save or Cancel. Closing Opentern used to lose them.
- **The agent types every kind of file:** notes, text and CSV files write themselves in as scripts do, also ones it makes with a command or an export.
- **The Editor's shortcuts can be changed** in Settings → Keyboard shortcuts, like the rest.
- **Settings → Editor:** the folder for the Editor's files, the one for attachments, and a button to the Editor's keyboard shortcuts.
- **Text and CSV files in the Editor:** + has a Text file group (.txt, .md, .csv). A CSV opens as a table, with a button to edit it as text. Renaming a file to .txt or .md turns it into one. An `AGENTS.md` in the scripts folder is passed to the agent as your instructions.
- **Arranging the Editor's explorer:** drag files and folders above or below each other (a line shows where they'll go) and the order is kept; drag onto a folder to move them into it. Ctrl click picks several and Shift click a run of them, to drag, move or delete together. Holding a dragged row near the top or bottom scrolls the list. Dropping a file on the code opens it.
- **Moving scripts and folders in the Editor:** drag a script or a folder onto a folder, onto a script (it goes into that script's folder) or onto Files (the top), or pick "Move to" in its menu. Tabs and scripts on the chart follow.

### Changed
- **The Script Editor is now the Editor**, since it holds notes, data and images too.
- **Settings always fills the window**, whatever the bottom panel's size; an open side panel steps aside and comes back when you close it.
- **Room past the end of a file** in the Editor: scroll its last lines up instead of writing at the bottom edge. Enter near the bottom brings the new line up by itself.
- **The Editor's tabs scroll** with the mouse wheel or two fingers when they don't fit, and the open file's tab stays in sight.
- **Indicators that read a lower timeframe load much faster**, like Cumulative Volume Delta: the newest candles show in about a second, and the older ones fill in behind them.
- **The agent's cursor** shows it changing an indicator's settings, as it does its other actions.
- **Deleting scripts in the Editor** (issue #142): Delete in a script's menu deletes it at once, without a second click, and the menu always has it now. For a script on the chart, Delete (from the menu or the key) asks first, over the editor, and takes it off the chart too.
- **The agent chat's scrollbar** can be seen and dragged, shows while you scroll, and never covers the messages.
- **Export takes everything in the Editor's folder:** notes, data and images as well as scripts. Hidden files, installed packages and programs stay out. Importing a file with instructions for your agent (`AGENTS.md`) says so first.
- **Ctrl K is a chord in the Editor**, as in VS Code and TradingView's Pine Editor (issue #134): Ctrl K then Ctrl C comments the lines, Ctrl K then Ctrl U uncomments them. Ctrl / still comments or uncomments in one go. The status bar shows what Ctrl K is waiting for. Thanks to the author of pull request #135 for the feedback.

### Fixed
- **Ctrl W in the Editor** could close the workspace instead of the file, when the cursor wasn't in the text. It goes to whichever you last clicked now.
- **The Editor's Outline** opened again after a restart or a workspace switch once you'd closed it. It stays closed now until you open it.
- **OpenCode wasn't found** with its Rune desktop app on the dev or beta channel (issue #139), or with the CLI from Snap, Scoop, Chocolatey, Nix, MacPorts, asdf, nodenv, nvm for Windows or npm in a folder of your choosing. Every OpenCode desktop build is found now, on macOS, Windows and Linux, and so is the CLI that macOS's OpenCode app links with "Install CLI".
- **Bybit refusing your region** (it refuses the United States and mainland China, also through a proxy or VPN server there) now says so, instead of "The data service answered with an error (403)".
- **Tables in a narrow agent panel** were cut off at the edge with their words broken mid-word, and everything after them in the reply was cut off too. Columns now shrink to fit, and a table too wide for the panel shows each row as a small card.
- **"Yahoo is limiting requests" after a few symbol changes** with several charts of one symbol (issue #137). Each chart fetched the symbol's dividends, splits and earnings on its own; now they're fetched once and shared, so a change sends about half as many requests, and switching back within the hour sends none for them. Yahoo's requests are also spread out a little rather than sent all at once.
- **Pre-market and after-hours charts from Yahoo** (EXT on) filled with extra flat candles between the real ones, a new one every few seconds, and they stayed after a restart (issue #15). The live price now moves the current candle as it does in regular hours, and the extra candles already saved are removed once. Hourly candles also start a new one at the open and at 16:00, as Yahoo's own do.
- **Volume from Interactive Brokers** (issue #15): history was 40 times too small for AAPL (the gateway sends it scaled down), and live candles came out far too high. Live volume now comes from the gateway's exact day total, not the rounded one it shows ("1.2M"). Upstox's live volume no longer spikes after a reply that left it out.
- **Commenting lines out** (Ctrl / or Ctrl K) could close the app when their indentation mixed ordinary and other spaces (a no-break or full-width space). Thanks to the author of issue #136 for this and the fixes below.
- **Emoji after Arabic text** (or other script whose letters join) drew in the wrong place, sometimes over the letters next to them.
- **The agent's undo** can take back a new interval or symbol it set on a chart. It used to lose track of the chart, and of the chart's other changes once you switched workspaces and back. A forced undo no longer puts a look from another workspace onto the charts in front of you.
- **Your own Pine libraries:** a file in a folder below `libraries/<Author>/` goes by its `library()` title again, and "Add this library" no longer makes a file (like `Name-+1.pine`) that the import can't find.
- **The agent's undo of an indicator's look:** a change to only its colours or style wasn't recorded, so undo took back the change before it instead (even removing the indicator). The agent also set a price input as text, and took any colour or choice it was given without checking it.
- **The agent renaming a layout** that couldn't be read now says so, instead of saving it empty.

## 0.3.27 (2026-12-17)

The Script Editor gets find and replace, go to line and more keys, emoji show in full colour everywhere, agents are found however you installed them, and a few Pine scripts that failed now run.

### Added
- **Find and Replace in the Script Editor** (issue #134): Ctrl F finds and Ctrl H replaces, with match case, whole word and regular expressions (`$1` puts back a group). Matches are lit in the code and marked on the minimap; Enter and Shift Enter, or F3 and Shift F3, step through them. Replace all is one undo. With nothing selected, Find looks for the word the cursor is in. Thanks to the author of pull request #135 for that one, and for the request itself.
- **Go to line:** Ctrl G, or click "Ln, Col" in the editor's status bar. `120:5` goes to a column too. It stays open for the next line until you press Esc.
- **The Script Editor's keys** are listed in Settings → Keyboard shortcuts.
- **Page Up and Page Down** move through the code a page at a time; with Shift they select.
- **Ctrl K comments lines** and uncomments them again, as Ctrl / does.

### Changed
- The agent panel's account menu shows just the names. Each account's folder is in Settings → Agents.
- Commenting the line the cursor is in keeps the cursor in its place instead of selecting the line.
- **Agents are found however you installed them.** Having the OpenCode or ChatGPT (Codex) desktop app is enough: Opentern uses the command-line tool inside it. Installs from Bun, pnpm, Yarn, nvm, mise and others are found too, also when Opentern is opened from the Dock or a launcher. Claude Code and Antigravity still need their CLI.

### Fixed
- **OpenCode installed with npm on Windows** showed as not installed. On Linux, OpenCode's desktop app could be taken for its command-line tool.
- **Emoji** that drew as empty boxes (🤣 🙂 🤔 🥳 🟢 and hundreds more) now show in full colour wherever text does: chart text, scripts' tables and labels, the Script Editor, agent chats, and the names of watchlists, layouts and workspaces. Every emoji is there, with flags, skin tones and families as one picture.
- **Styled letters in scripts' tables and labels** (𝐁𝐨𝐥𝐝, 𝘐𝘵𝘢𝘭𝘪𝘤, 𝒮𝒸𝓇𝒾𝓅𝓉) drew as empty boxes. They now draw on every computer.
- **A library's `var` settings** that never change can be read by its functions, as on TradingView. Libraries that do this failed to load.
- **Text plus na** now adds nothing, as on TradingView: `"5.22" + na` is "5.22", not "5.22NaN".

## 0.3.26 (2026-12-17)

The agent does much more: market overview charts, templates and layouts, every kind of alert, news, recolouring and undo. Your own Pine libraries work by version, two popular community libraries are built in, and a few Pine and chart bugs are fixed.

### Added
- **The agent draws alerts and works the replay.** A price alert's line is drawn across the chart by its cursor. A replay starts with the cut moving to its bar, and the agent presses Play, Step, the speed and Close on the replay's bar; several steps go one bar after another.
- **You see what the agent removes and adds.** Drawings and indicators go as its cursor clicks them, and watchlist symbols come in and go row by row.
- **The agent can pick the screener's columns,** so "hide everything but price, change and my indicators" works.
- **The agent can set how wide the side panel is.** Panels it resizes glide to their new size.
- **The agent works the market overview's charts.** Ask it for Performance, Leaders and laggards, Returns by period, Rotation, Correlation or Contribution, in the US, India or crypto, for every sector or the members of one, over any period. It can show only the best or worst few lines. It also reads every number behind each chart, the whole correlation table included, so it can tell you who leads, what's turning, what moves together and what drove the market. The same goes for your custom indices' charts.
- **The agent saves and uses templates and layouts:** chart looks, sets of indicators, screener setups and whole layouts. "Save this as my morning scan" works, and so does making a watchlist from a screen.
- **The agent recolours charts and changes the theme.** Candles, background and grid, on one chart, the workspace or everywhere; the new look sweeps across the chart as its cursor paints it.
- **The agent takes back its own changes.** "No, put that back" undoes what it last did to the charts, drawings, watchlists, alerts, screener or panels. If you've changed the same thing since, it asks first.
- **The agent makes every kind of alert:** a move in %, a line you or it drew, a script's own alerts, and every symbol in a watchlist at once.
- **The agent reads the news** for any symbol, so you can ask why something is moving.
- **The agent opens the side panels and flags symbols** in your watchlists.
- **Your own Pine libraries, by version.** A script that imports a library Opentern doesn't have shows "Add this library" under its error: it makes the file where that import looks (`libraries/<Author>/<Name>-<version>.pine` in your scripts folder) and opens it for you to paste the library's code. Several versions of a library can sit side by side, and a script asking for one you don't have runs with the nearest one, saying which in its log. Libraries anywhere else in the scripts folder still work by their name.
- **Two popular community Pine libraries:** jdehorty's KernelFunctions and MLExtensions, every version, shipped unchanged (MPL-2.0). Scripts that import them now run as they are, Machine Learning: Lorentzian Classification among them.
- **New script asks what you're making.** The Script Editor's new-file menu has Indicator, Strategy and Library; Indicator and Strategy then ask for the language. The new script starts empty, with "Write your indicator here" (or strategy, or library) in grey until you type.

### Changed
- **The agent's cursor and what it does happen together.** A tab, symbol, interval or panel changes as the cursor clicks it, not before.
- **The Script Editor's Problems, Output and Debug panel can be resized** by dragging its top edge; its handle and the explorer's look like the side panels'.
- The Script Editor's file search says "Search".
- **The Script Editor's explorer lights one row:** the one you last picked, or the open script. Its ⋯ menu is now just a button to hide the sidebar (the scripts folder still opens from the editor's ⋯), New script and New folder have simpler icons, the play button is softer, and the code starts a little lower under its path.
- **The side panel lines up with a maximized bottom panel.**
- **The trading sessions beside the clock look like the rest of the bottom bar:** plain text with a flag, instead of green pills.
- **It clicks only what it changes.** Running the Strategy Lab no longer ticks inputs that were already on, and adding an indicator, an alert or a replay no longer clicks their buttons in the top bar.

### Fixed
- **`ta.dev`, `ta.cci` and `ta.vwma` with `na` values** (issue #133): `ta.dev` and `ta.cci` gave `na` for a whole window after one `na`, and `ta.vwma` averaged a different set of bars above and below the line when the price was `na` but the volume wasn't. Both now skip an `na` bar whole, as `ta.sma` and `ta.stdev` do.
- **A v5 library imported by a v6 script** can give an argument twice, as v5 allows, in calls and in methods; the script itself still may not (issue #133).
- **A tab typed inside a Pine string stays a tab** instead of turning into four spaces (issue #133).
- **An overlay indicator moved into a pane of its own** drew its `force_overlay` drawings twice, in its pane as well as on the price chart, and fitted its pane's scale to them (issue #133).

## 0.3.25 (2026-12-17)

You can watch the agent work all over the app, TradingView's official Pine libraries are built in, OpenCode joins the agent panel, and you pick where each market's prices come from.

### Added
- **Watch the agent work.** When an agent does something in the app, its cursor (a pill with its name) shows you. On the chart it glides to each drawing and draws it point by point, and the indicators and scripts it adds draw in from the left. In the Screener and Strategy Lab it sets the filters or inputs, presses Run and the results come in; it opens the Strategy Report, Indices, the market overview and Seasonality the same way. Scripts type themselves into the Script Editor as the agent writes them, the replaced lines lit red first. Claude Code's code types in live; the other agents' changes play once they're made. A click shows everything at once, and Settings → General → Agent animations turns it all off.
- **TradingView's official Pine libraries.** `import` works with fifteen libraries by TradingView and PineCoders, shipped unchanged: ta, Color, RelativeValue, RiskMetrics, Strategy, TechnicalRating, ValueAtTime, ZigZag, Alerts, ConditionalAverages, getSeries, lower_tf, Strings, Time and VisibleChart. The older versions that scripts still use are in too (seven of ta alone), so TradingView's own Cumulative Volume Delta script runs. Issue #132.
- **Cumulative Volume Delta and Technical Ratings** are in the Indicators dialog, worked out with TradingView's own library code.
- **OpenCode in the agent panel.** If you use [OpenCode](https://opencode.ai), add it in Settings → Agents and chat with it beside the chart, like Claude Code, Codex and Antigravity: it sees the chart, writes and runs your scripts, and asks first when you pick Ask first. OpenCode runs your own choice of model, including its free ones and local models in Ollama or LM Studio, so a chat can stay on your computer. The model menu groups OpenCode's models by where they run: on your computer, paid, then free (no paid group on a free plan). Pick the model and effort in the panel or in Settings. Asked for in issue #98.
- **Settings → Agents.** Add the agents you use with "Add agent": it finds the CLI (or links its install page) and shows how to sign in, then the agent appears in the panel. The panel lists only the agents you added, and goes straight to it when there's one. Each agent's card shows whether it's signed in, its version and where it's installed, its accounts side by side with their folders, and its model beside an effort slider; you can also remove it from the panel. Give your accounts names of your own, like Personal and Work: they're only kept in Opentern, and the panel's account menu shows them with their folders. Adding one says when it's ready (and when it still needs installing or signing in), and keeps checking by itself. Agents you've already chatted with are added for you.
- **Pick where each market's prices come from.** Settings → Data providers → Sources has a source for US stocks (Yahoo, Alpaca or IBKR), Indian stocks (Yahoo, Upstox or IBKR) and forex (Yahoo or OANDA). Auto uses the source you have keys for, else Yahoo. Test loads a few prices from the source before you save, and a source you pick stays picked, so a chart never quietly switches to another. Saved keys stay when you switch; Remove saved keys deletes them on Save. Thanks to the author of pull request #127.
- **Import a watchlist from a file.** A new list's "Import from file" button (also in the list's menu) takes a TradingView watchlist export (sections included), a plain list of tickers, or a CSV or TSV with a Symbol or Ticker column, like a broker's holdings export. Tickers can be written about any way: with or without an exchange (NASDAQ:AAPL, AAPL), Yahoo-style (RELIANCE.NS), with an ending Opentern doesn't use (AAPL.XYZ), or as pairs with a slash or dash (ETH/BTC, SUI-USDC), which always keep their quote currency. Symbols come in in the file's order, and anything that couldn't be found is listed once it's done. Thanks to the author of Discussions #125.
- **Screener templates.** Save template, under the filters, keeps the screener's indicators (with their settings), filters and hidden columns under a name. Pick it in Templates, beside Hidden, and it's set up and run in one click, on whichever list and interval you're on.
- **Turn a screen into a watchlist.** Create new list, above the screener's results, makes a new watchlist of every symbol that passes the filters, in the table's order, ready to be named. Also from Discussions #125.
- **The agent can size the bottom panel** (small, half, large, full or a percentage), so it can show you the chart and a report together.

### Changed
- **The up/down colour choices in Chart settings sit one under the other,** each with its candles, so they're easier to read and pick.
- **Pine scripts run much more like they do on TradingView.** Libraries keep their own names and settings apart from your script's. Averages, sums and deviations (`ta.sma`, `ta.ema`, `ta.rma`, `ta.stdev`, `math.sum`) skip bars with no value instead of going blank for a while after one. Scripts that read the visible part of the chart follow it as you scroll and zoom. Triple-quoted strings, typed loop variables and several habits of older scripts (version 5 and before) are understood. Of about a thousand published scripts, 908 now run, up from 865.

### Fixed
- **Code scrolled sideways in the Script Editor no longer shows through the line numbers.**
- **Strategy Lab's results no longer overlap.** With several inputs the columns ran into each other; each is now as wide as its values, and the table scrolls sideways when they don't all fit.
- **Candles drawn by scripts show their values in their own colour.** The high, low and close in the chart's legend were black, and the price scale had four tags instead of one.
- **Errors in the Script Editor can be copied.** Each one under Problems has a copy button, and a long one wraps instead of running off the edge. Issue #132.
- **Changes that can't be saved are no longer lost quietly.** When a layout, watchlist, alert, flag or paper account can't be written (a full disk, say), a notification says so, the change stays, and Opentern keeps trying until it's saved. A layout whose Save failed stays open instead of being replaced. Issue #128.
- **Run in the Script Editor stops when the script can't be saved,** and keeps the error in view, instead of saying the chart was updated. Making, copying or deleting a script says so too when it fails, and a file that can't be read for a moment no longer empties its tab. Issue #129.
- **A chart with no bars says "No bars yet"** instead of "Loading…" for good, and fills in with the first price. An empty answer from a data source no longer wipes the bars already there, and a listing only days old shows its first bar on weekly and longer charts. Issue #130.
- **Scripts' other symbols stop refreshing once no script uses them,** so they don't use up a data source's request limit. Issue #131.
- **The screener's indicators and filters no longer get cut off.** Each indicator and each filter now sits on its own row, one under the other, with a line between the two groups, and the setup scrolls on its own when there are many, so the results table always has room. Before, several filters ran side by side off the edge of the panel.
- **Alpaca charts load again.** Opening a US stock or scrolling back for older bars could return error 400 because the request sent two limits. Thanks to the author of pull request #126.
- **News for every market, whatever it's quoted in.** Pairs quoted in FDUSD, TRY, GBP, ETH and other currencies, coins counted in thousands (1000PEPE) and Hyperliquid's markets on shares, gold, indices and private companies now show the right headlines: BTC/FDUSD shows Bitcoin's news, Hyperliquid's TSLA perpetual shows Tesla's, its gold perpetual gold's. Currency pairs search for the pair. Thanks to the author of pull request #120, who found it.
- **Coinbase and Kraken pairs of coins ending in B or T.** ARB/USD (and pairs like it) was read as AR in BUSD, so Coinbase's chart couldn't load and Kraken's live prices didn't come; the logo of DOT/USD on Kraken was wrong too.
- **Script lines a moment long point the right way.** A Pine line from `time` to `time + 1` with `extend.right` (a common way to draw a level from the last bar) came out as a vertical line on longer intervals; it's a level ray now. Lines, boxes and fills that reach far off the chart are also cut to it before they're drawn, so a steep dashed line can't slow the chart down. Issue #124.
- **More of what scripts draw looks as on TradingView.** Drawings made with `force_overlay` go on the price chart (and its scale) when the script is in a pane of its own; closed polylines of any shape and fills between lines that cross fill only inside; `extend.right` follows the line's direction; label text keeps its `textalign` on every line and no longer wraps; box text wraps only with `text.wrap_auto`; bold text (`text.format_bold`) is bold; label and table-cell tooltips show on hover; and a merged table cell no longer widens just its first column. From issue #124.
- **Rays you draw that point left can be picked up.** Clicking a leftward Ray missed it, and a straight-up one was drawn downward.
- **Forex in a script's `request.security` counts days like the pair's own chart.** Asking for a currency pair from a chart of something else (say BTCUSDT) counted its 4-hour candles from midnight New York instead of 5pm, an hour off; a gold or oil future asked for from a forex chart counted from 5pm instead of its first bar; and those futures said they were "forex" in `syminfo.type`. Issue #122.
- **Windows: fullscreen right after leaving it.** Going back in during the same moment the window was put back maximized could leave fullscreen short of the taskbar. Issue #122.

## 0.3.24 (2026-12-15)

A small fix release: forex candles drawn right on every interval, grids that copy the chart you're on, icons level with their text, and charts that keep their older history.

### Fixed
- **Forex 4-hour candles line up on Mondays too.** Yahoo has no prices on Sunday evening, so Monday's candles started at midnight UTC instead of 5pm New York, two hours off from TradingView and every broker, and the countdown on the price said so. Pairs' 2, 3, 4, 6, 8 and 12-hour candles now always count from 5pm New York, on the chart and in a script's `request.security` alike. Issue #119.
- **Icons and text line up.** Icons sat about a pixel above the words beside them, and Chinese and Japanese about a pixel below Latin letters and numbers. Every language's font now shares the interface font's baseline, and icons are drawn where they're designed to be. Thanks to the author of pull request #115.
- **Growing a grid copies your chart instead of bringing back empty cells.** With NEW CHARTS on "Copy this chart", growing a layout could bring back old empty cells (or copies made before the chart had its indicators) instead of copying the chart in the green frame. A new cell now copies it whenever the old one has nothing the copy lacks; charts you worked on still come back as you left them, after a restart too. Picking "Copy this chart" right after growing the grid also fills the cells just made. Thanks to the author of pull request #114.
- **Forex candles have their bodies back.** Yahoo's daily bars for currency pairs (EURUSD and the rest) have closed at about their own open since 2010, so every day looked like a thin cross, and weeks, months and the day's change were off too. Each day now closes where the next one opens, and today at the latest price. Charts saved before are fetched again once. Issue #118.
- **Windows: fullscreen from a maximized window.** Going back into fullscreen right after leaving it no longer leaves it short of the taskbar; with the taskbar at the top or left, the window no longer jumps on the way in; and quitting while fullscreen no longer forgets that the window was maximized. Issue #117.
- **A click on an alert no longer opens its chart later.** Leaving the Alerts panel right after a click used to open that chart the next time the panel was shown. Issue #117.
- **Region blocks are noticed on every request.** Binance's live prices and Hyperliquid now wait as they should when the service is blocked in your region, instead of retrying every few seconds. Issue #117.
- **Paper orders on Kraken pairs quoted in CAD, AUD or CHF know their currency.** A pair like BTCCAD that wasn't on a chart or in a watchlist went in with no currency and no exchange rate. Thanks to the author of pull request #116.
- **A proxy restarting isn't marked down at once.** Connections that fail together now count as one miss. Issue #117.
- **Charts left unopened for a while keep their older history.** Opening a chart after more than a few days used to throw away its saved candles and start over from the newest ones. They're kept now, and scrolling back first fills in the days between from the exchange, so no stretch is skipped and no candle shows twice. From issue #106.

## 0.3.23 (2026-12-14)

Alerts on any interval, alerts that open their chart, grids that keep their charts, arrow keys in every list and menu, and a long list of fixes from issues and pull requests.

### New
- **Alerts on any interval, or several.** An alert on an indicator or a script picks its intervals in the alert dialog, beside Expires, instead of taking the chart's: tick one or more, and each becomes an alert of its own. The Alerts list and what fired say which interval it was. Python scripts still use the chart's interval, since only the chart runs them. An indicator's alert now looks like a price alert too: Value is either the price or a number, picked in the Value box. Thanks to the author of pull request #101.
- **A smaller grid no longer loses its charts.** Shrinking the layout hides the extra charts and keeps them as you left them (symbol, interval, indicators, panes, look, view); growing it again brings each back instead of copying the active chart over all of them. The hidden charts are saved with the layout. Thanks to the author of pull request #95.
- **New charts start as you choose.** The layout menu's NEW CHARTS picks whether a cell that was never shown, or a chart opened in its own window, starts as a copy of the active chart or as its symbol and interval with nothing on it. A blank one takes its workspace's look. Apply to all charts, in Settings → Chart or in a chart's Settings, now reaches the charts a smaller grid hides too.
- **A maximize button sits on the chart itself:** the chart's top right corner, while the pointer is on it, shows that chart alone and brings the layout back (Alt+Enter still works). Holding the chart to pan shows a grabbing hand, as on TradingView.
- **Click a chart's interval to change it.** The interval in the chart's top left corner ("BTCUSDT · 1h") opens the intervals menu, for that chart: any chart of a multi-chart layout, and a chart in its own window, which has no top bar. Thanks to the author of pull request #105.
- **What fired opens its chart.** Click an alert's card, its line in the Alerts panel's history or in Notifications, or the alert in the Alerts panel, and its chart opens in a new workspace, so the charts you're working on stay as they are (a workspace already showing it is reused). A watchlist alert opens the symbol that fired, and an indicator's or a script's alert opens at its interval. Double-click an alert to edit it, as before. Thanks to the author of pull request #110.
- **Arrow keys in lists and menus.** A list takes the keys as soon as it opens: ↑ ↓ walk it, Home and End jump to its ends, Page Up and Page Down move a screen at a time, and a click elsewhere lets go. In the watchlist, the screener, the indices list and an index's table, Enter opens the symbol; Delete takes a symbol off the watchlist and Ctrl+Z puts it back. The Strategy Report's list of trades moves the chart to the trade (a click does too), the Object tree selects the drawing, and Enter opens an alert's chart, what fired, or a chat. Every menu takes ↑ ↓ and Enter. Keys a list uses no longer reach the chart, so Delete in the watchlist doesn't also delete the selected drawing. From issue #106.
- **A Fib's background can be turned off or made lighter.** The Levels panel of a Fib retracement, a trend-based Fib extension and a pitchfork has a Background slider, from 0% (no bands) to 100%; a long or short position's panel has one for its zones. From issue #109.

### Changed
- **Switching agents is easier to find.** In the agent panel, a small arrow beside the agent's logo shows it opens the agent menu, also from a sign-in page. Thanks to the author of pull request #96.
- **Switching agent or account starts a new chat.** Picking another agent, or another account of the same agent, opens a new chat with it instead of an older one, since a chat can only continue on the account it started on. Older chats are in the Chats list.
- **Settings → Chart is the look for charts across the app.** Every new workspace starts with it, whether or not it's saved as a template, and with Apply to all charts on, every chart in every workspace takes it. It no longer copies the chart you're on, so a chart type picked in the top bar can't sneak into new workspaces any more.
- **A chart's Settings (right-click) changes just its workspace.** With Apply to all charts in current workspace on, every chart in that workspace's grid takes the look; with it off, only that chart does. Apply defaults there goes back to the look from Settings → Chart.
- **A new look for the alert dialog.** Symbol and Watch, When it's and Value, Trigger and Expires sit side by side; the symbol shows its logo and the value its currency. Watch is one list (an indicator's lines show as "BB · Upper"), and Expires is a menu: Never, 1 day, 7, 30 or 90 days, or a year.
- **A price alert's unit is a switch.** Click the currency at the end of Value to switch to %: When it's then offers Moving up, Moving down or either way, for the day's change, and switching back offers Crossing, Greater than and the rest. Within (bars) and Of are gone.
- **Chart templates no longer have a star.** Applying a template in Settings → Chart changes the look across the app; in a chart's Settings, just that workspace.
- **Up/down colours sit with the candle colours.** Settings → Chart and a chart's Settings (Symbol tab) show the choice right under Color bars based on previous close, and Body, Borders and Wick switch with it as you pick. Colours you set by hand for each way are kept. Thanks to the author of pull request #94.

### Fixed
- **Pivots on equal highs or lows land on the right bar.** When two or more bars tie for a swing high or low, `ta.pivothigh`, `ta.pivotlow` and the Pivot Points High Low indicator now mark the latest of them, as TradingView does, instead of the first. From issue #107.
- **Weeks on Hyperliquid start on Monday.** Weeks of two or more were built from Hyperliquid's 3-day bars, which run across Mondays, so a bar mixed two weeks' prices. Weeks, and days of two or more, are now always built from single days. Issue #100.
- **No half-built first week or month on Kraken, Gemini and Hyperliquid.** These only serve their newest bars, so the oldest weekly or monthly bar on the chart was built from just its last few days. It's left out now, as on other exchanges. Issue #100.
- **A new drawing shows on every chart of its symbol, even right after you switch charts.** Clicking another chart of the same symbol within two seconds of drawing could lose the drawing on that chart, and then from the saved layout. Issue #100.
- **Charts in their own windows follow time sync with a single chart in the main window.** They also lead it when you scroll them without clicking them first. Issue #100.
- **The window opens where you left it.** It used to open centred on the main screen each time, so a window kept on another screen came back on the main one (Windows and Linux on X11). A workspace started with `--data-dir` or `--demo` now remembers its window too. Issue #100.
- **Selecting text past the edge of the Script Editor scrolls it.** Dragging a selection above or below the code (or past its sides) keeps scrolling, faster the further out, and the selection grows with it. The agent panel's message box does the same. Issue #111.
- **Kraken pairs priced in CAD, AUD, CHF or BTC load.** Pairs like BTC/CAD or ETH/XBT asked Kraken for the wrong name, so their charts and order books stayed empty. Thanks to the author of pull request #92.
- **Synced crosshairs update each chart's values too.** The OHLC, volume, indicator values and Data window now follow the mirrored crosshair's bar instead of staying on the latest bar. Each chart uses its own symbol and interval. Thanks to the author of pull request #93.
- **Paper orders on perpetuals, and on symbols open on another chart, get the right currency.** An order placed on a symbol that wasn't the active chart's or in a watchlist (from the paper panel or the agent) could go in with no currency, so no exchange rate was used for it. A perpetual now takes its spot pair's currency, and a symbol open on any chart takes that chart's. Thanks to the author of pull request #103.
- **Fullscreen on Windows fills the screen and gives the window back as it was.** From a maximized window it no longer leaves a blank strip where the taskbar sits, and leaving it brings the window back maximized at its own size every time, without a title bar or restore animation flashing in between. Issue #72. Thanks to the author of pull request #97.
- **Shift F no longer opens symbol search.** Going fullscreen with it also typed an "F" into the chart. Thanks to the author of pull request #97.
- **A proxy hiccup no longer sends everything around it.** Your computer's proxy used to be dropped for 30 seconds after one failed check, and checking it could freeze a live chart for a moment. Now it's only skipped after two failed checks in a row, checks never hold anything up, and a proxy that blocks one site still counts as working. Live charts and watchlist prices reconnect within 10 seconds instead of up to 30. Thanks to the author of pull request #99.
- **A service that won't serve your region says so.** Binance refuses the United States, and a chart kept retrying every few seconds with "an error (451)". It now says the service doesn't serve your region and tries again every five minutes, so switching to another VPN server brings the chart and the watchlist's prices back by themselves. Thanks to the author of pull request #99.

## 0.3.22 (2026-12-13)

A layout for each workspace, groups of drawings and visual order, shortcuts that draw at the pointer, and monthly charts on every exchange.

### New
- **Each workspace has its own layout.** The workspaces in the title bar are now like a browser's tabs: each has one layout open, and the layout menu works on the one shown. A new workspace starts on a throwaway **Untitled** layout (your default chart settings, no indicators, no drawings): what you put on it stays with that workspace, even after a restart, but no layout is made and nothing asks to be saved; closing the workspace throws it away. Save layout or Rename turns it into a layout any workspace can open. Picking a layout another workspace has open goes to that workspace. Layouts saved with several workspaces become one layout per workspace when you update.
- **Drawings belong to the layout,** as on TradingView: a copy of a layout has its own copy of them, a new layout starts with none, and deleting a drawing in one layout leaves the others alone. Layouts made before keep showing the drawings they showed.
- **Groups of drawings.** Select several drawings (Ctrl+click, or Ctrl+drag a box) and pick the folder button on their bar, or the one at the top of the Object tree. A group shows as a folder in the Object tree: show or hide it, lock it or remove it all at once, double-click it to rename it, and drag drawings into it, out of it or to a new place. A click on a grouped drawing on the chart picks its whole group, as on TradingView.
- **Visual order.** The eye button on a drawing's bar now starts with Bring to front, Bring forward, Send backward and Send to back. The Object tree lists drawings front to back, and dragging one there changes the order too.
- **Shortcuts draw at the pointer.** A one-point tool's shortcut (Alt V for a vertical line, Alt H for a horizontal line, Alt C for a cross line…) draws it where the pointer is at once, as on TradingView. The tool then stays picked, or goes back to the cursor, as the pencil on the toolbar says.
- **Layout autosave can be turned off.** In the layout menu: with Autosave off, a layout changes only when you pick Save layout, and leaving it with changes asks whether to save them.
- **Shift+click in the Object tree** selects every drawing between the one picked and this one.
- **The crosshair follows the magnet.** While a drawing tool is picked (or a drawing's point is dragged) and the magnet is on, or Ctrl is held, the crosshair jumps to the bar's open, high, low or close, so you see where the point will land, as on TradingView. The plain cursor stays where you point. From issue #89.
- **Add a symbol straight into a watchlist section.** Point at a section's header and click its +, or right-click it and pick Add symbol: symbol search opens, and what you pick goes to the end of that section instead of the end of the list. A symbol already in the list moves there. Thanks to the author of pull request #84.
- **Monthly charts on every exchange.** Coinbase, Kraken, Bitfinex, Gemini, OANDA and custom indices have no monthly bars of their own; 1M (and 2M, 3M, 6M, 12M) are now built from their daily bars, matching to the cent what exchanges with their own months show. From issue #85.

### Changed
- **Visibility on intervals is simpler:** Only this interval, this interval and above, or All.
- **Object tree and Data window** sit on a switch at the top of the widget, so a long list of drawings no longer pushes the Data window out of sight.
- **The Alerts panel's bin is a menu.** Delete only triggered clears the alerts that went off and turned themselves off, keeping the rest; Delete all deletes every alert, as the bin did before. Thanks to the author of pull request #86.
- **A new watchlist section's name starts selected**, so typing replaces "New section".
- **The timezone picker's cities are translated** into every language, in the picker, on the clock in the bottom bar and in Chart settings → Symbol. Search finds a city by its English name too. Thanks to the author of pull request #77.

### Fixed
- **Starred bars styles stay in the order you starred them** in the top bar. Picking one no longer moves it to the end, beside the menu.
- **Kraken's Nano is the same coin as XNO elsewhere.** Kraken lists it as NANO, the other exchanges as XNO, so a delisted Nano pair didn't carry on to the other name's exchange. Thanks to the author of pull request #83.
- **Pine scripts calling a method on a deleted line, box or label** (`l.set_xy1(..)`) no longer stop with "No method called … for this value." It does nothing, as on TradingView and as `line.set_xy1(l, ..)` already did. Scripts that draw a lot hit it once older drawings were pushed out, for instance after scrolling back loaded more history. Thanks to the author of pull request #87.
- **Time sync between charts only follows a chart you move.** Pointing at another chart no longer moves the others, and a weekly or monthly chart no longer nudges a shorter one back to its own candle. Thanks to the author of pull request #82.
- **The crosshair on other charts lands on the right candle** on every interval: on a monthly or 3-month chart, a December time shows on December or Q4 instead of somewhere off the chart. From pull request #82.
- **Rename in the layout menu** showed the last layout's name after switching layouts.
- **Coinbase history no longer misses bars.** One bar in every 300 was dropped when loading Coinbase history, so intervals built from it (4h, days from hours, and the like) could have a wrong high, low or volume. Saved Coinbase bars are downloaded again once.
- **Kraken and Hyperliquid weeks start on Monday,** as everywhere else: their own weekly bars ran Thursday to Thursday, and Hyperliquid's "monthly" bars were 30-day blocks. Both are now built from their daily bars. Kraken keeps only its last 720 days, so its weekly charts now go back about two years.
- **Pine's longer intervals never start with a cut-off period.** `request.security` on the chart's own symbol, and scripts with a `timeframe` of their own, built the first week or month from whatever chart bars there were: a daily chart starting on the 17th gave a first month with the wrong open, high, low and volume. That period now gives na until a whole one starts, unless the chart reaches back to the symbol's first bar.
- **The oldest week or month on a chart is never built from part of its days.** While older history hasn't loaded yet, it stays off the chart instead of showing a wrong open, high, low and volume.
- **Script labels no longer squash an indicator's pane.** A pane with `label.new` labels used to give up room at both its top and bottom, whichever way the labels pointed and wherever they were; now it makes room only on the side where a label would be cut off, and only as much as it needs. From issue #91.
- **A pane indicator moved onto the price chart keeps its drawings on its own scale:** its labels, lines and boxes no longer stretch the price scale, and lines, polylines and boxes crossing the view count even when their ends are off screen.

## 0.3.21 (2026-12-11)

Open interest tickers for every perpetual, an upside-down price scale, Shift and Ctrl while drawing, and update checks every 6 hours while Opentern stays open.

### New
- **Open interest.** Every perpetual on Binance, Bybit, OKX and Hyperliquid has an open interest ticker, named as on TradingView: BTCUSDT.P_OI. Search for "BTC OI" to chart one, or add the new Open Interest indicator (under Volume) to a perpetual's chart to see it below the price. Binance and Bybit count it in coins, OKX and Hyperliquid in dollars, as TradingView does, so scripts written there that read these tickers work here too. Bybit's goes back to 2020, Binance's a month and OKX's about 1,440 bars; Hyperliquid has no history, so Opentern records it while you watch. Thanks to the authors of issue #78.
- **Invert scale.** Turn the price scale upside down, the highs at the bottom, from the price scale's right-click menu or with Alt I (as on TradingView). Drawings and indicators on the price scale flip with it; each chart keeps its own. From issue #80.
- **Straight lines with Shift.** Hold Shift while drawing a trend line, channel, Fib or pattern and the line locks flat, upright or at 45°. Hold it while moving a drawing and it moves only straight across or straight up and down; a Shift-drag on an empty spot still measures. As on TradingView. From issue #80.
- **Ctrl for the magnet.** Hold Ctrl (Cmd on a Mac) while drawing or moving a drawing's point to turn the magnet on for that moment, or off if it's on; the magnet button lights up to match. Magnet mode can also have a shortcut of its own. Both keys, and Shift for straight lines, can be changed in Settings → Keyboard shortcuts. From issue #80.

### Changed
- **Update checks while Opentern stays open.** Besides the check when it starts, Opentern now looks for a new release every 6 hours, so leaving it running for days no longer means missing an update. Settings → About → Check for updates automatically turns both off.

### Fixed
- **Typing fast to open symbol search keeps every letter.** When Opentern was busy, letters typed at once opened search with only the last one, and an arrow or Backspace typed with them still moved the chart or deleted a drawing. Now it all goes into the search (or the interval, or the indicator search after "/"). From issue #79.
- **The screener, scripts reading other symbols and symbol maths** could miss a bar or two the exchange filled in late, until they asked again. From issue #81.
- **Starting at login with a workspace folder of its own** works when the folder ends in a backslash on Windows (a drive like `D:\`), or was given as a relative path (`--data-dir ws`) on any system. From issue #79.

## 0.3.20 (2026-12-10)

Trading sessions in the Calendar, moving indicators between panes, Bitfinex and Gemini, routine backups, reordering watchlists, switches for a strategy's lines, and smoother symbol switching that exchanges no longer block.

### New
- **Trading sessions in the Calendar.** The Calendar opens on a new Sessions view: a 24-hour clock of the Sydney, Tokyo, London and New York forex sessions and the markets you follow, each with its own ring, then a row for each with its hours in your chart's time zone, how long it has left (and how far through it is) or when it opens. Holidays, early closes and lunch breaks come from each exchange's calendar, and daylight saving moves the sessions as it should. Pick what shows from the Calendar's menu at its top right, forex sessions included. Tick Show in the status bar to see the open sessions beside the clock at the bottom; a click there opens the view. Shade forex sessions on the chart colours their hours behind the candles (the new Forex Sessions indicator). Thanks to the reporter of issue #69.
- **Move an indicator to another pane.** An indicator's ⋯ menu has Move to: the pane above or below, a new pane above or below, or the main chart. Volume can have a pane of its own, as on TradingView, and an RSI can sit over the candles on its own scale. Each stays where you put it. Thanks to the reporter of issue #69.
- **Reorder your watchlists.** Drag a list's tab (US Markets, Forex, your own lists) left or right to put it where you want (hold it at either end and the row scrolls along), or right-click it and pick Move left or Move right. The order is saved, and the list you're on stays open. Thanks to the author of pull request #75.
- **Bitfinex and Gemini.** Two more crypto exchanges, free and live: their charts, prices in watchlists and search, alerts, and their order books and trades in the Order flow panel. Bitfinex goes back years; Gemini serves only its latest bars (a day of 1-minute bars, a year of daily ones). Search for BTC, or type BITFINEX: or GEMINI: to see all their pairs. Gemini's full list takes a few minutes to arrive the first time.
- **Routine backups to a folder.** Settings → Export and import → Backup: tick Back up automatically, pick a folder and choose daily, weekly or monthly. Opentern saves everything there as an ordinary export file, named after your computer, and keeps the latest 7. Pick a folder OneDrive, Google Drive or Dropbox syncs and there's always a copy online. Restore one with Import → From a file. Thanks to the reporter of issue #71.
- **Order flow for OKX perpetuals.** Their order book counts contracts; it's now turned into coins, so it shows like the others.
- **Hide a strategy's trade links and average price line.** Strategy settings → Style has two more switches: Trade links (the dashed line from each entry to its exit) and Position average price (the dashed line across the chart at the open position's average price). Both are on by default, so nothing changes until you turn one off. Thanks to the reporter of issue #68.

### Changed
- **OKX and Coinbase charts open faster** the first time: their history is downloaded several pages at once.
- **The Strategy Report's headline cards keep their second figures.** In a short panel the cards used to drop the P&L %, the drawdown % and the winners out of total trades into a tooltip. They now show beside the value whenever there's room. Each card is as wide as what it holds, so cards with a single number no longer leave a gap, and in a short panel the cards stay on one row so the equity curve keeps its room. Thanks to the reporter of issue #67.

### Fixed
- **Switching symbols no longer gets you blocked by an exchange, and watchlist prices don't stall when you switch.** Every switch used to reconnect every crypto pair in your watchlist and ask for all your other prices again, so a few quick switches could trip Bybit's limit. Now only the new symbol is added and everything else keeps streaming. Each exchange's pairs share one connection, requests to each service stay within its limits, and if a service still says it's busy, Opentern waits as long as it asks and says so instead of retrying. A chart you've switched away from stops downloading its history, and a price that goes quiet for two minutes is checked again. Thanks to the reporter of issue #76.
- **Closing Opentern right after an alert fires no longer cuts off its email, Telegram message or webhook.** The window closes at once, and Opentern finishes sending in the background (for up to 30 seconds). Thanks to the reporter of issue #70.
- **Editing an alert keeps when it expires.** Saving an edited alert used to reset its expiry to 30 days from then. It now shows the days it has left and keeps that unless you change them. Thanks to the reporter of issue #70.
- **Scrolling back through history offline shows the bars Opentern already has.** When the internet was down, scrolling left stopped at the bars on screen even though older ones were saved on your computer. Thanks to the reporter of issue #70.
- **Coinbase charts no longer grow empty bars into the future.** Coinbase started answering some requests with bars for times that haven't come yet; they're now left out.
- **Starring a symbol in search keeps the rows still.** Shift+Enter on a search result used to lift it to the top, so pressing it again starred the row that took its place.
- **Checking for updates works on shared VPNs and proxies.** GitHub's API answers only 60 requests an hour per internet address, so on a busy shared address the check said "Couldn't check for updates right now". When GitHub refuses, Opentern now finds the latest version on the release pages instead, which have no such limit; if that fails too, it says GitHub is limiting checks from your network. Thanks to the reporter of issue #67.
- **Fullscreen fills the screen from a maximized window on Windows.** Going fullscreen while maximized left the interface at its maximized size, with a blank strip where the taskbar was, and going back lagged the same way. Thanks to the reporter of issue #72.
- **A chart in its own window can be restored after it's maximized.** It used to stay the size of the screen. It also reopens maximized if it was, and restoring it then brings back its normal size. Thanks to the reporter of issue #74.
- **Pine fills show in an indicator's own pane in two more cases.** A fill between plots hidden with `display=display.none` now shows, and the pane's scale fits it (it was stuck at 0 to 1, the fill off screen). A gradient fill that fades to a fully clear colour, such as `color.new(color.green, 100)`, is drawn too; it used to draw nothing. Thanks to the reporter of issue #63.

## 0.3.19 (2026-12-09)

Our own title bar on Windows and Linux, opening a symbol in a new workspace, two years of empty chart ahead to draw in, chart margins, turnover on the Volume indicator, red up and green down, and fixes for Python scripts that never end, the Strategy Lab and Pine matrices.

### New
- **Opentern's own title bar on Windows and Linux.** The system's title bar is gone: the workspace tabs row takes its place, with minimize, maximize and close at its right. Drag its empty part to move the window, double-click it to maximize, and drag the window's edges to resize. Prefer the system's? Settings → General → Window → Use the system's title bar (for this computer). macOS is unchanged. Thanks to the reporter of issue #63.
- **The overview, multi-chart view, layouts, fullscreen, snapshot and Settings buttons are back at the right of the top toolbar**, leaving the tab row to the workspaces. The "Select layout" button is now called "Multi-chart view".
- **Chart margins, as on TradingView.** Chart settings → Canvas has Top and Bottom (the space above and below the prices, as a share of the pane's height) and Right (how many empty bars to leave after the latest candle). The chart follows as you type, Cancel puts it back, and layouts and chart templates keep them. The right side now starts at 10 empty bars instead of 6. Thanks to the author of pull request #65.
- **Two years of empty chart ahead.** Scroll past the latest candle into about two years of empty space to draw in, with its dates on the time axis. The price scale holds still out there instead of jumping.
- **Open a watchlist symbol in a new workspace.** Right-click a row and pick Open in new workspace, or drag the row onto the workspace tabs: its chart opens in a new tab at the end of the row, and the chart you were on stays as it was. While you drag, the symbol rides along under the pointer, and the tabs show where the new one will go. Thanks to the author of pull request #54.
- **Copy a position's prices.** In a Long or Short position's panel, the button right of Entry, Take profit and Stop loss copies that price as shown (its tooltip says which), ready to paste into your broker; it turns into a check once copied. Thanks to the author of pull request #56.
- **Turnover on the Volume indicator.** Turn on Show turnover in its settings to see how much money traded instead of how many shares or coins (in the symbol's currency, its average too). Binance, Bybit, OKX, Kraken and Alpaca give the exact figure; elsewhere it's estimated from the bar's typical price and volume, and the legend says "est.". Crypto prices saved before this download once more, to pick up the figure. Thanks to the author of pull request #58.
- **Chinese numbers in Chinese.** With the app in Chinese, big numbers such as volume read in 万 and 亿 instead of K, M and B. Thanks to the author of pull request #58.
- **Red up, green down.** Settings → General → Up/down colours flips them across the app: candles, watchlists, buy and sell, profit and loss, and market stats. Green up stays the default, and custom candle colours are kept for when you switch back. Thanks to the author of pull request #60.

### Changed
- **The Market overview button stays highlighted while the overview is open**, and so does the Heatmap button while the heatmap shows (and the custom indices' map), so it's clear what's on and how to get back.
- **Legends fit narrow charts.** On a narrow chart (side by side, or a small window), the symbol's prices no longer run off the edge: they move under its name, and on very narrow charts O H L C sit in two neat columns. An indicator's values move under its name the same way. Thanks to the author of pull request #57.
- **Live prices no longer wait on each other.** Each price source now runs on its own, so Binance and the other crypto exchanges keep ticking in the watchlist while Yahoo or a broker is slow to answer (they could freeze for up to 20 seconds at a time). Thanks to the reporter of issue #52.
- **On macOS, the workspace tabs sit in the window's title bar**, beside the window buttons, leaving one more row for the charts. Drag the window from anywhere in that row but a tab or button; drag a tab to reorder it, as before. Thanks to the author of pull request #49.
- **Proxy moved to Settings → General.** It covers every connection (prices, logos, the update check, the agent panel), not just data providers. When a chart can't connect, its message now points there.

### Fixed
- **A Python script stuck in an endless loop is stopped** after 3 minutes, with a message saying so. It used to keep the script waiting forever and its Python process busy, even after removing the script or quitting Opentern. Editing the script stops it at once and runs the new version. Thanks to the reporter of issue #59.
- **A Strategy Lab walk-forward no longer fails with "Something went wrong"** when the strategy stops with an error before a window's out-of-sample bars: that window just stays flat. Thanks to the reporter of issue #59.
- **Pine matrices keep to 100,000 items everywhere.** `matrix.new_float` and `matrix.mult` could ask for billions and close the app; they now stop the script with a plain error. `matrix.pinv` of a wide matrix is also much faster. Thanks to the reporter of issue #59.
- **Measure and Zoom no longer take the crosshair's place on the drawing toolbar.** Picking either put it in the top slot, so getting the crosshair back took Esc or its menu. They light up only their own buttons now, and Date and price range lights its group's button. Measure is also one go, like Zoom and as on TradingView: once a measure is done you're back on the crosshair, and the measure stays until your next click. Thanks to the reporter of issue #63.
- **A Pine fill between two `force_overlay` plots shows**, on the price chart with its plots. It used to be drawn nowhere. Thanks to the reporter of issue #63.
- **Forex 4-hour candles start at 5pm New York**, as on TradingView and MetaTrader: 17:00, 21:00, 01:00 and so on, each a full four hours. They used to start at midnight London (or UTC), so they didn't line up with a broker's chart, and Sunday's first one was short. The same goes for 2, 3, 6, 8 and 12-hour candles; futures' start at their 18:00 reopen.
- **OANDA's daily candles run 5pm to 5pm New York**, forex's trading day: five a week, Monday to Friday, with no tiny Sunday candle, and weeks and months built from them. OANDA prices saved before download once more.
- **Candles stay neat when you zoom out**, at any display scale. At 125% or 150%, zoomed-out candles could touch, with wicks two pixels wide and off centre; now every candle keeps a gap, a one-pixel wick in its middle, and flat candles are a single line. Bars, columns and volume follow the same rules. At 100% and 200% little changes. Thanks to the reporter of issue #53.
- **Fills have smooth edges** where no line is drawn along them (a cloud between hidden lines, for example), instead of stair-steps.
- **No more flash when Opentern starts maximized on Windows.** The window used to appear empty for a moment, vanish, then come back; it now appears once, already full size. Thanks to the author of pull request #55.
- **Trailing stops with a take-profit or stop-loss can be placed.** In paper trading, a trailing buy with a stop-loss, or a trailing sell with a take-profit, was refused as being on the wrong side of the entry (and a level on the wrong side could get through). They're now checked against where the stop triggers from the current price. Thanks to the reporter of issue #52.
- **Flipping a paper position checks buying power.** An order that turns a long into a short (or the other way) now needs the buying power for the new side, as opening it would. Before, it went through even when the account couldn't afford it. Thanks to the reporter of issue #52.
- **Indicator and script alerts keep their interval.** Switching the chart to another interval no longer makes an alert set on 1 hour check the indicator's 5-minute values: it keeps checking its own interval in the background. A Python script's alert, which only the chart can run, pauses until the chart is back on its interval, and says so. Thanks to the reporter of issue #52.
- **Alpaca charts load all the history they ask for** with extended hours off. Before, they got well under half, since pre- and after-hours bars were dropped after counting. Thanks to the reporter of issue #52.
- **A computer clock running a little behind no longer reloads charts from scratch.** The saved bars looked billions of bars old, so they were thrown away and downloaded again on every load. Thanks to the reporter of issue #52.
- **More of the app shows in your language.** An indicator's Visibility tab (Seconds, Minutes and the other intervals), the line style menus (an indicator's levels, the crosshair in chart settings), the paper Orders table's order types, a paper account's "Each symbol's own" currency and the Strategy Lab's preset symbol lists were in English in every language. Thanks to the author of pull request #64.

## 0.3.18 (2026-12-07)

Alert sounds of their own, sending to a nearby device without a code, filters in symbol search, a bar magnifier for strategies, and four more places where strategies and scripts match TradingView.

### New
- **Alert sounds of their own.** Opentern now plays alert sounds itself, so Sound works even with Notification off. Pick from six tones (Chime, Marimba and Harp are calm; Ping, Beep and Alarm are plain), how many times it plays (**Until I stop it** by default) and the volume, in the new **Settings → Notifications**, and give any alert its own tone in its dialog. While an alert rings, its notification in the app stays up: close it to stop the sound, or press mute to keep it on screen in silence. With Opentern closed, clearing the system notification (or pressing its Stop button) stops the sound. On macOS, clicking an alert's notification now opens Opentern rather than Finder. Thanks to the reporter of issue #44.
- **Failed deliveries show on the alert.** When a webhook, Telegram message, email or notification doesn't go through, the alert's row says why ("Webhook: HTTP 502", "Telegram: chat not found") until it works again. Thanks to the reporter of issue #44.
- **Send to a nearby device without a code.** Settings → Export and import → **Send to another device** now shows a radar of the Opentern apps near you. Click one and it's sent. The first time, open Import → **Receive** on the other device: both screens show the same four-digit code, you press **Trust** on one and **Pair** on the other, and from then on that device can send straight to this one whenever Opentern is open, with a popup showing what's in it to accept or decline. A stranger on your network sees nothing and can't reach Opentern at all, and **Findable by trusted devices** (with your trusted devices, under Import) turns it off. The six-digit code is still there: **Use an OTP instead**.

- **Bar magnifier for strategies.** With `use_bar_magnifier = true` (or **Bar magnifier** in a strategy's Properties), stops, limits and exits on past bars fill along the smaller bars inside each one, as TradingView's bar magnifier does: an hourly chart looks inside at 10-minute bars, a daily chart at hourly ones. When a bar's high and low both trigger something, the one that really came first wins. The smaller bars download on first use; bars without them keep the usual estimate.
- **Fill on real prices** in a strategy's Properties: on a Heikin Ashi chart, orders fill at the real prices (`fill_orders_on_standard_ohlc`).
- **Filters in symbol search.** Beside the tabs, pick one or more exchanges (Binance, Bybit, OKX, NASDAQ, NSE…) and, for coins, Spot or Perpetual, as on TradingView. What you pick shows as tags under the tabs, each with a × to take it off. Search remembers them for next time. With exchanges picked and nothing typed, it lists their symbols. Thanks to the reporter of issue #48.
- **A position's entry on the price scale while you move it.** Dragging a Long or Short position by its body shows a dashed line across the chart at its entry and the entry price on the scale, to line it up with a level; both go when you let go. Thanks to the author of pull request #45.

### Changed
- **Settings → Notifications** holds everything about alerts: the sound, what happens while Opentern is closed (moved from General) and the Telegram and email setup (moved out of the alert dialog, which keeps the on/off buttons).
- Notifications pop up in the top right corner of the window.
- **Importing says what it's doing.** After **Import and restart** (or **Replace and restart**), a spinner shows "Saving a backup", then "Restarting", and the buttons stay off until the app restarts, so a second press can't start it again.
- Watchlist flags have a new notched shape (in menus too), and a row's flag is bigger, inside the row's highlight.
- On Linux, Opentern's icon is sharp in docks that pick the largest icon size (they showed a tiny one, blown up).

### Fixed
- **Strategies and scripts match TradingView in four more places** (from issue #51):
  - Orders in one "one cancels the other" group that fill together, at a bar's open or close, no longer all fill: the first cancels or reduces the rest.
  - `fill_orders_on_standard_ohlc = true` works: on a Heikin Ashi chart a strategy then fills at the real prices, while its signals still come from the Heikin Ashi bars.
  - JavaScript and Luau scripts reading another indicator's value get nothing (undefined / nil) on a bar where it has none, not the previous bar's value.
  - Indicators on the price chart are drawn behind the candles, as on TradingView, unless a script sets `behind_chart = false`. A script's horizontal lines are drawn over its plots, and `explicit_plot_zorder = true` draws plots, fills and lines in the order the script lists them.
- **Binance's perpetuals on shares and commodities show up in search** (NVDAUSDT.P, TSLAUSDT.P, XAUUSDT.P and about 250 more). These perpetuals, on Binance, Bybit and OKX alike, now show the company's logo (or gold's, oil's, a currency pair's flags) instead of a letter. Thanks to the reporter of issue #48.
- **Alerts no longer fire on a late or old price.** A watchlist price that arrived after the chart had a newer one moved the chart back and could fire (and switch off) a price alert. A symbol on a chart now has one price everywhere, the chart's. Alerts also no longer fire on a chart's replay, or on the saved prices a chart or alert shows for a moment before the fresh ones come, and price alerts on a Heikin Ashi or Renko chart watch the traded price. Paper orders don't fill on replayed or saved prices either. Thanks to the reporter of issue #46.
- **Pine's `ta.*` functions called in a loop** give the right values, as on TradingView: every pass of the loop works from the same bar, whether the length changes (`for length = 3 to 5`) or not (`ta.sma(close, 4)` in a loop, or in a function called there). Each pass used to count as a new bar, so the results were off and showed too early. Thanks to the author of pull request #47.
- **Alerts while Opentern is closed:** the background helper kept checking only until the last active alert fired, then quit at once, cutting its sound short. It now waits until the sound is stopped, and an alert that rings until stopped always shows a notification to stop it with.
- **Date range sync reaches a chart that loads later.** With Date range on, a chart whose bars came in after the sync had already run kept its own zoom until you scrolled the leading chart.
- **Demo mode's prices agree across intervals.** Each interval of a demo symbol was its own made-up series, so a 1h chart and the watchlist could disagree by a lot, and a paper order could fill on the watchlist's price. They all end at the same price now.

## 0.3.17 (2026-12-06)

Alerts on percentage moves and on whole watchlists, charts in their own windows, a Pine debugger, completions in the Script Editor, watchlist flags, drawings shown only on the intervals you pick, and a smoother, lighter app.

### New
- **Alerts on percentage moves.** Under the price in the alert dialog, pick **Change in %**: moving up, down or either way by a percentage within a number of bars of any interval (1 bar of 1D is today's change).
- **Alerts on a whole watchlist.** Pick **Every symbol in** a watchlist under Symbol, and the alert watches each symbol on its own, for a change in % or an indicator, naming the symbol when it fires. It follows the list as you add or remove symbols (up to 100).
- **Completions in the Script Editor.** As you type a name, a list shows the language's built-ins (with their parameters) and the names already in your script. Enter or Tab takes one, Esc closes the list, Ctrl+Space opens it.
- **A debugger for Pine.** The bug button beside Run steps your script through the chart's bars and shows every variable's value on each one. Step with the arrows or point at a bar on the chart; values that changed since the bar before stand out, and a runtime error shows on the bar it happened.
- **Charts in their own windows.** Right-click a chart (or open the layout menu) and pick **Open in new window** to put a copy of it on another monitor. Click it to work on it with the toolbars and panels; it's saved with the layout and comes back where it was.
- **Open Opentern automatically when your computer starts.** A new option in Settings → General → Startup. Thanks to the reporter of issue #43.
- **Flags in watchlists.** Click the left edge of a row in a watchlist to flag the symbol, or right-click the row for Flag and pick one of seven colours. A click on the flag takes it off. A flag belongs to the symbol, so it shows in every list, and each colour is a list of its own (the red list, the blue list and so on), one click away in the strip of lists. Adding a symbol while a colour's list is open flags it, and its columns sort like any list. Flags go with the watchlists in Settings → Export and import. Thanks to the reporter of issue #41.
- **Drawings on the intervals you pick.** The eye in a drawing's toolbar opens Visibility on intervals: seconds, minutes, hours, days, weeks and months, each on or off with a range (say, hours 4 to 24). **Only 4h** and **4h and above** set it from the chart's interval in one click, so a zone drawn on 4h stays off the 15-minute chart. Drawings show on every interval until you change it. Thanks to the reporter of issue #41.

### Fixed
- **Your OANDA account's instruments show up in symbol search.** With an OANDA key set, search lists every instrument the account can trade (forex pairs, metals, and index, commodity and crypto CFDs such as `EURUSD`, `XAUUSD`, `SPX500USD`, `BCOUSD`), fetched daily and again when the key changes. They used to be reachable only by typing `OANDA:…` by hand. CFDs quoted in other currencies (`HK33HKD`) chart too. Thanks to the author of pull request #40.
- **Settings → Data providers says when a key doesn't work.** On opening the page and after Save, each provider with a key is checked, and a short line under it says what's wrong: the key was refused, the service can't be reached, or the IBKR gateway isn't running or logged in. An expired Upstox token says to paste a new one. Saving a key also fetches its symbols right away, so they're in search by the time you open it.
- **Interactive Brokers stocks outside the US.** With the IBKR gateway set up, typing `IBKR:` and a ticker in search asks IBKR, and lists each listing with its company name, exchange, currency and trading hours: `IBKR:VOD` for the US one, `IBKR:VOD.LSE` for London. The chart opens the listing you picked. Before, every `IBKR:` symbol was taken for a US stock, and the chart could open a different listing of the same ticker.
- **Alert sounds play on Windows and macOS.** Turning on Sound for an alert made no sound on either: the notification asked for a sound only Linux knows. Thanks to the reporter of issue #43.
- **A drawing keeps its style, colour and text when a script gives it a `chart.point` and the rest as plain values** (`label.new(chart.point.new(…), "BOS", xloc.bar_index, color = …)`): the arguments after the point slid into the wrong slots, so an internal structure line came out solid instead of dashed and a label's text colour went missing inside a blue bubble. Smart Money Concepts' BOS and CHoCH now look as on TradingView. Thanks to the author of pull request #39.
- **A script that gives the same argument twice is told so**: `label.new(x, y, "a", text = "b")` says `label.new() has "text" twice.` instead of keeping one of them and drawing something else, as TradingView does. The same goes for methods (`p.scale(2, k = 3)`), for a point call (`label.new(point, "a", text = "b")`), and for too many arguments to a method, which used to say there was no such method. Thanks to the author of pull request #39.
- **No freeze after the window was minimized or hidden for a long time.** Prices, scripts and alerts now keep being processed while the window is out of sight, so there's no backlog to catch up on when it comes back, and alerts fire on time while it's minimized. Renko, Kagi, Line break and Point & figure charts were the worst case: they rebuilt themselves once for every tick that had piled up. Thanks to the author of pull request #42, whose report started this work.
- **"Once per bar" alerts fire once per bar.** After firing they could fire again on the next price in the same bar, and "Every time" wasn't held to once a second.
- **Smoother with long histories, long lists and long chats.** Built-in indicators over long histories (5,000 bars and more) are calculated off the screen's thread, as scripts already were, so loading or scrolling back far no longer stutters. A long agent chat, a long watchlist and a long screener only draw what's in view, and a long script in the editor isn't coloured again every frame.
- **Lighter while prices stream.** The window redraws at most about 30 times a second for streamed prices, order books and agent replies, however fast they arrive.
- **Drawings take their points by name**: `label.new(point = p, …)`, `line.new(first_point = p1, second_point = p2, …)` and `box.new(top_left = p1, bottom_right = p2, …)` work as on TradingView; they used to stop the script with "no argument called". A point that comes from a function keeps the arguments after it in their places too.

## 0.3.16 (2026-12-05)

Charts for markets and indices, an economic calendar, proxy support (the agent panel too), TradingView-style trade marks for strategies, new Elliott and XABCD patterns, and logos for about 150 more coins and tokenized stocks.

### New
- **Charts for markets and indices.** The market overview and the Indices tab get a chart picker: **Performance** (lines from the same start), **Leaders and laggards** (ranked bars), **Returns by period** (every period at once), **Rotation** (relative rotation: who's leading, weakening, lagging or improving), **Correlation**, **Valuation** (P/E, EV/EBITDA or a margin against the change, sized by market cap) and **Contribution** (who moved the total). In the market overview they compare sectors, or a sector's stocks once you zoom into it; the heatmap is a button beside the picker. On an index they compare its members; in Compare, the indices (the two share the chart picked). **All** shows every chart at once as small cards; click one to open it. Table stays one click away. Hover anything for its numbers, click it to open it; hover a hidden name in Performance's list to see its line without adding it.
- **Proxy support.** For networks that block the data sources: type a proxy (`http://` or `socks5://`) in Settings → Data providers, or let Opentern use your computer's own proxy. Prices, history, live streams, logos, alerts and the update check all go through it. A proxy you type is always used; your computer's is used while it answers, and Opentern connects directly when it doesn't. If either stops answering, a red notice says so until you put it away or the proxy is back. Claude Code, Codex and Antigravity in the agent panel go through it too, by way of a small relay on your computer that only they can use (so a SOCKS proxy works for them, and its password never reaches them); the same CLIs run in your own terminal are untouched. Nothing set, nothing changes. Thanks to the reporter of issue #36.
- **The open index loads first.** The Indices tab fetches a few members at a time, the index on screen before the rest, instead of asking Yahoo for every member of every index at once.
- **The market overview picks its market from a dropdown,** and its top-bar button has a new icon.
- **Elliott correction and triangle waves.** Beside the impulse wave in the Patterns tools: the correction (A-B-C) and the triangle (A-B-C-D-E). Click where it starts, then each wave. Thanks to the author of pull request #34 for the correction.
- **XABCD pattern.** The harmonic pattern beside ABCD in the Patterns tools: click X, A, B, C and D. It shows each leg's ratio (AB/XA, BC/AB, CD/BC and AD/XA) for spotting a Gartley, Bat, Butterfly or Crab.
- **An economic calendar.** The Calendar shows what's coming for the markets you follow: rate decisions (the Fed, RBI, ECB, Bank of England, Bank of Japan), US inflation, jobs, GDP and PCE, beside market holidays, early closes and special sessions, grouped into Today, This week and Later in the chart's time zone, with a countdown to the next release today. Pick the markets from the menu at its top right; Holidays has each market's own list, and every stock gets its own view of dividends, splits and earnings, marked as on the chart (D, S, E), next earnings first. Release dates come from the official schedules and ship with the app: no new connections.

### Fixed
- **Long script names stay clear of their label** in the Indicators dialog, cut with "…" and whole on hover.
- **The synced crosshair brings its price and both labels.** In a multi-chart layout the other charts mirrored the vertical line alone; now they show the time on the time axis too, and charts of the same symbol also draw the horizontal line with its price on the price scale, as the chart under the pointer does. Thanks to the author of pull request #35.
- **A drawing's panel no longer comes back open.** Leaving a Long or Short position's prices and size panel (or a Fib's levels, a line's text or a drawing's coordinates) open and deselecting the drawing used to bring the panel back the next time it was selected; it now opens shut. Thanks to the author of pull request #38.
- **HYPE shows Hyperliquid's logo** on every exchange and as a perpetual, instead of a plain letter.
- **More coins and tokenized stocks show their logo.** About 30 more coins, chains' own coins among them (TON, Berachain, Injective, Monad, zkSync, Ronin, Linea, Scroll), show their logo instead of a letter, and tokenized US stocks on Bybit (xStocks) and Binance (bStocks), like AAPLX or NVDAB, show the company's logo.
- **Strategies that calculate at the close wait for it on live bars.** Without `calc_on_every_tick`, a Pine strategy no longer runs on the bar that's still forming: no orders, alerts or plots there until it closes, as on TradingView. Trades that fill on the live bar (with `calc_on_order_fills` or `calc_on_every_tick`) now show in the Strategy Report and on the chart. Thanks to the author of pull request #33.
- **Strategy execution marks.** Exits are magenta, reversals show one arrow with the total quantity, and signals and quantities have separate rows. Choose what to show under Style in the strategy's Properties. Thanks to the author of pull request #37.

## 0.3.15 (2026-12-04)

US stock index futures, no more false gaps where Yahoo half-adjusted a split, drawing templates that can keep their text, and cleaner candle wicks.

### New
- **Drawing templates can keep the text.** Saving a template from a drawing with text on it (a trend line, a rectangle, a callout and the rest) offers **Keep text**: ticked, the template saves the text too and applying it puts the text back. It's off by default, so a template is the look alone unless you ask. Templates without text change only the look. Thanks to the author of pull request #32.
- **US stock index futures.** E-mini S&P 500 (`CME_MINI:ES1!`), E-mini Nasdaq-100 (`CME_MINI:NQ1!`), E-mini Dow (`CBOT_MINI:YM1!`) and E-mini Russell 2000 (`CME_MINI:RTY1!`) are in symbol search under Futures, by their names or tickers ("ES", "NQ", "e-mini dow"…). Each shows its index's badge, trades nearly round the clock and is marked 10 minutes delayed, like the commodities. Prices come from Yahoo's front month.
- **Antigravity's usage limits in the agent panel.** Opening the usage card runs Antigravity's own `agy usage` and shows your weekly limit as a meter, with when it refreshes, like Claude's and Codex's. It only runs when you open the card. Needs agy 1.5.22 or newer.

### Fixed
- **Candle wicks stop at the body.** Candles, Hollow candles and Heikin Ashi no longer draw the wick through the body; the upper and lower wicks stop at its edges, as on TradingView. With the body and borders both turned off, the wick still runs from high to low. Borders turned on with the body turned off now show even when they're the body's colour. Thanks to the author of pull request #31.
- **Pine inputs take any display value, as on TradingView.** `display = display.all - display.status_line`, a constant holding one, or one imported from a library now compile; an input shows in the status line and Data Window by the parts of the value that name them. Thanks to the author of pull request #30.
- **No false price gap where Yahoo adjusted a split only part of the way back.** Yahoo sometimes adjusts prices for a split or bonus only back to the start of that year, so the chart dropped (or jumped) by the split's ratio on an ordinary day: TRENT on 1 Jan 2026, CONCOR on 1 Jan 2025, GPIL and MOTILALOFS on 1 Jan 2024. Opentern now finishes the adjustment, and leaves real moves and Yahoo's one-day bad prints alone.

## 0.3.14 (2026-12-03)

Favourite bars styles in the top bar, intervals and styles that work the same way, a top bar that fits narrow windows, and a fix for live strategies using `calc_on_order_fills`.

### New
- **Favourite bars styles in the top bar.** Star a style in the Bars style menu (Candles, Line, Heikin Ashi…) and it sits in the top bar as its own button, as starred intervals do; click one to switch the chart to it. The menu opens from the caret beside them. Thanks to the author of pull request #28.

### Changed
- **Intervals and bars styles work the same way.** Both menus show a star on every row and stay open while you star and unstar, so you can pick several at once. The current interval or style always shows beside its menu button, including when nothing is starred (unstarring every interval no longer brings the default six back).
- **The top bar fits narrow windows.** As the window narrows, starred styles and intervals other than the current one step out first, then the other tools one by one from the right, down to the ticker and the interval.

### Fixed
- **A very narrow chart no longer stops drawing.** A chart in a many-chart layout could be narrower than one bar, which crashed its price scale.
- **`calc_on_order_fills` orders survive subsequent live updates.** An order created by a fill recalculation on a forming bar is no longer lost on the bar's next update when `calc_on_every_tick` is off, matching TradingView. Thanks to the author of pull request #29.

## 0.3.13 (2026-12-02)

Pine inputs that work like TradingView's, with time and price points you place and drag on the chart; price alerts on the price scale; exact prices and dates for drawings; and a price scale that can fit the candles alone.

### New
- **Pine input settings as on TradingView.** Inputs can share a row (`inline`), show help under an info icon (`tooltip`) and grey out until another input turns them on (`active`); values can show in the legend and Data Window on their own (`display`); scripts that ask for confirmation open a dialog before they run. Timeframe, session, time and text-area inputs get their own controls, and a time input has a calendar to pick the day from (the screener's script settings too). Thanks to the author of pull request #21.
- **Pine input points.** Select an indicator on the chart to drag its time and price markers. Use Reset points in its menu to place them again. Scripts that ask for interactive inputs let you place them before the confirmation dialog. Thanks to the author of pull request #27.
- **Your price alerts on the price scale.** Each active price alert shows as a tag with an alarm clock and its price on the chart's price scale: click it to edit the alert, drag it to move the alert to another price (a line shows where while you drag; Ctrl+Z puts it back if it moved by accident), right-click it for its menu. Turn it off in Chart settings → Scales and lines → Alerts on the price scale; Alert lines there still adds a line across the chart. Thanks to the author of pull request #23.
- **Type a drawing's exact price.** A horizontal line or ray shows its price in its toolbar: type a new one (or step it a tick with ↑/↓) instead of dragging the line into place. Trend lines, rays, channels, rectangles, Fibs, patterns, text and the other drawings get a Coordinates button (the crosshair) that lists each point's price, date and time to type in; a vertical line, anchored VWAP or volume profile shows just its times. A typed time goes to the start of the bar it falls in. Thanks to the author of issue #25 for the idea.
- **Scale price chart only.** Right-click the price scale for its menu: auto, log and percent, and "Scale price chart only", which fits the scale to the candles so an indicator drawn far from the price (a distant support or resistance zone) no longer squashes them; the indicator still draws, off screen until you drag the scale out. Also in Chart settings → Scales and lines. Thanks to the reporter of issue #26.
- **Always show stats** on a Long or Short position (the calculator on its toolbar) keeps that box on the chart, as TradingView's option does. It's off by default.

### Changed
- **A position's size box shows only when you need it.** The box with the risk/reward ratio, quantity, risk and reward appears while a Long or Short position is selected or under the pointer; the target and stop labels stay as before. Thanks to the author of pull request #22.
- **Alerts are listed by their message.** In the Alerts panel each alert's title is the first line of its message, with the ticker leading the line under it ("SPX price crossing 7788.6"), so you can tell what each one is for. An alert without a message keeps the ticker as its title. The tag on the price scale shows the message when you point at it.
- **Antigravity's usage card shows how to see your limits.** Antigravity doesn't share them with apps, so the card now gives the command to run in a terminal, `agy usage`, with a copy button.

## 0.3.12 (2026-12-02)

A bigger screener (several indicators, each with its own settings, and crossed above/below filters), faster stock prices on charts, quieter polling while markets are shut, and a gentler response when Yahoo limits requests.

### New
- **Several indicators in the screener.** The + beside the indicator box adds another (up to 15, each growing in smoothly), each its own column named after it ("RSI 7", "MACD 12 26 9"). The sliders button by a box sets its inputs (RSI length and the rest); × takes it away. Filters can use any of them.
- **Search the screener's indicator list.** Each box's list has a search at the top, as the timezone list does; Enter takes the first match.
- **"Crossed above" and "crossed below" in screener filters.** "RSI crossed above 60" finds tickers whose RSI just crossed 60, not ones already above it. It works on any column, including every indicator box, with any value. Compare with another column instead of a number ("RSI crossed above its MA", "Price above SMA"), look back up to 20 bars ("crossed in the last 3 bars"), and tick Closed bars to leave out the bar that's still forming. The agent can set them too.
- **Hide screener columns.** Hidden, at the top right, lists every column with a checkbox; tick the ones you don't want in the table.

### Changed
- **Screener filters look like one group**: an outlined card instead of a grey patch behind the controls.
- **Faster prices on your charts.** A Yahoo symbol (stocks, indices, forex) updates every 10 seconds while its market trades, instead of 30: on every chart in a layout, on compared symbols and for alerts.
- **Yahoo prices rest while their market is shut.** Charts, alerts, the watchlist and other quotes are asked for at their usual pace from 5 minutes before the market opens to 5 minutes after it closes (US stocks: with pre-market and after hours), and every 5 minutes otherwise. Each market follows its own hours. Prices from your own Alpaca, OANDA, Upstox or IBKR account follow the same hours (OANDA every 10 seconds, the others every 30, within their limits).
- **When Yahoo limits requests, Opentern backs off.** Every Yahoo request pauses for 2 minutes (longer if it happens again) instead of each chart retrying, which could make the block last longer; then they resume gently. Charts say "Yahoo is limiting requests" meanwhile.

### Fixed
- **1-minute Yahoo charts move with the price.** The forming bar used to change only once a minute (Yahoo leaves it empty until the minute ends); it now follows each poll.

## 0.3.11 (2026-12-01)

Antigravity joins Claude and Codex in the agent panel; nine more drawing tools; pitchfork styles and stats on lines; Pine plots, backgrounds and gradient fills as on TradingView; and panes that fold away when their indicators are hidden.

### New
- **Antigravity in the agent panel.** If you use Google's Antigravity CLI (`agy`), pick it beside Claude and Codex. Opentern starts your own `agy` over the Agent Client Protocol, the way Google's terms allow: your own sign-in (run `agy` in a terminal once), agy's own models and permissions, and nothing runs until you send a message. It sees the chart and uses the same tools as the other agents. In Auto, Opentern's own tools run without asking; the effort slider sets agy's thinking level.
- **Nine more drawing tools.** Regression trend (a regression channel with standard-deviation lines and Pearson's R), Flat top/bottom, Fib time zone, ABCD pattern (with the leg ratios and where AB = CD), Head and shoulders (with its neckline and measured target), Elliott impulse wave, Highlighter, Callout and Price label. They're in the toolbar's groups and the agent can draw them. They have no keyboard shortcut yet; set one in Settings → Keyboard shortcuts.
- **Pitchfork styles and levels.** A Pitchfork's bar picks Original, Schiff or Modified Schiff, and its Levels panel adds lines between and beyond the tines (0.25 to 2, each with its own colour) with a shaded background. New pitchforks look like TradingView's: shaded, with green halfway lines and blue tines. Thanks to the author of pull request #19, whose halfway lines started this.
- **Stats on lines.** The info button on a Trend line, Ray, Extended line or Arrow shows its change, percent, bars, time and angle beside it.

### Fixed
- **Strategies with "recalculate after order is filled" match TradingView in two more cases.** An order sent right after a fill at a bar's open now fills at that same open, not at the next high or low. And a fill at the close (with "fill orders on bar close") no longer runs the script again on that bar, so it sees the new position on the next bar, as on TradingView. Thanks to the author of pull request #8 for the TradingView runs that showed both.
- **Pine plots look and read as on TradingView.** `display` now picks each place on its own (the chart, the status line, the Data window and the price scale), and a plot follows its `format`, `precision`, `trackprice`, `show_last`, `editable`, `force_overlay` and `linestyle`. Step line with diamonds, Step line with breaks and Area with breaks are drawn as such (and offered for every indicator), `plotarrow` sizes its arrows by value, `plotcandle` takes wick and border colours, and settings that come from inputs update as you change them. Thanks to the author of pull request #20.
- **Backgrounds and bar colours from Pine scripts.** Each `bgcolor` is its own layer, so several stack as on TradingView instead of the last one winning, and each has its title, checkbox and colour in the Style tab with `show_last`, `display`, `offset` and `force_overlay`. `barcolor` works the same way, and from a script in its own pane too.
- **Hidden indicators fold their pane away.** Hide every indicator in a pane below the chart and the pane shrinks smoothly to a strip with just their legend, so the chart gets the room; show one again from its legend and the pane opens back to its size.
- **Gradient fills.** `fill()` with a top and bottom value and colour now shades each bar from one colour to the other, not just in the top colour. Fills also follow `fillgaps`, `show_last` and `editable`, and `hline(editable=false)` stays out of the Style tab.

## 0.3.10 (2026-11-30)

Order flow, a new depth of market; themes in dark and light pairs; Brazilian stocks; strategy orders that wait and fill on live bars; typed position prices; an agent that reads the calendar and the order book; extended hours from Interactive Brokers and Alpaca; and the drawing pencil back on the toolbar.

### Changed
- **The pencil is back on the drawing toolbar.** "Stay in drawing mode", under the magnet, keeps a drawing tool picked after each drawing; turn it off to go back to the cursor. It's the same switch as Settings → Drawings → After drawing.
- **The Strategy Report's chart opens on "All bars"**, the same span as the report's numbers. "First trade" is a click away, and the chart remembers whichever you picked last.
- **Line width and style are buttons.** On a drawing's bar (and in Settings → Drawings) the width and style dropdowns are now two buttons that show the line as it is; click to step to the next width or style, right-click to go back.
- **Choosing what an alert watches.** Watch lists the price, each indicator and each line once; an indicator's plots and alerts are in a second list under it. Plots a script keeps off the chart (`display.none`) are no longer offered.
- **Alert history is in the Alerts panel.** The clock button at its top shows what fired (the bin clears it) and goes back to your alerts; the Alerts log tab at the bottom is gone.
- **Rename scripts that are on the chart.** Rename (and moving into a folder) in the Script Editor's explorer now works for scripts on a chart too: they stay on it with their inputs and look, and saved layouts follow the new name.
- **A simpler alert form.** The Name field is gone (an alert shows its ticker and message), and the Message box just says "Something to remember".

### New
- **Type a position's prices.** The calculator on a Long or Short position's bar opens a panel with Entry, Take profit and Stop loss to type in, above the position size; ↑ and ↓ step them by a tick. Thanks to the author of pull request #17.
- **Brazilian stocks (B3).** Search for a ticker or a company (`PETR4`, `ITSA4`, `Itaúsa`) and pick its B3 listing (`BMFBOVESPA:PETR4`): stocks, units, FIIs, ETFs, BDRs and the odd-lot market, from Yahoo, 15 minutes late. Daily history goes back to 2000, 1-minute bars about a week, 5- to 30-minute bars about 60 days. Dividends and splits show on the chart, prices are in reais with B3's sessions (to 18:00, or 17:00 while the US is on summer time) and holidays, and onboarding offers Brazilian Markets. A ticker search misses can be typed as `BMFBOVESPA:TICKER`. Thanks to the author of pull request #16. Search now ignores accents too.
- **Order flow, a new depth of market.** Three calm tabs on a live order book: **Book** (what's waiting, grouped, with running totals), **Delta** (what was added, pulled and traded at each price over 5 s to 5 min) and **DOM** (a still price ladder with what sold and bought at each price). Turn on **Trade** to click a bid to buy or an ask to sell, as paper orders; it shows the order first, your orders sit on their rows with × to cancel, and it pauses while the book is stale. Books stay in step with Binance, Bybit, OKX, Coinbase, Kraken and Hyperliquid as each documents, and start again on a gap. More columns in ⚙.
- **The agent reads the calendar and the order book.** It can look up market holidays and a stock's dividends, splits and earnings, and read the Order flow panel's book, delta and trades (it opens the feed itself when the panel is shut).
- **Extended trading hours in Chart settings.** Symbol → Session turns pre-market and after hours on or off, like the EXT button; with "Apply to all charts" it sets every chart at once.
- **EXT with Interactive Brokers and Alpaca.** Pre-market and after-hours bars now come from IBKR's gateway or Alpaca when they're your source for US stocks, not only from Yahoo. Thanks to the author of issue #15.
- **Themes in pairs.** Every dark theme has a light partner, and the moon and sun button switches between them: Tern Dark and Tern Light, Midnight and Daylight, Tokyo Night and Tokyo Day, Mocha and Latte, Graphite and Snow, Ember and Paper. Tokyo Day, Graphite and Ember are new; Nord, Gruvbox, Kanagawa, Everforest, Flexoki, Rosé Pine Dawn and Lupine are gone (if you used one, you get the nearest of the new ones). Opentern Light is now Tern Light.
- **Charts match the theme.** Candles and the canvas take the theme's colours, and Volume's bars take the candles'. Colours you set in Chart settings are kept for the theme you set them in: switch themes and that theme's own come back.
- **Apply to all charts.** A switch in Chart settings, beside Template, puts the look on every chart in the layout, in all its workspaces.
- **Switch layouts from the keyboard.** Alt+PgDn and Alt+PgUp open the next and previous saved layout (Settings → Keyboard shortcuts → Workspaces).
- **Colour and italics for text on lines and boxes.** The Text panel has its own colour for the text (it follows the line's until you pick one) and an Italic button. The Text tool has Italic too.

### Fixed
- **Live strategy orders no longer vanish.** On a strategy with `calc_on_every_tick`, an order sent while a bar is still forming used to be dropped on the bar's next update, so it never filled. It now waits and fills when price gets there, as on TradingView, with or without `calc_on_order_fills`. Thanks to the author of pull request #18.
- **`calc_on_order_fills` closer to TradingView**, checked against TradingView runs from the author of pull request #8. When an order reverses a position, the script no longer runs once in between with the position flat. An object made during a fill recalculation keeps the values it was given, and a `varip` value set only during a fill recalculation now shows in its history (`x[1]`).
- **Python scripts on Windows open no console windows**, and Opentern no longer picks the Microsoft Store's `python3` stand-in (which opened a console and waited) over the Python you installed. Thanks to the author of pull request #17.
- **Clean pre-market and after-hours candles.** Yahoo's extended-hours data has stray trades (a low of 19 on a 54 stock, a high of 306 on 219); with EXT on they drew huge wicks. They're trimmed now; real after-hours moves are kept.
- **2-day and 5-day bars on stocks** hold that many trading days and start on a trading day; they used to count calendar days, so a bar could start on a Saturday with one session in it.
- **Hour charts built from shorter bars have their full history.** 12h (and other whole hours Yahoo doesn't serve) came from 90-minute bars, which Yahoo keeps for 60 days; they now come from hourly bars, two years back.
- **Crypto bars line up on the oldest loaded day too.** 3-minute and other built intervals could start at odd minutes (12:01, 12:04) on the first day of history; they now start at midnight, as the exchange's own.
- **No stray bar after an early close.** On days the market closes early (the day after Thanksgiving), intraday charts no longer end with an empty bar just after the close.
- **US stocks on Alpaca with EXT off** show regular hours only, with hourly bars from 09:30; pre-market and after-hours bars and trades used to show anyway.
- **Interactive Brokers stocks follow US market hours and holidays** (the market dot, closed days), and show the EXT button.
- **Buy & hold in the Strategy Report's "First trade" view** starts from zero with Equity, where the chart starts, so the two compare over the strategy's span ("All bars" keeps the report's basis, the first bar's open). Thanks to the author of pull request #9 for spotting it.
- **Typing in the agent panel.** After clicking in the panel or selecting a message's text, typing goes back into the prompt box instead of starting a symbol search.
- **The ladders on a thin market.** Order flow's Delta and DOM ladders centre between the best bid and ask, so both show even when the spread is wide (Coinbase's BTC-USDT, for one); before, the asks could be off the top.
- **The agent's usage ring:** its filled part lines up with the ring under it.
- **Pine: `na` colours on drawings mean none.** `box.new(border_color = na)`, `label.new(color = na)` and the like draw no border or background, as on TradingView; a colour left out still gets the default. A positional `na` after chart points (`box.new(p1, p2, na)`) is read in the right place too.
- **New workspaces go at the end** of the row, not next to the one you're on.
- **Radio buttons** in Settings no longer have their left edge cut off.
- **The right-click menu over another chart.** In a multi-chart layout, the menu's items now work where it hangs over the next chart, instead of switching to that chart.
- **Chart templates menu.** Saved chart templates are rows like the indicator templates: click anywhere on one to apply it, the star in front makes it the default for new charts (filled when it is), and the bin shows when you point at it.

## 0.3.9 (2026-11-29)

Workspaces, text on lines and boxes, alert lines on the chart, position size, several drawings at once, resizable charts, heavy scripts that no longer freeze the app, and scales that zoom as on TradingView.

### New
- **Collapse the legend.** A small button under the price chart's legend folds its indicator rows away so you can see the chart, and brings them back; each chart remembers it.
- **Workspaces.** A row of numbered pills above the top bar, each its own set of charts: symbol, interval, indicators and multi-chart grid. Only the one shown loads and streams, so many stay cheap, and they all come back with the layout after a restart. A workspace is named after its main chart until you rename it (double-click, or right-click for Rename, Duplicate, Close and Close others); drag pills to reorder, middle-click to close. A new workspace starts blank with symbol search open. Every workspace uses workspace 1's chart settings (colours, background, grid) until you change them in that workspace. The pills scroll sideways when there are more than fit. Each chart comes back scrolled and zoomed as you left it, also after a restart. The overview, layout, full screen, snapshot and Settings buttons moved up into this row, so the chart gets a little more height. Keys, as in a browser: Ctrl+Tab and Ctrl+Shift+Tab, Alt+1 to 9, Ctrl+T new, Ctrl+W close, Ctrl+Shift+T reopen; all changeable in Settings → Keyboard shortcuts.
- **Text you can size and turn.** Select a text and drag the handle at the end of its line to make it bigger or smaller, or the knob above it to turn it; it snaps level, upright and to the slope of the trend lines on the chart, so a label can sit along one. Its bar has the size and Bold.
- **Text on lines and boxes.** Trend lines, rays, extended lines, arrows, horizontal and vertical lines, channels and rectangles take text from the T button on their bar: it runs along the line (a vertical line's reads upward) and sits at the left, middle or right, above, on or below it (inside a rectangle). Click the text to pick the drawing. Ideas from pull request #11, thanks to its author.
- **Alert lines.** Chart settings → Scales and lines → Alert lines shows your active price alerts as lines, with their price on the scale and their name when you point at one. Drag a line or its price tag to move its alert; right-click either to edit or delete the alert, or change the lines' colour, width and style. Off to start with. From pull request #11's idea.
- **Drawing settings.** Settings → Drawings sets the look every tool's new drawings start with (colour, fill, width, line, text size), with a sample of each, and what happens after a drawing: keep the tool, or go back to the cursor. From pull request #11's idea.
- **Resize, switch and maximize charts.** In a multi-chart layout, drag the edge between charts to resize them (kept with the layout; the layout menu resets them). Alt and the arrow keys move to the chart left, right, above or below, and Alt+Enter shows the active chart alone and back (all changeable in Settings → Keyboard shortcuts). From pull request #11's idea.
- **A right-click menu on the chart**, in the dialogs' look: reset the chart view, copy the price under the pointer, add an alert there, remove the drawings (Ctrl+Z brings them back) or the indicators (it asks once), and Chart settings. From pull request #11's idea.
- **Position size on Long and Short positions.** The calculator button on their bar sets the account size, the risk (a % of it or an amount) and the lot size; the position shows the quantity to trade and what the stop risks and the target wins. From pull request #11's idea.
- **Rectangles have 8 handles:** the corners and the middle of each side, so one side can be moved alone. From pull request #11's idea.
- **The agent can do more:** switch, create, rename, reorder and close workspaces; edit any drawing and set text placement, Fib levels and position sizing; set the drawing defaults and templates; maximize charts; turn on alert lines; move alerts. It asks before deleting all alerts.
- **Delete all alerts** from the bin beside "+" in the Alerts panel (it asks once first).
- **Several drawings at once.** Ctrl+click drawings (Cmd on a Mac) to pick more than one, or hold Ctrl and drag a box from an empty spot. Drag any of them to move them all; Delete removes them all (Ctrl+Z brings them back), and their bar sets one colour or locks them. From pull request #11's idea.

### Changed
- **The Strategy Report's chart starts at the first trade.** A switch beside Regular and Percent, First trade or All bars, picks whether the equity chart spans just the strategy's trades (so the curve and drawdown use the whole width) or the chart's whole history; it's remembered. Thanks to the author of pull request #9 for making the case.
- **The scales zoom as on TradingView.** The mouse wheel over the price scale zooms that scale (also a compared symbol's own scale, and over an alert's price tag), and over the time scale zooms the bars with the newest kept at the right. Dragging the time scale now goes TradingView's way: toward the right edge squeezes the bars, away widens them, and the date you grab stays under the pointer. Thanks to the author of pull request #13.
- **Dragging the chart keeps autoscale on**, as on TradingView: it scrolls through time, so zooming afterwards still fits the candles. Price panning starts once autoscale is off (drag the price scale or click "A").
- **Heavy scripts no longer freeze the app.** A script works through a chart's whole history whenever the history, its inputs or its code change (opening a chart, switching to four charts, loading more history, a feed arriving). That now happens on spare cores, all charts at once, while prices, the watchlist, search and alerts keep moving; the script's last result stays up and a small spinner shows in its legend row if it takes a moment. Opening four charts with a heavy script went from a freeze of over a second to none, and the scripts are ready about three times sooner. A script that crashes stops only itself and says so in its row. Live ticks on Renko, Kagi, Line break and Point & Figure charts no longer rerun scripts from the first bar, and a burst of ticks steps them once. Thanks to the author of pull request #12, who found the freeze; their Pine speed-up (method calls looked up once, not on every call) makes heavy scripts about 40% faster.
- **Notifications pop up** as small cards at the app's top right, in the look of the dialogs, for every notification (alerts that fire, snapshots, updates, paper trading). Point at one to keep it; click it to open what it's about, or × to put it away.
- **Neater handles.** A selected drawing's points are small white dots in a ring of its colour, a little bigger under the pointer; a text's turning knob shows a turn arrow.
- **Calmer side panels.** Alerts, the Object tree and data window, and Notifications have rounded rows that light up under the pointer, as the watchlist's, with more room between lines and no rules between rows. The Object tree's buttons show on hover (hidden and locked ones stay shown), drawings show their text, and its headings are in plain case.

### Fixed
- **Scripts that read another symbol can no longer crash the app.** A `request.security` call inside a helper function (common in large scripts such as SMC indicators) could run itself over and over until the app crashed, or give wrong values; it now gives the right ones, and a request that really does loop stops with a plain error. Thanks to the author of pull request #14.
- **Scripts reading another symbol keep their live values.** Once a minute, the other symbols' prices are refreshed. That used to re-run every script on every chart from the first bar, resetting what they'd counted on live bars. Now only the scripts that read that symbol take in the new bars, and only on the newest bar; a refresh that fails keeps the prices they have. Thanks to the author of pull request #14.
- **Strategy properties and Data providers fit small windows:** their settings scroll and the buttons stay in view, and form scrollbars sit at the dialog's right edge (Create alert, Data providers, Paper Trading's tables, an index's members).
- **A legend with more indicators than fit** stays inside its pane: the last row says how many more there are (their names when you point at it), and clicking it opens the Object tree.
- **Saving a layout straight after opening it keeps its scripts** (ones not started yet were left out). Found in pull request #12.
- **Drawings use the colours you pick.** Long and short positions' two colour buttons set the target and stop zones (they used to change an unseen line), volume profile drawings' set the up and down volume, and price and date ranges' label follows the drawing's colour when the move is up.
- **The active chart's outline in a multi-chart layout** follows the rounded corners of the chart area.
- **The watchlist no longer flashes an old price** when you open a symbol: it showed the chart's cached last close for a moment, until fresh prices came in.
- **Currency pairs show all their decimals.** Pairs found by search or typed (EURGBP, GBPJPY, OANDA's) had 2 decimals; now 5, or 3 for yen pairs, as brokers quote them. Pairs saved before are fixed when they load.
- **Date range sync matches the dates** on charts of different widths, and again after a resize (it assumed an 800-pixel chart). Thanks to pull request #11 for finding it.
- **Hyperliquid prices keep the right decimals as they move.** Hyperliquid's price step depends on the price (five significant figures), so a coin that crosses 1, 10 or 1,000 (or BTC below 10,000) now shows and takes one decimal more or less right away, on the chart, in watchlists and in the DOM.

## 0.3.8 (2026-11-28)

Hyperliquid's markets, a deeper equity chart in the Strategy Report, Fib levels and drawing templates you choose, the Fed funds rate, indicators on indicators, and strategies that recalculate on order fills.

### New
- **The Fed funds rate.** Search "fed funds" or "EFFR" for the US effective federal funds rate, daily since July 2000, from the Federal Reserve Bank of New York. The Fed's target range shows as a band behind it and in the legend ("Target 3.75–4.00%"), and the day's change is in basis points. It's published once a day around 9:00 a.m. New York time, so it has daily, weekly and monthly charts only.
- **Correlation Coefficient** is a built-in: how closely the chart moves with another symbol over the last bars, from −1 to 1. Adding it opens the symbol search to pick that symbol.
- **Symbol inputs use the symbol search.** A script's `input.symbol` is picked like any symbol, from part of its name; with `confirm = true` the search opens as soon as the indicator is added.
- **Indicators on indicators.** An indicator's Source can be another indicator's line on the chart, as on TradingView: an RSI of an EMA, a moving average of a script's plot, a script acting on another script's signal. Built-ins and scripts in every language can (in Luau, JavaScript and Python, `bar[src]` or `bars[src]` gives the line); the list never offers a loop, links come back with the layout, and removing the source puts its readers back on their own.
- **Text in any language shows.** Characters the app's fonts don't have (Chinese, Japanese, Korean, Arabic, Hebrew, Thai, the Indian scripts and more, in your scripts and names) are drawn with your computer's own fonts, without making the app any bigger.
- **30-Day Fed Funds Futures** (`CBOT:ZQ1!`): search "ZQ" or "fed funds futures". Prices are 100 minus the month's expected average rate, delayed 10 minutes.
- **Your own scripts in the Indicators dialog.** "My scripts" lists the indicators and strategies in your scripts folder, by their titles; search finds them too, and they can be starred.
- **Strategies can recalculate on order fills.** A Pine strategy with `calc_on_order_fills = true` runs again right after each fill, as on TradingView, so it can place orders for the rest of the same bar (a take-profit right after an entry, say). Thanks to the author of pull request #8.
- **An exchange's symbols at a glance.** Type an exchange and a colon in the symbol search (`HYPERLIQUID:`, `BINANCE:`, `OKX:`) to list its symbols, the biggest coins first.
- **Fib levels you choose.** Select a Fib retracement or trend-based extension and press Levels on its bar: switch each level on or off, change its value or colour, remove it, or type a new one (1.272, -0.27). Reset levels brings back the standard set, and the star keeps your levels for new Fibs. The retracement's levels above 1 (1.618, 2.618…) are there, off to start with.
- **Hyperliquid perpetuals.** Search for a coin and pick its Hyperliquid perpetual (`HYPERLIQUID:BTCUSDC.P`, named in USDC as on Hyperliquid): chart, live bars, watchlist quotes, the hourly funding rate in the legend and the DOM's order book. The markets of Hyperliquid's builder-deployed dexes are there too (gold, silver, oil, forex, stock indices and stocks): search for `GOLD`, `SP500` or `EURUSD`, a company (Tesla) or a name like SpaceX; they read `XYZ_GOLDUSDC.P`, the dex first, and show gold's picture, the currency's flags, the index's badge or the company's logo. Hyperliquid keeps only its newest 5000 candles per interval, so 1-minute history goes back about 3.5 days (daily goes back to the listing).
- **Alert or line from the price scale.** A + follows the pointer beside the price scale: click it to add an alert at that price (the alert dialog opens with it filled in) or draw a horizontal line there; the dashed line stays on that price while you choose.
- **Drawing templates.** The Template button on a selected drawing's bar saves its style under a name (two setups for the same Fib, say) and applies a saved one with a click. Reset to default puts the drawing, and new ones of that kind, back to the standard style.

### Changed
- **One Opentern at a time.** Opening Opentern while it's already open brings the open window forward instead of starting a second copy, so settings and layouts are never saved over each other.
- **The Windows installer looks like the others:** `install.ps1` shows the green logo, a progress bar and ticks in Windows Terminal and PowerShell's console, and plain lines anywhere else.
- **The agent writes Pine.** Asked for an indicator or a strategy, Claude or Codex writes it in Pine Script unless you ask for another language, and keeps a script's own language when changing it.
- **Drawing tools simply stay picked.** Draw as many as you like with a tool until you pick another, the cursor, or press Esc. The "Stay in drawing mode" button is gone.
- **Replay controls** match the favorite drawings toolbar: the same rounded bar, icon buttons with their names in tooltips, and dividers.
- **Indicator settings:** a long input name wraps instead of running under its box. Clicking a number puts the cursor where you click instead of selecting it all, and ↑/↓ step it by the script's `step` (1 for whole numbers when a script sets none).
- **Easier to hit:** indicator names and their buttons on the chart are a little larger.
- **Date ranges (1D to All) no longer jump:** the chart shows the chosen range from the first bars on, instead of showing them at the old zoom for a moment and then snapping.
- **Top bar icons** are the size of the drawing toolbar's, and undo and redo look like its buttons.
- **A tidier Script Editor explorer:** rounded rows like the watchlist's, headings in plain case, folders whose arrows turn as they open, a rename box that lines up with the name, and a script you drag follows the pointer to the folder it lands in.
- **Calmer panels:** the bottom panel's tab strip has more room above and below, the line that resizes it is bolder, and the open file in the Script Editor is marked along its bottom edge.
- **A deeper equity chart in the Strategy Report.** Its legend turns Equity, Buy & hold and Drawdown on and off; it shows money or percent, on a linear or log scale, with dates along the bottom. Drag across it to zoom into a range and see that range's profit, drawdown and trades; double-click to see everything again. Click it to show that day on the price chart. The worst drawdown stands out in the drawdown strip, the tooltip lists the trades that closed on a bar, and the three lines' colours are in Strategy settings. Buy & hold now matches the report's Buy & hold return. Thanks to the author of pull request #9.

### Fixed
- The countdown to the bar's close on the price label ticks once a second. It used to pause for nearly two seconds and then catch up.
- The macOS installer stopped with "left_part?: unbound variable" before downloading. macOS runs the script with an older shell that misread the progress bar's dots.

## 0.3.7 (2026-11-26)

A favorite drawings toolbar, keyboard shortcuts you can change, and drawing tools that stay picked.

### New
- **Favorite drawings toolbar.** Star a tool in the drawing toolbar's lists and it gets a one-click button on a small bar that floats over the chart. Turn the bar on with the star in the drawing toolbar. Drag it anywhere over the chart by its handle, stand it upright, fold it down to its handle, or drag its tools into another order. It shows only over the charts and stays out of snapshots. Thanks to the author of pull request #4.
- **Your own keyboard shortcuts.** In Settings → Keyboard shortcuts, press the pencil beside a shortcut and then the new keys; Delete takes one off, and a changed one has a button back to its default. Keys two shortcuts share are marked with a "!" (the one you set wins). Menus and tooltips show yours.

### Changed
- **A drawing tool stays picked** after you place a drawing, so you can draw another right away; Esc puts it down. Turn off "Stay in drawing mode" in the drawing toolbar to go back to the cursor after each one.
- **The drawing toolbar's buttons lose their little arrows.** Click a tool that's already picked, or right-click any of them, to open its list.
- **Stars are smooth and crisp** wherever you mark a favorite.
- **The bar for a selected drawing** matches the new floating bars, and opens clear of the favorite drawings toolbar.

### Fixed
- **The bar for a selected drawing no longer shows over Settings** (or the market overview, a maximized panel or a snapshot).
- **Long tool names no longer run into their shortcut** in the drawing toolbar's lists; a menu shortens a name rather than overlap.

## 0.3.6 (2026-11-26)

Updates and installs that finish, even on a patchy connection or a full disk.

### Fixed
- **Updates no longer freeze at 100%.** Opentern waited without limit on a GitHub download server that didn't answer, and could sit there for minutes before checking the download; it now gives up on such a server in seconds and uses another. Downloads come in pieces, so one that stalls or drops carries on from where it stopped.
- **A failed update says why and offers Try again,** in plain words (no connection, no room, a damaged download), instead of leaving the bar where it was. Each step shows as it happens: downloading, checking, installing.
- **Half-finished updates no longer pile up** next to the app; what an interrupted update left behind is cleared on the next launch.
- **The install command no longer fails when the temporary folder is full:** it downloads to your cache folder instead, tries again when a connection drops or stalls, and says what went wrong in words when it can't.
- **The Windows install command** tries again on a dropped connection, and always checks the download against the release's checksums.

## 0.3.5 (2026-11-26)

Nine languages, a new agent panel with an effort slider, smoother motion throughout, and a full check of the script engines.

### New
- **Opentern in your language.** German, Spanish, French, Portuguese (Brazil), Swedish, Russian, Hindi, Japanese and Simplified Chinese, besides English. It follows your system's language; pick another in Settings → General → Language. Your scripts, saved names and tickers stay as they are.
- **Effort.** Choose how hard Claude or Codex thinks, with a slider under the models in the agent panel. Each chat keeps its own; until you pick one, your agent's own setting applies.

### Changed
- **A new agent panel.** Soft rounded cards in your agent's own colours, usage limits behind a button as meters that show how much of their time has passed, steps in one tidy pill, coloured code that scrolls sideways, a copy button under replies, clear permission buttons and how long a turn takes. Click the logo to choose an agent or account, and a chat's title to rename it. The message box stays at the bottom, and an arrow takes you back to the end when you've scrolled up.
- **The agent icon** gets a dot when an agent needs you or is done.
- **Smoother motion.** Menus, dialogs and tooltips ease in and out, and hovers ease instead of snapping.
- **Fewer tooltips.** Buttons that say what they do no longer repeat it.
- **"Theme" beside a colour** in chart settings is a plain underlined link.
- **Signing in to Claude Code or Codex** happens in your terminal: the agent panel shows the command to copy, for the account you picked. Opentern takes no part in it.
- **Claude Code knows it's running in Opentern**: the app tells it its name, as it does Codex.

### Fixed
- **Claude Code signed in through environment variables** (a long-lived token, Amazon Bedrock, Google Cloud, Microsoft Foundry) is no longer ignored in the agent panel.
- **Codex's models.** The menu kept the list from the first time it was opened; now it loads the current one each time you start Opentern, like Claude's.
- **Luau, JavaScript, TypeScript and Python scripts.** Averages and highs/lows can change their length from bar to bar, a quantity of 0 orders nothing, levels follow their inputs, and daily bars carry their session's opening time. In Python, an infinite value no longer stops the script, orders take a series for their size and targets, and other programs' output can't break it.
- **Pine scripts.** A full check of the engine fixed many scripts that stopped with an error or showed wrong values: `request.security` with your own functions, variables, loops and several symbols; dates, weeks and sessions on US daily charts; hourly bars on NSE and other exchanges that don't open on the hour; moving averages and highs/lows whose length changes; inputs grouped with named constants; date inputs; deleted drawings; risk rules in strategies; and over 80 missing functions. Strategies now follow the default FIFO closing rule, fill limits without slippage and wait for stop-limits. Heikin Ashi requests, `varip`, `indicator(timeframe = …)` and version 3 and 4 scripts now work. Thanks to the author of pull request #3 for pointing at the first ones.
- **Panels in narrow windows.** Every bottom panel fits half a laptop screen: tabs scroll sideways with the open one in view, Paper Trading and the Strategy Lab stack, and the Strategy Report, screener, seasonality table, Script Editor and alerts log no longer run past their edges or overlap.
- **Dividend, split and earnings details** no longer show through a dialog.
- **The opacity slider's handle** covers the end of its line at 100%.

## 0.3.4 (2026-11-24)

A sharper, calmer look throughout, symbol search with prices, a custom colour picker, a keyboard-friendly script explorer and three new indicators.

### New
- **Three more built-in indicators** (102 in all): Moving Average Adaptive (Kaufman's KAMA: quick in a trend, flat in chop), Moving Average Hamming, and Moving Average Channel (averages of the highs and the lows, the band between shaded).
- **Pick any colour.** The colour picker has a Custom tab: a saturation and brightness square, a hue bar, and hex and RGB fields, with the opacity slider under both tabs.
- **Prices in symbol search.** Each result shows its price and today's change, so you can tell listings apart before opening one.
- **Star a symbol from search.** The star on a row (or Shift+Enter) adds it to the open watchlist, or takes it out, without leaving the search.
- **Search by coin name and with typos.** "bitcoin" finds BTCUSDT, "solana" finds SOL; "RELAINCE" still finds Reliance; a word of a company's name works too ("Mahindra").
- **Every exchange in the Calendar.** Besides the US and India, the Calendar lists holidays, half days and special sessions for London, Frankfurt, Paris, Zurich, Tokyo, Hong Kong, Shanghai, Seoul, Taipei, Singapore, Sydney, Toronto and São Paulo, grouped by region (folded until you open one).
- **The script explorer works from the keyboard.** Click a file, then use the arrows (Right opens a folder, Left closes it), Enter to open, F2 to rename, Delete to delete (it asks first), Ctrl+C or Ctrl+X then Ctrl+V to copy or move a script into a folder, and a letter to jump to a name.

### Changed
- **Simpler alert setting.** Settings → General → Alerts asks one thing, what happens when Opentern is closed: pause alerts, keep checking them, or keep checking even after a restart.
- **A cleaner, sharper look.** Deeper night-sea surfaces in clear layers, hairline borders, a fresher tern green, and a rich deep-green fill for whatever is selected or switched on; the light theme is paper white on cool grey. Dialogs get a proper header, a firmer border and a soft green glow from the top; radio buttons, sliders, chips and text selection are redrawn to match.
- **See-through colours look like themselves.** A colour swatch shows the colour as it will look at its opacity (hover for the percentage), instead of a grey checkerboard.
- **The alert dialog, redesigned.** Labels sit above their fields, related settings share a row, the message box lines up with the rest, and where to notify you is a row of toggles (Notification, Sound, Webhook, Telegram, Email) that reveal their settings when on.
- **Watchlists switch by name.** The row of letter circles is now a strip of list names that scrolls sideways, with the open list highlighted.
- **Brighter heatmap tiles in light mode.** Small moves are clean greens and reds instead of dusty teal and pink.
- **Renaming in the script explorer** happens in a slim box in the row itself.
- **Data providers** has a clearer icon in Settings.
- **Search puts your symbols first.** Symbols in your watchlists or opened lately come before others that match as well, and the part that matched is highlighted.
- **Tab switches the search's kind tabs** (Shift+Tab goes back).

### Fixed
- **Lit buttons side by side no longer touch** (log and auto under the chart).
- **Enter opens the highlighted symbol at once.** On some networks it waited up to several seconds for a coin lookup, so it took a few presses (or a click).

## 0.3.3 (2026-11-23)

A smoother agent panel, 6-month and 1-year returns, a font of your choice and friendlier symbol search.

### New
- **The agent can move around the chart like you do.** It can pan back and forth, zoom in and out, fix the price scale to a range and ask what's in view, so it looks at the right bars before judging trades.
- **6-month and 1-year returns.** The market overview gains a 6M period (beside 1D, 1W, 1M, 3M, YTD and 1Y), custom indices show 6M and 1Y returns for the index and every member (and can colour their map by them), and the screener has Perf 6M and Perf 1Y columns you can sort and filter by.
- **Choose the app's font.** Settings → General → Font offers Inter, Geist, Onest, Plus Jakarta Sans, DM Sans, Figtree, Outfit, IBM Plex Sans and JetBrains Mono, each shown in its own face; the change applies at once.
- **Select and copy text in the agent panel.** Drag across part of a reply or one of your own messages to select it, then copy it.

### Changed
- **Friendlier symbol search.** Words can come in any order and match the ticker, the name or the exchange, so "NSE VIX" finds India VIX and "apple nasdaq" finds Apple; spaces and punctuation don't matter ("SP500" finds the S&P 500), and "NSE: VIX" works with a space after the colon.
- **Queue a message while the agent works.** With text in the box, the round button now queues it (as Enter already did) instead of stopping the agent; with the box empty it still stops.

## 0.3.2 (2026-11-22)

Logos and commodity icons show up again, and currency pairs show their flags.

### New
- **Currency pairs show their two flags.** USD/INR, EUR/USD and other forex pairs show both countries' flags overlapping, like TradingView, in place of a letter circle.

### Fixed
- **Logos show up again.** Built-in logos (coins like XRP and NEAR, Indian companies like SBI, TCS and Infosys) and commodity icons like silver's showed letter circles for minutes on the market overview, in search and in watchlists. They waited in line behind logos still being looked up online; now they appear at once, and logos that do need downloading come four at a time instead of one by one.
- **Very long custom formulas and Pine expressions no longer overflow on Windows.** A formula of thousands of symbols, or a Pine expression with thousands of terms, gives a plain error or works instead of closing the app.

## 0.3.1 (2026-11-22)

Markets around the world: indices, Treasury yields, VIX and the dollar index with every exchange's hours and holidays, crypto perpetual futures with their funding rates, commodity icons and spot prices, and more logos. Coins an exchange delists carry on where they still trade, and Opentern is sturdier against damaged or hostile data.

### New
- **Indices from around the world.** The Nikkei 225, FTSE 100, DAX, CAC 40, Euro Stoxx 50, SMI, Hang Seng, SSE Composite, KOSPI, Taiwan Weighted, Straits Times, ASX 200, TSX and Ibovespa, plus the S&P 500, Nasdaq 100 and Composite, Dow and Russell 2000, each with its exchange's trading hours. They show their country's flag, or TradingView's badge.
- **Holidays, half days and lunch breaks for every exchange.** Tokyo, London, Frankfurt, Paris, Zurich, Hong Kong, Shanghai, Seoul, Taipei, Singapore, Sydney, Toronto and São Paulo know when they're closed, so an index's open/closed dot, its daily bars and the Calendar widget are right. The Calendar lists the chart's exchange first, and each of its lists folds away with a click on its title (remembered).
- **Rates, volatility and the dollar.** US 3-month, 5-, 10- and 30-year Treasury yields, VIX, the Nasdaq 100's VXN, India VIX, the MOVE bond volatility index and the U.S. Dollar Index.
- **Crypto perpetual futures.** Binance, Bybit and OKX perpetuals (`BTCUSDT.P`) chart and stream live like spot, show up in search tagged "perpetual", and the legend shows the funding rate and the time to the next payment. The depth-of-market ladder works for Binance and Bybit perpetuals.
- **Commodity icons.** Gold and silver show stacked bars, platinum, palladium and copper ingots with their element, oil a barrel, natural gas a flame, and the farm and livestock markets their own pictures, in place of letter badges.
- **Logos for many more coins and stocks.** US and large Indian stocks get logoapi.sh's logos, coins quoted per thousand (1000SATS) show the coin's logo, and 27 more Indian companies (BHEL, GAIL, ITC, L&T, NTPC, ONGC, Sun Pharma and others) come built in. Fewer letter circles in the watchlist, search and market overview.
- **Spot commodities from OANDA.** With an OANDA key, search lists spot gold, silver, platinum, palladium, copper, WTI, Brent, natural gas, wheat, corn, soybeans and sugar beside the futures. Search tags each row "futures" or "spot".

### Changed
- **Clearer market names.** "US Markets" and "Indian Markets" replace "US stocks" and "India" in the market overview, hotlists, the Calendar, onboarding and settings; the screener's preset is "Indian large caps".
- **The crypto map shows the 150 most traded coins, sized by 24-hour volume on Binance.** Opentern no longer uses CoinGecko: its free API is meant for testing, and every price already comes from the exchanges.
- **Delayed futures prices are labelled.** Commodity futures charts show "Delayed 10 min": free sources get CME's and ICE's prices at least 10 minutes late. Daily closes are the official settlements.
- **A friendlier installer on Linux and macOS.** `install.sh` shows the Opentern logo, the version it's installing and a progress bar with megabytes, then a tick for each step. Piped into a log, it prints plain lines as before.

### Fixed
- **The first launch no longer stumbles over the price cache.** Opening it from several places at once could fail with "database is locked" (or, on Windows, "duplicate column name") on a new install.
- **A damaged or hostile script, formula or reply can't crash Opentern.** Testing with millions of mangled inputs found ways to: a Pine script nested thousands deep or asking an indicator for an absurd length, a custom formula thousands of brackets deep, or a price feed with impossible dates. Each now gives a plain error instead.
- **Safer with data from the internet.** The Interactive Brokers gateway's certificate check is only skipped for a gateway on this computer (an address that merely started with "localhost" used to pass). Requests that carry your API keys never follow a redirect to another site. Downloaded logos can't read files from your disk or ask for huge amounts of memory, live data connections cap their message size, and exported trade lists can't carry spreadsheet formulas from a script.
- **Coins an exchange stops trading carry on elsewhere.** When an exchange drops a pair (Binance still lists Monero's XMRUSDT, frozen since February 2024), watchlists, charts and price alerts move to the same coin where it trades, with a note saying so. The market overview no longer compares today's price with a delisted pair's old closes (it once showed Monero +331% on a new workspace).

## 0.3.0 (2026-11-21)

Paper accounts work like real ones, symbol search keeps up with your typing, data holds steady when Yahoo struggles, and Seasonality is right for US stocks and custom indices.

### New
- **A fair warning about Python, once per computer.** The moment a Python script shows up anywhere in your scripts folder (written by you, an agent or copied in), a short note says that Python scripts run with the same access as any program on your computer, and that Pine, Luau and JavaScript are sealed inside Opentern.
- **Set up paper accounts.** New account and the account menu's Account settings open a dialog for the name, starting capital, currency, commission, slippage and leverage. Changing the starting capital later keeps the profit and loss made so far.
- **Paper trading costs and limits, like a real account.** Slippage moves market, stop and trailing fills against you (limits fill at their price). Orders need buying power: equity times leverage, 1× being cash only, so an order larger than the account is refused. With leverage, falling below half the margin in use closes every position (a margin call, with a notification). Hover the account summary for margin in use and buying power.
- **Paper accounts in your own currency.** Keep an account in USD, INR, EUR and others: profit and loss on symbols priced in other currencies is converted at live exchange rates.
- **The agent manages paper accounts.** It can create accounts with these settings, change them, switch, reset and delete.
- **Search custom indices.** A search button beside Compare filters the list by name.
- **Search watchlists.** A search button in the Watchlist header finds a list by name; Enter or a click switches to it.

### Changed
- **Symbol search shows your recent picks.** With nothing typed, each tab lists the symbols you picked lately (the starter list until there are some).
- **Paper accounts are cash accounts unless you give them leverage.** Existing accounts start at 1×, so orders bigger than their equity are now refused. Reset account keeps all of an account's settings.
- **The paperclip opens the file picker straight away.** Paste image is gone from it; Ctrl+V still pastes an image.

### Fixed
- **"Check your internet connection" only when it's the connection.** When something else answered lately (a crypto stream, another request), a failure names the service instead ("Yahoo isn't answering right now (error 502).", "Couldn't reach Yahoo."), with a warning icon rather than the no-signal one. Messages clear as soon as data arrives.
- **Yahoo falls back to its second server.** When query1.finance.yahoo.com is slow (5 s) or failing, query2 is asked, and whichever answered goes first next time. Indian charts were getting 502s after 15 s on the first while the second answered at once.
- **Custom index charts survive a failing member.** One member's failed price update no longer stops the whole index: it's retried on its own and counts at its last price meanwhile. Opening an index reads its members' history from the cache (fetched in parallel) instead of downloading all of it again.
- **Members Yahoo no longer has are flagged.** A renamed or delisted member (Yahoo's 404) gets a warning sign by its name and in the index's header, saying to replace it.
- **Symbol search answers as you type.** S&P 500 and NIFTY 500 stocks and the exchanges' coins show at once; Yahoo's results join when they arrive, and a slow Yahoo no longer holds the list back.
- **Watchlist changes line up under Chg%,** with more room after the price.
- **The price cache opens reliably on a first launch.** Several parts of the app open it at once, and its one-time setup could fail with "database is locked".
- **Seasonality puts US months in the right column.** Months of symbols whose exchange is behind UTC (US stocks and funds) showed a month early, and each year's January return went under the year before. The Seasonality indicator on daily charts had the same one-day slip.
- **Custom indices' weekly and monthly bars are right when weights change mid-month.** Seasonality and 1W/1M charts of a custom index now build each week and month from the index's own days, so a member joining or a rebalance no longer throws off that month and the next.
- **Settings shows over a maximized bottom panel.** It used to open behind it; the panel comes back as it was when Settings closes.
- **The map of every index closes like the market overview.** Clicking its button again goes back to the index or Compare you were on.
- **Claude's model menu lists the newest models.** It now asks Claude Code which models are current (Fable 5.2 instead of 5.1), once a run when the menu opens.
- **The side panel lines up with a maximized bottom panel.** Their cards now start at the same height.


## 0.2.15 (2026-11-20)

Comparing many custom indices no longer freezes the app, and index boards show the watchlist's prices.

### Fixed
- **Compare indices no longer freezes the app.** With many custom indices, every new price used to redo every index's whole history (about a second each time, and again every 30 seconds while the market traded). Now only today is redone for the indices whose stocks moved, in a few milliseconds.

### Changed
- **Custom index boards match the watchlist.** Each member's price and day change are the watchlist's.
- **P/E and EV/EBITDA follow the live price** on index boards and in Compare.
- **Members' price history and company figures download once a day** instead of every 15 minutes; the live price keeps today's numbers moving in between.

## 0.2.14 (2026-11-20)

A symbol now shows one price everywhere at once, and pairs on Bybit, OKX, Coinbase and Kraken update live in the watchlist.

### Fixed
- **The watchlist and the market overview show the same price.** The watchlist takes the overview's prices as they arrive, instead of fetching on its own 30-second cycle and differing by a few paise.
- **A symbol shows one price everywhere at once.** A new price from the watchlist, a chart, the market overview or a hotlist now moves that symbol's price in all of them together.
- **Charted symbols are kept in step in every market**, not just US stocks: an Indian stock on a chart and not in the watchlist now moves its map tile and hotlist row too.

### Changed
- **Bybit, OKX, Coinbase and Kraken pairs update live in the watchlist** (about once a second), instead of every 30 seconds.
- **The India hotlist shares the watchlist's request** to Yahoo and works out its change the same way.

## 0.2.13 (2026-11-20)

Custom indices now update live, and Yahoo prices come from one shared batch request.

### Changed
- **Custom index stocks update live.** Each stock's price and day change in the Indices tab, and the index's own figures, now follow the market every 30 seconds while it trades (they used to wait up to 15 minutes).
- **Far fewer requests to Yahoo.** The watchlist, custom indices and the market overview now share one batch request per 20 symbols every 30 seconds (it used to be one request per symbol). Symbols whose market is closed are checked once after the close, then every 5 minutes. The market overview's full refresh runs only while its market trades, plus once after the close.

### Fixed
- **Email alerts are safer.** The mail library is updated to fix six security issues (published 17 Nov 2026), including a hostile mail server forging replies or crashing the app.

## 0.2.12 (2026-11-15)

A heatmap of all your custom indices, pre-market and after-hours prices
for US stocks, and warnings when prices stop updating.

### New
- **A map of all your custom indices.** The new map button beside + in the Indices tab shows every index's stocks on one heatmap, like the market overview: each index is a group sized by its stocks' market caps, each stock sized by its weight in the index, coloured by the change over 1D, 1W, 1M, 3M, YTD or 1Y. An index's name shows its own change for the period; click it to zoom in (Esc zooms out), and click a stock to chart it.
- **Pre-market and after-hours prices for US stocks, as on TradingView.** While they trade, the chart's legend shows a sun (pre-market) or moon (after hours) with the price and change on hover, and the price scale gets its own label and dotted line (Chart settings → Scales and lines). The market overview says when extended hours are on, and each tile's card shows the extended-hours price. Candles and the day's change stay on the regular session.

- **Says when prices stop updating.** If a live chart's prices haven't moved for 5 minutes while its market is open, the legend says "No new prices for 7 min". The watchlist dims such a price (hover says how long), and the market overview's header shows a warning.
- **Says when Yahoo is missing prices.** A BSE stock whose daily history Yahoo lacks (most of them) says so and points to its NSE listing. An Indian chart missing a recent special session (Muhurat trading) says that session isn't on it.
- **A daily backup of your workspace.** Opentern saves your watchlists, layouts, drawings, alerts, templates and paper accounts to `backups/` once a day and keeps the last week. Restore one from Settings → Export and import → From a file.
- **The price cache's size, and a button to clear it** (Settings → General → Price cache). It asks first and says what may not come back: sources keep only recent minute and hour bars, and special sessions recorded live are never downloadable.
- **Untested data providers are marked Beta.** Alpaca, OANDA, Upstox and Interactive Brokers haven't yet been tried with a real account.

### Changed
- **The market overview keeps up while markets trade.** Prices refresh every 30 seconds while the market is open (crypto always), instead of every 3 minutes.

### Fixed
- **Logos no longer cover the names on the Indices map.** A short tile put its logo on top of the ticker (the side panel open leaves less room); the text now moves down out of its way, or the logo is left out.
- **The Indices tab fits a narrow window.** With the window tiled narrow and the side panel open, the board's header pushed the board past the panel's edge and the index cards' changes ran out of their cards; the header now takes two rows and the cards drop the value before the change.
- **US stocks' 1D change in the market overview is right before the open and after the close.** It compared the extended-hours price with the close two sessions back (NVDA showed −6.18% before the open on 12 Nov when it had closed +2.87%). It now shows the regular session, like the chart and watchlist.
- **No more flat extra bar at the close on intraday stock charts.** Opened outside market hours, a 15m or 1h chart ended with a flat, volume-less bar at the closing price (Yahoo's latest-price point). The last bar now ends at the official close instead, and those bars are removed from the cache once.
- **Weekly and monthly stock charts include today.** The current week (month) ended at yesterday, and today showed as a separate bar dated today (NVDA's weekly chart had a "week" starting on Thursday). Weeks and months are now built from daily bars, as Indian stocks' already were.
- **A live chart no longer freezes after the computer sleeps or changes network.** A connection that died without closing kept the chart showing "live" on old prices for good. Quiet connections are now pinged, and one that doesn't answer is reconnected (within about a minute).
- **Watchlist stock prices keep updating while Binance is unreachable.** They used to stop until Binance answered again.
- **Live hourly bars from Upstox, IBKR and Alpaca line up with their history.** They were placed on the clock hour (09:00) while history starts at the session open (09:30, or 09:15 for NSE).
- **A damaged price cache is set aside and downloaded again** instead of being half-read.
- **The diagnostics log stays under about 2 MB.**
- **Charts build bars for sessions Yahoo skips.** During trading Yahoo's bars leave out (Muhurat trading), its latest-price point could keep the chart from building bars from the live quote.

## 0.2.11 (2026-11-10)

Diwali's Muhurat trading and special Saturday sessions now count in Indian
prices and update live while they run.

### Fixed
- **The day after a special session shows the right change.** Diwali's Muhurat trading (Sunday 8 Nov 2026) and special Saturday sessions were left out, so the watchlist and market overview measured from the session before (SBIN +2.31% instead of +2.56% on 9 Nov) and disagreed with the hotlists.
- **Special sessions update live while they run**, like a normal trading day: charts get the session's bars, weekly and monthly bars include it, and the market dot shows it as open. The Calendar lists upcoming ones with their times.

## 0.2.10 (2026-11-10)

Send messages to the agent while it works, paste images with Ctrl+V, and
chart legends whose buttons stay in reach.

### New
- **Send messages while the agent works.** Press Enter mid-task and your message waits under the reply, dimmed (× takes it back); the agent gets everything you queued as soon as it finishes, as in Claude Code. Stop puts them back in the box.

### Changed
- **Ctrl+V pastes an image in the agent panel** (Cmd+V on macOS), instead of Alt+V. Copied text and files paste as before.

### Fixed
- **Shift+Enter starts a new line** in the agent's message box; it used to send.
- **A strategy with many inputs can be hidden or removed again.** Its name on the chart used to run past the edge (with the side panel open), taking its buttons with it; a long name is now cut short with "…" (the full one shows on hover) so the buttons always fit.
- **SQLite security update.** The built-in database engine is updated for a medium-severity SQLite advisory (RUSTSEC-2026-0459).

## 0.2.9 (2026-11-09)

Custom indices always reach back to their oldest stock, and scrollbars that
stay out of the way.

### Changed
- **Scrollbars stay out of the way.** They no longer appear just because the pointer is over a list or table (on the Indices board they covered the tickers); they show while you scroll and fade out a moment later. Pointing right at the edge still shows a bar to drag.
- **Custom indices always reach back to their oldest stock.** The "Index starts" column is gone: each stock joins the day after it lists, the way NSE adds stocks, with the level carried on unbroken. Indices with a stock set to "With it" are rebuilt this way once.
## 0.2.8 (2026-11-08)

Clearer wording for when a custom index starts.

### Changed
- **Clearer wording for when an index starts.** On an index's board, the "Counts from" column is now "Index starts": **Without it** (the default) starts the index with the older stocks and adds a newer one the day after it lists, keeping their full history; **With it** makes the index wait until that stock has prices, so it's in every day of the index.

## 0.2.7 (2026-11-08)

A heatmap of the whole market, custom indices that reach back as far as
their oldest stocks, and splits that no longer read as crashes.

### New
- **Market overview**: a button beside the layout grid button (or `Alt M`) swaps the charts for a heatmap of the S&P 500, the NIFTY 500 or the 150 largest coins. Tiles are sized by market cap, grouped by sector and coloured by the change over 1D, 1W, 1M, 3M, YTD or 1Y. Hover a tile for its price, change and market cap, click a sector to zoom in, click a tile to open its chart, and press Esc to go back. Watchlists and the agent stay on the right.
- **The agent can use the market overview**: ask it to show a market, or which sectors and stocks led over a period.
- **Custom indices reach back as far as their oldest stocks.** A stock now joins an index the day after it lists, the way NSE adds stocks, with the level carried on unbroken, so one young stock no longer cuts ten years of history down to one. Indices you've made are rebuilt this way once.
- **Choose when each stock counts.** On an index's board, "Counts from" switches a stock between its listing and the index's start (the index then begins only once that stock has prices), and a tick box leaves a stock out altogether. The agent can do both.
- **See how much history each stock has.** A History column shows how far back each stock's prices go, and the index row shows the index's own.
- **Lakhs and crores, or millions and billions, per market**: Settings → General → Large numbers sets how market caps and volumes read for US stocks, Indian stocks and crypto. Indian stocks start in crores.

### Fixed
- **Splits and bonus issues no longer read as a crash.** Charts, custom indices, the screener and Seasonality kept prices saved from before a split, so a 2-for-1 split showed as a 50% fall in 1M and 3M returns. Saved prices are now checked against the source each time and downloaded again when the source has adjusted them. Prices a source hasn't adjusted yet are adjusted on the split's date, including Yahoo's hourly bars when a split and a bonus land on one day (an index holding Bajaj Finance broke in two on hourly charts). The S marker under the chart reads "Split or bonus" for Indian stocks. Saved prices are downloaded once more after updating.
- **Custom index P/E, EV/EBITDA, margins and growth are right for companies that report in another currency.** Yahoo gives Infosys's earnings in dollars and its market cap in rupees; they're now in one currency, so an index holding it no longer shows a negative or far-off P/E.
- **An index's P/E and other ratios count what the index holds.** Each company counts for the slice the index owns (its free float, or its share in an equal-weight index), as NSE works out its indices' P/E, and a one-stock index reads its stock's own P/E.
- **No index day lost or counted twice.** A stock that doesn't trade on a day (a suspension, or a gap in the data) counts at its last price instead of dropping the day, and new weights take over exactly where the old ones left off.
- **1M and 3M returns on the Indices board are calendar months,** as in the market overview.
- **Sector changes in the market overview add up.** A sector's change was its stocks' changes weighted by today's market caps, which overstated winners over longer periods; it's now how much the sector's total market cap moved.
- **New coins show up in search the day they list.** Exchange coin lists now refresh daily instead of weekly, and a search that finds no coin asks Binance about it right away.

## 0.2.6 (2026-11-05)

Move your Opentern to another computer, as a file or straight over your network.

### New
- **Export and import** in Settings: tick what to bring (watchlists, layouts, drawings, templates, favorites, alerts, custom indices, paper accounts, scripts, screener and Strategy Lab settings), then save one file you can email or copy across.
- **Send to another device**: a six-digit code connects two computers on the same network, with no account and no server, and everything sent is encrypted.
- **Merge or replace when importing**: pick what to bring in, keep what's already there or replace it. A backup is saved first, and importing that backup puts everything back. API keys and passwords never leave the device.
- **Windows and macOS permissions have a way back.** Windows Firewall and macOS's Local Network prompt only ask once. If one was turned down, the send page has a link to allow it (Windows asks for administrator permission).

### Security
- **Imported files are treated as untrusted, however they arrive.** Imported Python scripts never start by themselves, not even from a saved layout: press Run in the Script Editor and confirm first. Saved layouts, alerts and screens can't reach scripts outside the scripts folder.
- **Importing shows what a file really contains**, read from its contents: how many Python scripts, and where its alerts would send things. It can't change a mail or Telegram setup you already have, so your saved password never goes to another server.
- **Transfers stay on the local network.** Internet addresses are refused, a device pretending to be the sender gets only three tries per search, and a connection has 20 seconds to prove the code.

### Fixed
- **Luau scripts can no longer load files or raw bytecode.** `require` and `loadstring` were reachable and are gone.
- **Only web pages open from links.** A news item or other link that points at a file, a program or another app is now ignored.
- **Odd symbol names can't write outside their folders** when saving logos or snapshots.
- **Script names Windows can't save** no longer stop an import: the rest come in and the message lists which were left out.

## 0.2.5 (2026-11-02)

Alerts keep working with Opentern closed, stock charts show earnings and
extended hours, and the chart's clock picks any timezone.

### New

- **Choose where scripts and snapshots live.** Settings → General has a
  folder for each: change it, open it, or go back to the default. Scripts
  on the chart, the Script Editor and the agents follow the new scripts
  folder.
- **Pick the chart's timezone from the clock.** Click the time at the
  bottom right for Exchange, UTC, Local or any of 80 cities (search by
  name or offset). Chart settings → Symbol has the same list.
- **Alerts keep working when Opentern is closed.** Closing the window
  hands your active alerts to a small background process that watches
  them and sends them as usual (desktop, sound, webhook, Telegram,
  email); opening Opentern takes them back, with a note of any that fired
  meanwhile. Settings → General → Alerts turns it off, or on at login
  too.
- **Alerts on other symbols and indicators off the chart.** An indicator
  or script alert keeps working after you switch symbol or remove the
  indicator, and price alerts work for any symbol, not only ones in the
  watchlist.
- **Earnings on the chart.** Stocks show an E marker for each report:
  green when it beat the estimate, red when it missed, grey for the next
  one. Hover for reported and expected EPS and the surprise.
- **EXT: pre-market and after-hours bars** for US stocks on intraday
  charts, shaded as on TradingView (the EXT button in the bottom bar).

### Changed

- **Settings → General** gathers the folders, the theme and symbol logos
  (Appearance and Symbol logos were categories of their own).

### Fixed

- **Data providers settings fit a small window** instead of running off
  the right edge.

- **Solana's logo is Solana's again:** its purple-to-mint bars on black,
  instead of a teal and green disc.
- **Pasting a copied file into the agent panel works on Windows** (its
  `file:///C:/…` links were read as a computer name and ignored).

## 0.2.4 (2026-10-31)

Seasonality gets a chart of every year side by side, and the agent panel can
now work with Seasonality and custom indices.

### New

- **Seasonality chart.** A toggle at the top left of the Seasonality tab
  switches between the table and a chart with a line per year (the change
  since the year before ended), a dashed average and each year's latest
  change tagged on the right. Hover to see every year's change on that day.
- **An Average row in Seasonality**, above Rises and falls: each month's
  average return over the years shown.
- **The agent works with Seasonality and custom indices.** Claude and Codex
  can read a symbol's monthly returns, and list, read, make, edit,
  rebalance, compare, delete and show custom indices.
- **A refresh button for News.** It turns while headlines load.

### Fixed

- **Seasonality numbers no longer run into each other** when the side panel
  is open or a year's return is in the thousands of percent: columns fit
  their numbers, with fewer decimals when space is short (hover for the
  exact value).
- **News and Hotlists recover by themselves after a dropped connection.**
  They try again 15 seconds after a failure instead of waiting minutes or
  needing the chart reloaded.

## 0.2.3 (2026-10-30)

Build your own indices, see a symbol's seasonality, and choose which Claude
Code or Codex account the agent panel uses.

### New

- **Custom indices.** Make an index from any symbols in the new Indices tab
  (search, or add a whole watchlist). It's weighted by free-float market cap
  as NSE weights its indices, or by full market cap, or equally; starts at
  1000; and rebalances on 1 April and 1 October (or on demand) without the
  level jumping. Chart it like any symbol, with indicators and alerts.
- **An index board.** Each index shows its returns, P/E, EV/EBITDA, revenue
  growth, margins, RSI and distance from its 50- and 200-day averages, then
  every member's, as a colour-coded table or a treemap.
- **Compare indices.** Every index's numbers side by side, as a table or a
  map.
- **Seasonality.** A new bottom tab shows the chart symbol's return for
  every month of every year, with a slider to pick the years and a count of
  rises and falls per month.
- **Agent accounts.** With more than one Claude Code or Codex account on
  the computer, pick which one the agent panel uses from its menu. Each chat
  stays on the account it started with.

### Changed

- **Maximizing the bottom panel gives it the whole window** under the top
  bar, chart included.

### Fixed

- **The agent's message box stays in view** when a long message wraps; past
  eight lines it scrolls.
- **Strategy Lab column titles no longer overlap.**
- **On Windows, links open in the browser** (news links used to open the
  Documents folder).
- **Formulas accept tickers with "&"**, such as NSE:M&M.

## 0.2.2 (2026-10-28)

News covers Indian stocks and follows the coin you're viewing, the Calendar
is easier to read, and the watchlist's daily change for indices is right.

### Changed

- **News draws on many outlets at once.** Every symbol gets a search of the
  past week's news. Indian stocks and indices add the Economic Times and
  Mint. Crypto adds CoinDesk, Cointelegraph, Decrypt and The Block, keeping
  only the headlines that name the coin. Repeats are removed, the newest come
  first, and each headline shows its outlet.
- **A tidier Calendar.** Holidays show as date tiles with the weekday, how
  far off they are and a Closed or early-close tag. Dividends and splits are
  grouped by year, with amounts in the stock's currency (₹25.00, not
  25.0000).

### Fixed

- **The watchlist's daily change for NIFTY, SENSEX and BANKNIFTY matches the
  chart.** It was measured from the close two sessions back, so BANKNIFTY
  could show red on a day it rose.

## 0.2.1 (2026-10-28)

Crypto charts load again on networks that block Binance, and hotlists say
what period their change covers.

### Changed

- **Hotlists show what the change covers:** "Chg% 24h" for crypto (a rolling
  24 hours) and "Chg% today" for stocks (since the previous close).

### Fixed

- **Crypto charts and watchlist prices stay up to date on networks that
  block Binance** (such as Jio in India). Opentern now reads Binance's public
  market data from Binance's own mirror first and falls back to the main
  servers, so charts no longer sit on old cached bars with no prices in the
  watchlist. The order book and crypto hotlists use it too.
- **A blocked data service gives up sooner.** Live connections stop trying
  after 8 seconds instead of hanging for minutes before reconnecting.

## 0.2.0 (2026-10-27)

The agent panel's Claude and Codex can now use the whole app, the way you
would with clicks. Also: Windows shows Opentern's icon and symbol logos, and
a What's new card after each update.

### New

- **The agent can drive the app.** Beyond reading the chart and writing
  scripts, it can change the chart type, zoom to dates, split the window into
  several charts, compare symbols, change an indicator's inputs, draw (trend
  lines, boxes, Fibonacci, long/short positions, labels and more), run bar
  replay, manage watchlists, run the screener, change a strategy's settings,
  run the Strategy Lab (optimize, walk-forward, Monte Carlo, portfolio) and
  apply its results, paper trade, set alerts and open bottom-panel tabs.
- **Learn from real examples.** Ask the agent to teach you a pattern: it
  finds one in the chart's history (loading older bars if it has to), marks
  it, and steps through it in bar replay.
- **The agent can look at the chart.** It takes a picture of what you see to
  check its drawings or read a pattern.
- **What's new after updates.** The first launch of a new version shows what
  changed; Settings → About opens it again.
- **Labels on drawings.** Rectangles and lines can carry a short label.

### Fixed

- **Windows shows Opentern's icon** in Start, search, the taskbar and
  Settings → Apps (the program had none of its own).
- **Symbol logos show on Windows.** The bundled logos were read wrongly on
  Windows builds.

## 0.1.5 (2026-10-27)

A welcome for new installs, Opentern's own green themes, and an agent panel
that asks you to sign in before you type.

### New

- **A welcome on first launch.** Pick the markets you trade (crypto, US
  stocks, Indian stocks, forex, commodities) and each becomes a watchlist of
  its top seven. Then pick your first chart from cards with live prices and
  sparklines, and it opens into the app.
- **Sign in from the agent panel.** If Claude Code or Codex is installed but
  not signed in, the panel says so and signs you in through your browser,
  instead of failing after your first message.

### Changed

- **Tern Dark is the new dark theme**: Opentern's slate with the logo's green
  for accents and selection. It replaces Opentern Dark, and a saved Opentern
  Dark opens as Tern Dark.
- **Opentern Light is greener**: white and pale sage with the logo's deep
  green.
- **The agent panel shows the model it will use** (from Claude Code's or
  Codex's own settings) instead of "Default".
- **The agent's message box is quieter**: no suggested prompt, a softer
  cursor, and "What can I help you with?" until you type.
- **The website** takes the new colours.

### Fixed

- **Watchlist and chart prices agree.** Whichever price arrived last shows in
  both.
- **Dragging the bottom panel up no longer crushes the chart**; it stops
  where the chart still has room, and shrinks with the window.
- **Codex's model list loads on a new workspace** (it never did before a
  script was saved).
- **The website's logo is centred on phones.**

## 0.1.4 (2026-10-22)

Alt W adds the chart's symbol to your watchlist, updates show a progress bar,
and the agent panel finds Claude Code and Codex on Windows however they were
installed.

### New

- **Alt W adds the chart's symbol to the watchlist** that's open, at the end
  of its top section. Drag it from there to wherever you want it.

### Changed

- **Updates show a progress bar** with the percentage in Settings → About.
- **Deleting a watchlist takes one click.**
- **"Install Claude Code" and "Install Codex" link to their install pages**
  when the agent panel can't find them.

### Fixed

- **The agent panel works with npm installs on Windows.** Opentern runs the
  Claude Code or Codex program inside the npm package, and a native install
  wins wherever it is on the PATH.
- **The watchlist menu stays inside the watchlist panel**, and the indicator
  settings' Defaults menu no longer stretches across the window.

## 0.1.3 (2026-10-22)

Every drawing tool gets a keyboard shortcut, watchlists work like
TradingView's, and Hotlists cover Indian stocks.

### New

- **A shortcut for every drawing tool.** TradingView's (Alt T, H, V, C, F and
  Alt Shift R) plus Alt Shift and a letter for the rest, and Alt L, Alt P and
  Alt U for log, percent and auto scale. Settings → Keyboard shortcuts lists
  them all; the keyboard button beside the theme switch opens it.
- **Watchlists like TradingView's.** Sections that fold, rows you drag to
  reorder, a circle per list to switch, and naming a new list right away.
- **Indian stocks in Hotlists.** The NIFTY 50's gainers and losers.

### Changed

- **The update button shows its progress** as a ring that fills while it
  downloads, then a restart icon.
- **Dropdowns fit their choices** instead of cutting them short.
- **About** says what Opentern is.
- **A market analysis terminal.** Opentern now describes itself that way
  everywhere: it's for analysis and paper trading, and never places real orders.
- **One install line for Linux and macOS.** `install.sh` now installs the Mac app
  too.

### Fixed

- **Demo mode shows symbol logos** (the ones bundled in the app; it still never
  goes online).

## 0.1.2 (2026-10-21)

Opentern now runs on macOS and Windows, and the agent panel works with Codex
as well as Claude.

### New

- **macOS and Windows builds.** A universal app for Apple Silicon and Intel
  Macs, and an installer for x64 and ARM64 PCs. Linux gets ARM64 builds too.
- **Pick your agent.** The panel beside the chart works with Claude Code or
  OpenAI's Codex CLI, whichever you have installed. Switch between them from
  the top of the panel at any time; each keeps its own chats.
- **Starred indicator templates.** Star a template and it sits in the top bar,
  one click away.
- **License notices.** Every download includes the licenses of what Opentern
  is built from, and `opentern --licenses` prints them.

### Changed

- **A calmer interface.** Fewer captions and explanations, softer text boxes,
  focus rings and menus, and the drawing toolbar slides in and out.
- **Settings is a gear** at the right end of the top bar.

### Fixed

- **Symbol search scrolls** with the mouse wheel again.
- **Alt+V** in the agent panel pastes an image without also typing a "v".
- **Safer updates.** The libraries that unpack downloads and check secure
  connections are updated to fix known security issues.

## 0.1.1 (2026-10-21)

Strategy results now match TradingView, checked against a TradingView Strategy
Report on BINANCE:BTCUSDT 1D (2017 to 2026, 40 trades): net profit, max
drawdown, profit factor and every trade size are the same, to the cent.

### Fixed

- **Strategies act on closed bars only,** as on TradingView.
- **"% of equity" orders** leave room for the commission and round to the
  exchange's lot size.
- **Pine v6 margin:** entries the account can't pay for are skipped, and
  losing positions get margin calls.
- **Max drawdown** is measured from your highest closed-trade equity.

## 0.1.0 (2026-10-16)

The first release, for Linux x86-64: TradingView-style charts and drawings,
TradingView's built-in indicators, Pine Script®-compatible scripting (plus
Python, Luau, JavaScript and TypeScript), backtests with TradingView's Strategy
Report, a strategy lab, alerts, paper trading, a screener, and a Claude panel.
