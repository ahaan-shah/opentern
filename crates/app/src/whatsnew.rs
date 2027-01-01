//! "What's new" after an update: a card with the release's changes in a
//! few plain points, opened on the first launch of a new version. Settings
//! → About opens it again. Adapted from Magpie's (there it hangs off a
//! sidebar row; Opentern has no sidebar, so it opens by itself).
//!
//! Every release adds its notes to [`RELEASES`] (see docs/notes/release.md → Releasing).

use crate::festive::Festive;
use crate::i18n::{nt, tr, trf};
use crate::icons::ph;
use crate::theme::{self, Theme};
use egui::{Align2, CornerRadius, Rect, Sense, Ui, pos2, vec2};
use opentern_core::Store;
use opentern_core::update::is_newer;
use std::collections::HashMap;

/// One change, said simply.
pub struct Item {
    pub icon: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    /// A picture of the change, when words aren't enough: a PNG from
    /// `assets/whatsnew/`, about 2:1, via `include_bytes!`.
    pub image: Option<&'static [u8]>,
}

pub struct Notes {
    pub version: &'static str,
    pub items: &'static [Item],
}

/// Newest first. A small release gets up to 4 points, a big one more (the
/// card scrolls); biggest and most useful first. Everyday words: what
/// changed and why it helps, not how it works.
pub const RELEASES: &[Notes] = &[
    Notes {
        version: "0.4.2",
        items: &[
            Item {
                icon: ph::TABLE,
                title: nt!("CSV files as tables"),
                body: nt!(
                    "Open one in the Editor to type in its cells, sort and filter, and copy to and from Excel or Sheets. What you don't change stays exactly as it was."
                ),
                image: None,
            },
            Item {
                icon: ph::REWIND,
                title: nt!("Replay all your charts together"),
                body: nt!(
                    "Step or play one and the others go along, each on its own interval and symbol. Nothing from later shows on any of them."
                ),
                image: None,
            },
            Item {
                icon: ph::BELL,
                title: nt!("Alerts with several conditions"),
                body: nt!(
                    "Click Add condition for up to four, on prices, indicators and your scripts. The alert goes off when all of them are true."
                ),
                image: None,
            },
            Item {
                icon: ph::CALENDAR_BLANK,
                title: nt!("Test a strategy over any dates"),
                body: nt!(
                    "Pick 3 months, 5 years or two days of your own at the top of the Strategy Report. Trades and every number count only those dates."
                ),
                image: None,
            },
            Item {
                icon: ph::COPY,
                title: nt!("Copy and paste drawings"),
                body: nt!(
                    "Ctrl+C and Ctrl+V take them to any chart. Right-click a drawing for the rest, like its order, its visibility or an alert on a line."
                ),
                image: None,
            },
            Item {
                icon: ph::BOOKMARK_SIMPLE,
                title: nt!("Presets for your inputs"),
                body: nt!(
                    "Save an indicator's or strategy's inputs under a name, with Defaults in its settings. Then it's one click on any chart."
                ),
                image: None,
            },
            Item {
                icon: ph::CLOCK_COUNTER_CLOCKWISE,
                title: nt!("Past versions of your files"),
                body: nt!(
                    "The Editor keeps the last 10 of each, whether you or an agent changed it. Right-click a file to see what's different and bring one back."
                ),
                image: None,
            },
            Item {
                icon: ph::PALETTE,
                title: nt!("Your own colours for extended hours"),
                body: nt!(
                    "Pick them for pre-market, after hours and overnight in Chart settings, under Canvas. The top of the chart says which one is on."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.4.1",
        items: &[
            Item {
                icon: ph::FUNNEL,
                title: nt!("A live Screener"),
                body: nt!(
                    "Click Not live beside Run and it follows prices on its own. Run it on hotlists too, like today's top gainers."
                ),
                image: None,
            },
            Item {
                icon: ph::LAYOUT,
                title: nt!("One layout, many workspaces"),
                body: nt!(
                    "Open the same layout in as many workspaces as you like, each on its own symbols. Indicators and drawings stay the same in all of them."
                ),
                image: None,
            },
            Item {
                icon: ph::CALENDAR_BLANK,
                title: nt!("Jump to any date"),
                body: nt!(
                    "Click the calendar after the date ranges, or press Alt+G. Replay can start from a date too, and step back a candle."
                ),
                image: None,
            },
            Item {
                icon: ph::MOON,
                title: nt!("Quiet and Snooze for alerts"),
                body: nt!(
                    "Quiet turns off the sound but still tells you everywhere else. Snooze pauses one alert, or all of them."
                ),
                image: None,
            },
            Item {
                icon: ph::CLOCK,
                title: nt!("Your own intervals stay"),
                body: nt!(
                    "Type 6h or 3M on the chart and it keeps a place in the intervals menu, with a star for the top bar."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.4.0",
        items: &[
            Item {
                icon: ph::SQUARES_FOUR,
                title: nt!("Desks: build your own Opentern"),
                body: nt!(
                    "Put the chart, the Editor, the agent and any other panel together your way. Click the desk's name at the top left."
                ),
                image: None,
            },
            Item {
                icon: ph::APP_WINDOW,
                title: nt!("Move anything, anywhere"),
                body: nt!(
                    "Drag a panel by its tab, resize the gaps, fold what you don't need, or open a whole desk on another monitor."
                ),
                image: None,
            },
            Item {
                icon: ph::CURSOR_CLICK,
                title: nt!("Agents that know your desks"),
                body: nt!(
                    "They can build and change desks for you, or finish a job in the background while you carry on."
                ),
                image: None,
            },
            Item {
                icon: ph::MOON,
                title: nt!("Overnight prices for US stocks"),
                body: nt!(
                    "See what a stock does between 8 PM and 4 AM New York time: on its chart, in the Overview and in your alerts."
                ),
                image: None,
            },
            Item {
                icon: ph::FUNNEL,
                title: nt!("Screen a whole index"),
                body: nt!(
                    "Run the Screener on one of your indices and on every stock in it, with your own scripts too. Each row has a small chart now."
                ),
                image: None,
            },
            Item {
                icon: ph::CHART_LINE_UP,
                title: nt!("Charts come to you"),
                body: nt!("Click a heatmap tile, an alert or a trade and its chart opens, even on a desk without one."),
                image: None,
            },
            Item {
                icon: ph::CLIPBOARD_TEXT,
                title: nt!("Paste a watchlist"),
                body: nt!(
                    "Copy tickers from a spreadsheet, your broker or a chat, then pick Import and Paste in the list's menu."
                ),
                image: None,
            },
            Item {
                icon: ph::PALETTE,
                title: nt!("Nicer to look at"),
                body: nt!(
                    "Clearer heatmaps, softer tooltips, themes that fade into each other, and an icon for each of your indices."
                ),
                image: None,
            },
            Item {
                icon: ph::LIGHTNING,
                title: nt!("Prices you can count on"),
                body: nt!(
                    "Indices show one live value everywhere, prices no longer go stale, and big CSV files open much faster."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.30",
        items: &[
            Item {
                icon: ph::CURSOR_CLICK,
                title: nt!("Agents can do more"),
                body: nt!(
                    "They can change settings, sync your charts, lock drawings and save pictures, and a glowing dot shows where they're working."
                ),
                image: None,
            },
            Item {
                icon: ph::TERMINAL_WINDOW,
                title: nt!("Slash commands and modes"),
                body: nt!(
                    "Type / in the agent panel for the agent's own commands, and pick how much each agent may do without asking."
                ),
                image: None,
            },
            Item {
                icon: ph::MAGNIFYING_GLASS,
                title: nt!("Symbol search that keeps up"),
                body: nt!(
                    "Type a ticker and press Enter to open exactly that one, at once. Delisted Binance pairs can be found too."
                ),
                image: None,
            },
            Item {
                icon: ph::FIRE,
                title: nt!("Hotlists from every crypto exchange"),
                body: nt!(
                    "The movers come from Binance, Bybit, OKX, Coinbase and Bitfinex, without coins that stopped trading."
                ),
                image: None,
            },
            Item {
                icon: ph::LINE_SEGMENTS,
                title: nt!("Dashed and dotted lines"),
                body: nt!("Give each indicator line its own style, next to its colour and width in the Style tab."),
                image: None,
            },
            Item {
                icon: ph::PAPER_PLANE_TILT,
                title: nt!("Clearer Telegram alerts"),
                body: nt!(
                    "A headline says what happened, with the price and today's change below. New alerts remember how you like to be told."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.29",
        items: &[
            Item {
                icon: ph::CHART_BAR,
                title: nt!("Footprint charts"),
                body: nt!(
                    "See what was bought and sold at each price inside every crypto candle. Pick Footprint in the bars style menu."
                ),
                image: None,
            },
            Item {
                icon: ph::ROWS,
                title: nt!("Truer volume profiles"),
                body: nt!(
                    "They're built from the smaller bars inside each candle, so the volume sits at the prices where it traded."
                ),
                image: None,
            },
            Item {
                icon: ph::CODE,
                title: nt!("Clearer Pine errors"),
                body: nt!(
                    "Common slips say what's wrong and how to fix it, on the right line, and misspelt names get a suggestion."
                ),
                image: None,
            },
            Item {
                icon: ph::SLIDERS_HORIZONTAL,
                title: nt!("Pivot points your way"),
                body: nt!(
                    "Each level has its own switch and colour, periods go up to 10 years, and the next session's levels show once the market closes."
                ),
                image: None,
            },
            Item {
                icon: ph::CALENDAR_BLANK,
                title: nt!("Seasonality on the chart"),
                body: nt!(
                    "A table of each month's change by year, and a box showing where an average month would end."
                ),
                image: None,
            },
            Item {
                icon: ph::SCALES,
                title: nt!("Backtests closer to a broker's"),
                body: nt!(
                    "Strategies that reverse at full size really reverse, and a margin call sells just enough to cover."
                ),
                image: None,
            },
            Item {
                icon: ph::PUSH_PIN,
                title: nt!("Handier Editor"),
                body: nt!("Pin files to the top, drag tabs into order, and open the file you closed last again."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.28",
        items: &[
            Item {
                icon: ph::NOTE_PENCIL,
                title: nt!("Notes in the Editor"),
                body: nt!(
                    "Markdown notes look finished as you type, with tables, task lists and images you can paste and resize. Text and CSV files open there too."
                ),
                image: None,
            },
            Item {
                icon: ph::FLOPPY_DISK,
                title: nt!("Your work is kept"),
                body: nt!(
                    "Undo, redo and save buttons, files that can save themselves, and a question before a file or Opentern closes with unsaved changes."
                ),
                image: None,
            },
            Item {
                icon: ph::SLIDERS_HORIZONTAL,
                title: nt!("The agent does more"),
                body: nt!(
                    "It sets everything in an indicator's settings, reads bars and values of any symbol, writes them to CSV files and sets alerts for you."
                ),
                image: None,
            },
            Item {
                icon: ph::FOLDERS,
                title: nt!("Arrange your files"),
                body: nt!("Drag files and folders in the Editor to order them or move them into folders."),
                image: None,
            },
            Item {
                icon: ph::LIGHTNING,
                title: nt!("Cumulative Volume Delta loads faster"),
                body: nt!("Its newest candles show in about a second, and it can be drawn as a line."),
                image: None,
            },
            Item {
                icon: ph::CHAT_TEXT,
                title: nt!("Change a queued message"),
                body: nt!(
                    "While the agent works, Up takes your queued message back to edit. Ctrl Enter sends it at once."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.27",
        items: &[
            Item {
                icon: ph::MAGNIFYING_GLASS,
                title: nt!("Find and replace in the Script Editor"),
                body: nt!(
                    "Find, replace, go to a line and comment lines from the keyboard. Page Up and Page Down work too. The keys are in Settings → Keyboard shortcuts."
                ),
                image: None,
            },
            Item {
                icon: ph::SMILEY,
                title: nt!("Emoji in full colour"),
                body: nt!("Every emoji now shows properly on charts, in scripts, in chats and in names."),
                image: None,
            },
            Item {
                icon: ph::ROBOT,
                title: nt!("Agents are easier to find"),
                body: nt!(
                    "The OpenCode or ChatGPT desktop app is enough: Opentern uses the tool inside it. Installs from npm, Bun, Homebrew and others are found too."
                ),
                image: None,
            },
            Item {
                icon: ph::CODE,
                title: nt!("More Pine scripts run"),
                body: nt!("More libraries load, and styled letters show in tables and labels."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.26",
        items: &[
            Item {
                icon: ph::ROBOT,
                title: nt!("The agent does more for you"),
                body: nt!(
                    "Ask it to compare sectors in the market overview, save templates and layouts, set any kind of alert, read the news or recolour your charts."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROW_COUNTER_CLOCKWISE,
                title: nt!("Undo what the agent did"),
                body: nt!(
                    "Say \"put that back\" and it takes back its last change. If you've changed the same thing since, it asks first."
                ),
                image: None,
            },
            Item {
                icon: ph::BOOKS,
                title: nt!("More Pine libraries"),
                body: nt!(
                    "Add your own libraries by version. jdehorty's KernelFunctions and MLExtensions come built in, so scripts like Lorentzian Classification run."
                ),
                image: None,
            },
            Item {
                icon: ph::FILE_PLUS,
                title: nt!("New script, by kind"),
                body: nt!("Pick Indicator, Strategy or Library, then the language."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.25",
        items: &[
            Item {
                icon: ph::CURSOR_CLICK,
                title: nt!("Watch the agent work"),
                body: nt!(
                    "Its cursor draws on your chart, runs the Screener and Strategy Lab, and types scripts into the editor. Turn it off in Settings → General."
                ),
                image: None,
            },
            Item {
                icon: ph::BOOKS,
                title: nt!("TradingView's Pine libraries"),
                body: nt!(
                    "Fifteen official libraries work with import, older versions too, and many more published scripts run."
                ),
                image: None,
            },
            Item {
                icon: ph::CHART_BAR,
                title: nt!("Volume delta and ratings"),
                body: nt!(
                    "Cumulative Volume Delta and Technical Ratings are in Indicators, worked out with TradingView's own code."
                ),
                image: None,
            },
            Item {
                icon: ph::ROBOT,
                title: nt!("OpenCode, and a page for your agents"),
                body: nt!(
                    "Chat with OpenCode beside the chart, local models included. Add and manage agents in Settings → Agents."
                ),
                image: None,
            },
            Item {
                icon: ph::DATABASE,
                title: nt!("Pick where prices come from"),
                body: nt!("Choose a source for US stocks, Indian stocks and forex in Settings → Data providers."),
                image: None,
            },
            Item {
                icon: ph::DOWNLOAD_SIMPLE,
                title: nt!("Watchlists from a file"),
                body: nt!("Import a TradingView export, a CSV or a plain list of tickers."),
                image: None,
            },
            Item {
                icon: ph::FUNNEL,
                title: nt!("Screener templates"),
                body: nt!("Save a screen and run it again in one click, or turn its matches into a watchlist."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.24",
        items: &[
            Item {
                icon: ph::CHART_BAR,
                title: nt!("Forex candles fixed"),
                body: nt!(
                    "Daily currency candles have their bodies back, and 4-hour candles start at 5pm New York every day, Mondays too."
                ),
                image: None,
            },
            Item {
                icon: ph::SQUARES_FOUR,
                title: nt!("Growing a grid copies your chart"),
                body: nt!(
                    "With new charts set to copy, a bigger layout copies the active chart instead of bringing back old empty cells."
                ),
                image: None,
            },
            Item {
                icon: ph::TEXT_T,
                title: nt!("Icons and text line up"),
                body: nt!("Icons sit level with the words beside them, in every language."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.23",
        items: &[
            Item {
                icon: ph::BELL_RINGING,
                title: nt!("Alerts on any interval"),
                body: nt!(
                    "An indicator's or a script's alert picks its intervals in the alert dialog, one or several, instead of taking the chart's."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROW_SQUARE_OUT,
                title: nt!("What fired opens its chart"),
                body: nt!(
                    "Click an alert's card or its line in the history, and its chart opens in a new workspace, so the charts you're working on stay as they are."
                ),
                image: None,
            },
            Item {
                icon: ph::SQUARES_FOUR,
                title: nt!("A smaller grid keeps its charts"),
                body: nt!(
                    "Shrinking the layout hides the extra charts instead of losing them, and growing it brings them back. New charts start as a copy of the active one or blank, as you choose."
                ),
                image: None,
            },
            Item {
                icon: ph::KEYBOARD,
                title: nt!("Arrow keys in lists and menus"),
                body: nt!(
                    "Walk the watchlist, the screener and every menu with ↑ ↓, open a symbol with Enter, and take one off the watchlist with Delete."
                ),
                image: None,
            },
            Item {
                icon: ph::CORNERS_OUT,
                title: nt!("Quicker chart controls"),
                body: nt!(
                    "Each chart has a maximize button in its corner, and clicking its interval in the top left changes it."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.22",
        items: &[
            Item {
                icon: ph::BROWSERS,
                title: nt!("A layout for each workspace"),
                body: nt!(
                    "Workspaces work like a browser's tabs: each has its own layout, with its own drawings. A new one starts blank, and autosave can be turned off in the layout menu."
                ),
                image: None,
            },
            Item {
                icon: ph::FOLDER_SIMPLE,
                title: nt!("Groups of drawings"),
                body: nt!(
                    "Select several drawings and group them from their bar or the Object tree, then show, hide, lock or remove them at once. The eye button also brings a drawing to the front or sends it back."
                ),
                image: None,
            },
            Item {
                icon: ph::CROSSHAIR,
                title: nt!("Shortcuts draw at the pointer"),
                body: nt!(
                    "Alt H, Alt V and the other one-point tools draw where the pointer is. With the magnet on, the crosshair jumps to the open, high, low or close."
                ),
                image: None,
            },
            Item {
                icon: ph::CALENDAR,
                title: nt!("Monthly charts everywhere"),
                body: nt!(
                    "Coinbase, Kraken, Bitfinex, Gemini, OANDA and custom indices now have monthly charts, built from their daily bars."
                ),
                image: None,
            },
            Item {
                icon: ph::LIST_PLUS,
                title: nt!("Add to a watchlist section"),
                body: nt!("Click the + on a section's header to add a symbol straight into it."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.21",
        items: &[
            Item {
                icon: ph::CHART_BAR,
                title: nt!("Open interest"),
                body: nt!(
                    "Every perpetual on Binance, Bybit, OKX and Hyperliquid has an open interest ticker, as on TradingView. Search for \"BTC OI\", or add the Open Interest indicator."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROWS_DOWN_UP,
                title: nt!("Invert scale"),
                body: nt!("Turn the price scale upside down from its right-click menu, or with Alt I."),
                image: None,
            },
            Item {
                icon: ph::MAGNET,
                title: nt!("Shift and Ctrl while drawing"),
                body: nt!(
                    "Hold Shift for straight lines, and Ctrl (Cmd on a Mac) to flip the magnet for a moment. Change both in Settings → Keyboard shortcuts."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROW_CIRCLE_UP,
                title: nt!("Update checks while it's open"),
                body: nt!("Opentern now looks for a new release every 6 hours, not only when it starts."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.20",
        items: &[
            Item {
                icon: ph::CLOCK,
                title: nt!("Trading sessions"),
                body: nt!(
                    "The Calendar shows a 24-hour clock of the forex sessions and your markets, with how long each has left. Tick Show in the status bar to see the open ones beside the clock."
                ),
                image: None,
            },
            Item {
                icon: ph::STACK,
                title: nt!("Move an indicator to another pane"),
                body: nt!("An indicator's ⋯ menu has Move to: the pane above or below, a new pane, or the main chart."),
                image: None,
            },
            Item {
                icon: ph::LIGHTNING,
                title: nt!("Smoother symbol switching"),
                body: nt!(
                    "Switching symbols no longer reconnects your whole watchlist, so exchanges don't block you and prices keep streaming."
                ),
                image: None,
            },
            Item {
                icon: ph::CURRENCY_BTC,
                title: nt!("Bitfinex and Gemini"),
                body: nt!("Two more crypto exchanges, free and live: charts, watchlist prices, alerts and order flow."),
                image: None,
            },
            Item {
                icon: ph::CLOUD_ARROW_UP,
                title: nt!("Routine backups"),
                body: nt!(
                    "Settings → Export and import → Backup saves everything to a folder daily, weekly or monthly. Pick one that syncs online."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROWS_LEFT_RIGHT,
                title: nt!("Reorder your watchlists"),
                body: nt!("Drag a list's tab to a new place, or right-click it and pick Move left or Move right."),
                image: None,
            },
            Item {
                icon: ph::EYE_SLASH,
                title: nt!("Hide a strategy's lines"),
                body: nt!(
                    "Strategy settings → Style can turn off the trade links and the position's average price line."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.19",
        items: &[
            Item {
                icon: ph::BROWSERS,
                title: nt!("Our own title bar"),
                body: nt!(
                    "On Windows and Linux, the workspace tabs sit where the system's title bar was, with minimize, maximize and close at their right."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROW_SQUARE_OUT,
                title: nt!("Open a symbol in a new workspace"),
                body: nt!(
                    "Right-click a watchlist row and pick Open in new workspace, or drag the row onto the workspace tabs."
                ),
                image: None,
            },
            Item {
                icon: ph::PENCIL_SIMPLE_LINE,
                title: nt!("Two years of empty chart ahead"),
                body: nt!(
                    "Scroll past the latest candle to draw in about two years of empty space, with its dates on the time axis."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROWS_OUT_LINE_VERTICAL,
                title: nt!("Chart margins"),
                body: nt!(
                    "Chart settings → Canvas sets the space above and below the prices, and the empty bars after the latest candle."
                ),
                image: None,
            },
            Item {
                icon: ph::CHART_BAR,
                title: nt!("Turnover on the Volume indicator"),
                body: nt!(
                    "Turn on Show turnover in its settings to see how much money traded, not just how many shares or coins."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROWS_DOWN_UP,
                title: nt!("Red up, green down"),
                body: nt!(
                    "Settings → Chart → Up/down colours flips them across the app, as many Asian markets show them."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.18",
        items: &[
            Item {
                icon: ph::BELL_RINGING,
                title: nt!("Alert sounds of their own"),
                body: nt!(
                    "Pick a tone, how many times it plays and how loud in Settings → Notifications. It works even with notifications off, and closing the alert's card stops it."
                ),
                image: None,
            },
            Item {
                icon: ph::DEVICES,
                title: nt!("Send to a nearby device"),
                body: nt!(
                    "Settings → Export and import shows the Opentern apps near you. Pair once, then click one to send your workspace, no code needed."
                ),
                image: None,
            },
            Item {
                icon: ph::FUNNEL,
                title: nt!("Filters in symbol search"),
                body: nt!(
                    "Pick exchanges, and Spot or Perpetual for coins, beside the tabs. Search remembers them for next time."
                ),
                image: None,
            },
            Item {
                icon: ph::MAGNIFYING_GLASS_PLUS,
                title: nt!("Bar magnifier for strategies"),
                body: nt!(
                    "Turn on Bar magnifier in a strategy's Properties and its stops and limits fill along the smaller bars inside each bar, as on TradingView."
                ),
                image: None,
            },
            Item {
                icon: ph::WARNING_CIRCLE,
                title: nt!("Why an alert didn't arrive"),
                body: nt!(
                    "When a webhook, Telegram message or email doesn't go through, the alert's row says why until it works again."
                ),
                image: None,
            },
            Item {
                icon: ph::CHECK_CIRCLE,
                title: nt!("Closer to TradingView"),
                body: nt!(
                    "Pine functions in loops, one-cancels-the-other orders and Heikin Ashi fills match TradingView, and alerts no longer fire on a late price."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.17",
        items: &[
            Item {
                icon: ph::PERCENT,
                title: nt!("Alerts on moves and watchlists"),
                body: nt!(
                    "Get an alert when a price moves by a percentage within a few bars, or set one alert on every symbol in a watchlist. Pick Change in % or Every symbol in."
                ),
                image: None,
            },
            Item {
                icon: ph::BROWSERS,
                title: nt!("Charts in their own windows"),
                body: nt!(
                    "Right-click a chart and pick Open in new window to put it on another monitor. It's saved with the layout."
                ),
                image: None,
            },
            Item {
                icon: ph::BUG,
                title: nt!("A debugger for Pine"),
                body: nt!(
                    "The bug button beside Run steps your script through the bars and shows every variable's value on each one."
                ),
                image: None,
            },
            Item {
                icon: ph::MAGIC_WAND,
                title: nt!("Completions in the Script Editor"),
                body: nt!(
                    "As you type, a list shows the language's built-ins and your script's own names. Enter or Tab takes one."
                ),
                image: None,
            },
            Item {
                icon: crate::widgets::FLAG_ICON,
                title: nt!("Flags in watchlists"),
                body: nt!(
                    "Click a row's left edge to flag a symbol in one of seven colours. Each colour is a list of its own."
                ),
                image: None,
            },
            Item {
                icon: ph::EYE,
                title: nt!("Drawings on the intervals you pick"),
                body: nt!(
                    "The eye in a drawing's toolbar shows it only on some intervals, so a zone drawn on 4h stays off the 15-minute chart."
                ),
                image: None,
            },
            Item {
                icon: ph::GAUGE,
                title: nt!("Smoother and lighter"),
                body: nt!(
                    "Long histories, lists and chats no longer stutter, streaming prices cost less, and alerts fire on time while the window is minimized."
                ),
                image: None,
            },
            Item {
                icon: ph::PLUGS,
                title: nt!("Your broker's symbols in search"),
                body: nt!(
                    "With an OANDA key, every instrument your account trades is in search. IBKR finds stocks outside the US too, and Settings → Data providers says when a key doesn't work."
                ),
                image: None,
            },
            Item {
                icon: ph::POWER,
                title: nt!("Open at startup"),
                body: nt!("Opentern can open when your computer starts: Settings → General → Startup."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.16",
        items: &[
            Item {
                icon: ph::CHART_PIE_SLICE,
                title: nt!("Charts for markets and indices"),
                body: nt!(
                    "The market overview and the Indices tab get charts: performance, leaders and laggards, rotation, correlation, valuation and more. Pick one beside the heatmap."
                ),
                image: None,
            },
            Item {
                icon: ph::CALENDAR_DOTS,
                title: nt!("An economic calendar"),
                body: nt!(
                    "The Calendar lists rate decisions, inflation, jobs and GDP releases beside market holidays, with a countdown to the next one. Pick your markets at its top right."
                ),
                image: None,
            },
            Item {
                icon: ph::GLOBE,
                title: nt!("Proxy support"),
                body: nt!(
                    "On a network that blocks market data, add a proxy in Settings → Data providers, or Opentern uses your computer's. A red notice shows if it stops answering."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROWS_DOWN_UP,
                title: nt!("Trade marks as on TradingView"),
                body: nt!(
                    "Strategy entries are blue or red and exits magenta, with the order's name and quantity under each. Choose what shows in the strategy's Properties."
                ),
                image: None,
            },
            Item {
                icon: ph::SHAPES,
                title: nt!("Elliott and XABCD patterns"),
                body: nt!(
                    "Elliott corrections and triangles, and the XABCD harmonic pattern with its leg ratios, are in the Patterns tools."
                ),
                image: None,
            },
            Item {
                icon: ph::IMAGE_SQUARE,
                title: nt!("More logos"),
                body: nt!("About 150 more coins and tokenized stocks show their logo instead of a letter."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.15",
        items: &[
            Item {
                icon: ph::CHART_LINE_UP,
                title: nt!("US index futures"),
                body: nt!(
                    "E-mini S&P 500, Nasdaq-100, Dow and Russell 2000 futures are in search under Futures. Type ES, NQ, YM or RTY. Each wears its index's badge."
                ),
                image: None,
            },
            Item {
                icon: ph::CALENDAR_CHECK,
                title: nt!("No false gaps after splits"),
                body: nt!(
                    "Some stocks showed a sudden drop or jump on 1 January where Yahoo had only partly adjusted for a split or bonus. Those charts are smooth again."
                ),
                image: None,
            },
            Item {
                icon: ph::TEXT_T,
                title: nt!("Templates that keep the text"),
                body: nt!("When you save a drawing template, tick Keep text and applying it puts the text back too."),
                image: None,
            },
            Item {
                icon: ph::CHART_BAR,
                title: nt!("Cleaner candles"),
                body: nt!("Wicks stop at the edge of the candle's body instead of running through it."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.14",
        items: &[
            Item {
                icon: ph::STAR,
                title: nt!("Favourite bars styles"),
                body: nt!(
                    "Star Candles, Line or any style in the Bars style menu and it sits in the top bar, one click away. Intervals and styles now work the same way: stars on every row, and the menu stays open while you pick."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROWS_IN_LINE_HORIZONTAL,
                title: nt!("A top bar that fits"),
                body: nt!(
                    "In a narrow window, starred buttons step out first, then the other tools, so the ticker and interval always stay in reach."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.13",
        items: &[
            Item {
                icon: ph::SLIDERS_HORIZONTAL,
                title: nt!("Pine inputs as on TradingView"),
                body: nt!(
                    "Inputs share rows, show help and grey out until another turns them on. Time inputs have a calendar, and a script's time and price points can be placed and dragged right on the chart."
                ),
                image: None,
            },
            Item {
                icon: ph::ALARM,
                title: nt!("Price alerts on the price scale"),
                body: nt!(
                    "Every price alert shows as a tag on the scale: click it to edit, drag it to move, Ctrl+Z if it moved by accident. The Alerts panel lists alerts by their message."
                ),
                image: None,
            },
            Item {
                icon: ph::CROSSHAIR,
                title: nt!("Exact prices and dates for drawings"),
                body: nt!(
                    "Type a horizontal line's price in its toolbar, or any drawing's points under Coordinates, with a calendar for the date."
                ),
                image: None,
            },
            Item {
                icon: ph::ARROWS_OUT_LINE_VERTICAL,
                title: nt!("Scale the price chart only"),
                body: nt!(
                    "Right-click the price scale to fit it to the candles, so an indicator drawn far from the price no longer squashes them."
                ),
                image: None,
            },
            Item {
                icon: ph::CALCULATOR,
                title: nt!("Tidier positions"),
                body: nt!(
                    "A Long or Short position shows its size box while it's selected or under the pointer, or all the time with Always show stats."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.12",
        items: &[
            Item {
                icon: ph::COLUMNS,
                title: nt!("Several indicators in the screener"),
                body: nt!(
                    "The + beside the indicator adds another, up to 15, each its own column with its own settings. Search the list, and hide the columns you don't need."
                ),
                image: None,
            },
            Item {
                icon: ph::FUNNEL,
                title: nt!("Crossed above and crossed below"),
                body: nt!(
                    "Screen for tickers whose RSI just crossed 60, not ones already above it. Works on any column, against a number or another column, within the last few bars."
                ),
                image: None,
            },
            Item {
                icon: ph::CHART_LINE_UP,
                title: nt!("Faster stock prices"),
                body: nt!(
                    "Stocks, indices and forex on your charts update every 10 seconds while their market is open, and 1-minute charts now move with every update."
                ),
                image: None,
            },
            Item {
                icon: ph::CLOCK,
                title: nt!("Quieter when markets are shut"),
                body: nt!(
                    "Prices are asked for every 5 minutes while a market is closed, and Opentern backs off when Yahoo limits requests."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.11",
        items: &[
            Item {
                icon: ph::ROBOT,
                title: nt!("Antigravity in the agent panel"),
                body: nt!(
                    "Use Google's Antigravity CLI beside Claude and Codex. It runs your own agy with your own sign-in, sees the chart and uses the same tools."
                ),
                image: None,
            },
            Item {
                icon: ph::PENCIL_SIMPLE_LINE,
                title: nt!("Nine more drawing tools"),
                body: nt!(
                    "Regression trend, Head and shoulders, ABCD, Elliott wave, Fib time zone, Flat top/bottom, Highlighter, Callout and Price label."
                ),
                image: None,
            },
            Item {
                icon: ph::GIT_FORK,
                title: nt!("Pitchforks and line stats"),
                body: nt!(
                    "Pitchforks come in Schiff and Modified Schiff with shaded levels, and lines can show their change, bars and angle."
                ),
                image: None,
            },
            Item {
                icon: ph::GRADIENT,
                title: nt!("Pine plots as on TradingView"),
                body: nt!(
                    "Gradient fills, stacked backgrounds and bar colours, and plots that follow their own format and display."
                ),
                image: None,
            },
            Item {
                icon: ph::ROWS,
                title: nt!("Hidden indicators fold away"),
                body: nt!("Hide every indicator in a pane and it shrinks to its legend, so the chart gets the room."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.10",
        items: &[
            Item {
                icon: ph::CHART_BAR_HORIZONTAL,
                title: nt!("Order flow"),
                body: nt!(
                    "A live order book in three tabs: Book, Delta and DOM. Turn on Trade to click a price and place a paper order."
                ),
                image: None,
            },
            Item {
                icon: ph::MOON,
                title: nt!("Themes in pairs"),
                body: nt!(
                    "Every dark theme has a light partner, and the moon and sun button switches between them. Charts take the theme's colours."
                ),
                image: None,
            },
            Item {
                icon: ph::GLOBE,
                title: nt!("Brazilian stocks"),
                body: nt!("Stocks, FIIs and ETFs from B3, 15 minutes late. Search for a ticker like PETR4."),
                image: None,
            },
            Item {
                icon: ph::LIGHTNING,
                title: nt!("Strategies on live bars"),
                body: nt!(
                    "An order a strategy places while a bar is still forming now waits and fills, as on TradingView."
                ),
                image: None,
            },
            Item {
                icon: ph::CALCULATOR,
                title: nt!("Type a position's prices"),
                body: nt!(
                    "The calculator on a Long or Short position opens Entry, Take profit and Stop loss to type in."
                ),
                image: None,
            },
            Item {
                icon: ph::ROBOT,
                title: nt!("The agent knows more"),
                body: nt!("It can look up market holidays, dividends, splits and earnings, and read the order book."),
                image: None,
            },
            Item {
                icon: ph::CLOCK,
                title: nt!("Extended hours"),
                body: nt!(
                    "Turn pre-market and after hours on in Chart settings. They now also come from Interactive Brokers and Alpaca."
                ),
                image: None,
            },
            Item {
                icon: ph::PENCIL_SIMPLE,
                title: nt!("The pencil is back"),
                body: nt!("Stay in drawing mode, under the magnet, keeps a drawing tool picked after each drawing."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.9",
        items: &[
            Item {
                icon: ph::BROWSERS,
                title: nt!("Workspaces"),
                body: nt!(
                    "Numbered tabs above the top bar, each its own set of charts. Only the one you're on loads, so you can keep many. Alt+1 to 9 switches between them."
                ),
                image: None,
            },
            Item {
                icon: ph::TEXT_T,
                title: nt!("Text on lines and boxes"),
                body: nt!(
                    "Give a trend line, a line or a rectangle text from the T on its bar. Drag a text's handles to size or turn it."
                ),
                image: None,
            },
            Item {
                icon: ph::BELL,
                title: nt!("Alert lines"),
                body: nt!(
                    "See your price alerts as lines on the chart and drag one to move its alert. Turn them on in Chart settings → Scales and lines."
                ),
                image: None,
            },
            Item {
                icon: ph::LIGHTNING,
                title: nt!("Heavy scripts don't freeze the app"),
                body: nt!(
                    "Scripts work through their history in the background, so prices and the rest of the app keep moving."
                ),
                image: None,
            },
            Item {
                icon: ph::LAYOUT,
                title: nt!("Resize and maximize charts"),
                body: nt!("Drag the edge between charts to resize them, and press Alt+Enter to show one chart alone."),
                image: None,
            },
            Item {
                icon: ph::CALCULATOR,
                title: nt!("Position size"),
                body: nt!(
                    "The calculator on a Long or Short position's bar works out how much to trade for the risk you choose."
                ),
                image: None,
            },
            Item {
                icon: ph::SELECTION_PLUS,
                title: nt!("Several drawings at once"),
                body: nt!(
                    "Ctrl+click drawings, or Ctrl+drag a box around them, to move, recolour or delete them together."
                ),
                image: None,
            },
            Item {
                icon: ph::PAINT_BRUSH,
                title: nt!("Drawing settings"),
                body: nt!("Settings → Drawings sets how new drawings look. Right-click the chart for a quick menu."),
                image: None,
            },
            Item {
                icon: ph::CHART_LINE_UP,
                title: nt!("The equity chart starts at the first trade"),
                body: nt!("Or shows all bars: pick with the switch beside Regular and Percent in the Strategy Report."),
                image: None,
            },
            Item {
                icon: ph::MAGNIFYING_GLASS_PLUS,
                title: nt!("Zoom on the scales"),
                body: nt!("Scroll over the price or time scale to zoom it, as on TradingView."),
                image: None,
            },
            Item {
                icon: ph::CARET_UP,
                title: nt!("Collapse the legend"),
                body: nt!(
                    "The small button under the chart's legend hides the indicator rows, so you can see the chart."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.8",
        items: &[
            Item {
                icon: ph::COINS,
                title: nt!("Hyperliquid"),
                body: nt!(
                    "Hyperliquid's perpetuals, and its gold, oil, forex, index and stock markets. \
                   Type HYPERLIQUID: in the symbol search to see them all."
                ),
                image: None,
            },
            Item {
                icon: ph::CHART_LINE_UP,
                title: nt!("A deeper equity chart"),
                body: nt!(
                    "Drag across the Strategy Report's equity chart to see a range's profit, \
                   drawdown and trades. Percent, log scale and your own colours too."
                ),
                image: None,
            },
            Item {
                icon: ph::LIST_NUMBERS,
                title: nt!("Your Fib levels and drawing templates"),
                body: nt!("Choose a Fib's levels with Levels on its bar, and save any drawing's style as a template."),
                image: None,
            },
            Item {
                icon: ph::ALARM,
                title: nt!("Alert or line from the price scale"),
                body: nt!("Click the + by the price scale to add an alert or a horizontal line at that price."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.7",
        items: &[
            Item {
                icon: ph::STAR,
                title: nt!("Favorite drawings toolbar"),
                body: nt!(
                    "Star tools in the drawing toolbar's lists for a small bar over the chart. \
                   Turn it on with the star in the drawing toolbar."
                ),
                image: None,
            },
            Item {
                icon: ph::KEYBOARD,
                title: nt!("Your own shortcuts"),
                body: nt!("Change any shortcut in Settings → Keyboard shortcuts: press the pencil, then the keys."),
                image: None,
            },
            Item {
                icon: ph::PENCIL_SIMPLE,
                title: nt!("Draw again without picking again"),
                body: nt!("A drawing tool stays picked after each drawing. Esc puts it down."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.6",
        items: &[
            Item {
                icon: ph::ARROW_CIRCLE_UP,
                title: nt!("Updates that don't get stuck"),
                body: nt!(
                    "An update no longer sits at 100%. A slow or dropped connection picks up \
                   where it stopped, and if it can't finish you'll see why and can try again."
                ),
                image: None,
            },
            Item {
                icon: ph::DOWNLOAD_SIMPLE,
                title: nt!("A steadier install line"),
                body: nt!(
                    "The install command tries again when a connection drops, and downloads \
                   somewhere else when the temporary folder is full."
                ),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.5",
        items: &[
            Item {
                icon: ph::TRANSLATE,
                title: nt!("Opentern in your language"),
                body: nt!(
                    "Nine languages besides English. It follows your system's; pick another in \
                   Settings → General → Language."
                ),
                image: None,
            },
            Item {
                icon: ph::CHAT_CIRCLE,
                title: nt!("A new agent panel"),
                body: nt!(
                    "In your agent's own colours, with usage limits a click away and a slider \
                   for how hard it thinks."
                ),
                image: None,
            },
            Item {
                icon: ph::CODE,
                title: nt!("More scripts run"),
                body: nt!(
                    "A full check of the Pine engine and the other languages fixed many errors \
                   and added over 80 missing functions."
                ),
                image: None,
            },
            Item {
                icon: ph::SPARKLE,
                title: nt!("Smoother motion"),
                body: nt!("Menus, dialogs and hovers ease in and out."),
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.4",
        items: &[
            Item {
                icon: ph::SPARKLE,
                title: nt!("A sharper, calmer look"),
                body: nt!(
                    "Deeper layers, hairline borders, a fresher green, and dialogs, menus and \
                   controls redrawn to match, in dark and light."
                ),
                image: None,
            },
            Item {
                icon: ph::MAGNIFYING_GLASS,
                title: nt!("Search shows prices"),
                body: nt!(
                    "Every result has its price and day change. Star one into your watchlist, \
                   and find coins by name (\"bitcoin\") even with a typo."
                ),
                image: None,
            },
            Item {
                icon: ph::PALETTE,
                title: nt!("Any colour you like"),
                body: nt!("The colour picker has a Custom tab: a spectrum, a hue bar, and hex and RGB."),
                image: None,
            },
            Item {
                icon: ph::KEYBOARD,
                title: "Scripts from the keyboard",
                body: "In the Script Editor's explorer, arrows, Enter, F2, Delete and copy, cut and \
                   paste all work. Plus three new indicators and calendars for 15 exchanges.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.3",
        items: &[
            Item {
                icon: ph::CHAT_CIRCLE,
                title: "A smoother agent panel",
                body: "Queue your next message while the agent works, select and copy text from replies, \
                   and let the agent pan, zoom and rescale the chart to look at it properly.",
                image: None,
            },
            Item {
                icon: ph::CHART_LINE_UP,
                title: "6-month and 1-year returns",
                body: "In the market overview, custom indices and the screener.",
                image: None,
            },
            Item {
                icon: ph::TEXT_AA,
                title: "Pick your font",
                body: "Settings → General → Font has nine to choose from.",
                image: None,
            },
            Item {
                icon: ph::MAGNIFYING_GLASS,
                title: "Friendlier search",
                body: "Words can come in any order and match the name or exchange, so \"NSE VIX\" finds India VIX.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.2",
        items: &[
            Item {
                icon: ph::IMAGE,
                title: "Logos show up again",
                body: "Built-in logos and commodity icons appear at once in the market overview, search \
                   and watchlists, instead of waiting behind ones still being downloaded.",
                image: None,
            },
            Item {
                icon: crate::widgets::FLAG_ICON,
                title: "Flags for currency pairs",
                body: "USD/INR, EUR/USD and other forex pairs show both countries' flags.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.1",
        items: &[
            Item {
                icon: ph::GLOBE,
                title: "Markets around the world",
                body: "The Nikkei, FTSE, DAX, Hang Seng and more, US Treasury yields, VIX and the dollar \
                       index, each with its exchange's hours and holidays.",
                image: None,
            },
            Item {
                icon: ph::CURRENCY_BTC,
                title: "Crypto perpetuals",
                body: "Binance, Bybit and OKX perpetual futures chart and stream live, with the funding \
                       rate in the legend.",
                image: None,
            },
            Item {
                icon: ph::DIAMOND,
                title: "Commodities, clearer",
                body: "Drawn icons for gold, oil and the rest, a note that futures prices run a little \
                       behind, and spot prices with an OANDA key.",
                image: None,
            },
            Item {
                icon: ph::SHIELD_CHECK,
                title: "Sturdier and safer",
                body: "Coins an exchange delists move to where they still trade, and damaged or hostile \
                       data can no longer crash Opentern.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.3.0",
        items: &[
            Item {
                icon: ph::WALLET,
                title: "Paper accounts like real ones",
                body: "Set each account's starting capital, currency, commission, slippage and leverage. \
                       Orders need buying power, and other currencies convert at live rates.",
                image: None,
            },
            Item {
                icon: ph::MAGNIFYING_GLASS,
                title: "Search that keeps up",
                body: "Symbol search shows names as you type and remembers your recent picks. Custom \
                       indices and watchlists have a search of their own.",
                image: None,
            },
            Item {
                icon: ph::WIFI_HIGH,
                title: "Steadier data",
                body: "When Yahoo is slow, Opentern asks its second server. Custom indices keep going when \
                       one stock fails, and errors say what really went wrong.",
                image: None,
            },
            Item {
                icon: ph::CALENDAR,
                title: "Seasonality fixed",
                body: "US stocks' months now sit in the right column, and custom indices' months are right \
                       after a rebalance.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.15",
        items: &[
            Item {
                icon: ph::LIGHTNING,
                title: "Faster index compare",
                body: "Comparing many custom indices no longer freezes the app. New prices now update them \
                       in a few milliseconds.",
                image: None,
            },
            Item {
                icon: ph::ARROWS_CLOCKWISE,
                title: "Index boards match the watchlist",
                body: "Each stock's price and day change on an index board are the watchlist's, and P/E and \
                       EV/EBITDA follow the live price.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.14",
        items: &[
            Item {
                icon: ph::ARROWS_CLOCKWISE,
                title: "One price everywhere",
                body: "The watchlist, charts, the market overview and hotlists now show the same price for a \
                       symbol at the same moment.",
                image: None,
            },
            Item {
                icon: ph::LIGHTNING,
                title: "More live crypto",
                body: "Pairs on Bybit, OKX, Coinbase and Kraken now update live in the watchlist, not every \
                       30 seconds.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.13",
        items: &[
            Item {
                icon: ph::LIGHTNING,
                title: "Live custom indices",
                body: "Each stock's price and day change in Indices, and the index's own numbers, now follow \
                       the market every 30 seconds while it trades.",
                image: None,
            },
            Item {
                icon: ph::ARROWS_CLOCKWISE,
                title: "Lighter on Yahoo",
                body: "The watchlist, indices and market overview share one price check, so prices stay fresh \
                       with far fewer requests.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.12",
        items: &[
            Item {
                icon: ph::SQUARES_FOUR,
                title: "A map of your indices",
                body: "The map button beside + in Indices shows every custom index's stocks on one heatmap, \
                       like the market overview. Pick a period, or click an index's name to zoom in.",
                image: None,
            },
            Item {
                icon: ph::SUN,
                title: "Pre-market and after hours",
                body: "US stocks show their extended-hours price beside the chart's price, as on TradingView. \
                       Candles and the day's change stay on the regular session.",
                image: None,
            },
            Item {
                icon: ph::WARNING_CIRCLE,
                title: "Stale prices are pointed out",
                body: "A chart, watchlist or market overview that stops getting prices now says so instead of \
                       looking live.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.11",
        items: &[
            Item {
                icon: ph::CHART_LINE_UP,
                title: "Muhurat trading counts",
                body: "The day after Diwali's Muhurat session or a special Saturday session now shows the \
                       right change in your watchlist and the market overview.",
                image: None,
            },
            Item {
                icon: ph::CALENDAR_DOTS,
                title: "Special sessions update live",
                body: "While one runs, charts move with it like any trading day, and the Calendar lists the \
                       next ones with their times.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.10",
        items: &[
            Item {
                icon: ph::CHATS_CIRCLE,
                title: "Send messages while the agent works",
                body: "Press Enter mid-task and your message waits below the reply. The agent gets it as \
                       soon as it finishes. Shift+Enter now starts a new line.",
                image: None,
            },
            Item {
                icon: ph::IMAGE,
                title: "Ctrl+V pastes an image for the agent",
                body: "Copy a screenshot and paste it straight into the agent's message box.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.9",
        items: &[
            Item {
                icon: ph::CHART_PIE_SLICE,
                title: "Custom indices reach back to their oldest stock",
                body: "Each stock joins the day after it lists, the way NSE adds stocks, so an index keeps \
                       its full history. The \"Index starts\" column is gone.",
                image: None,
            },
            Item {
                icon: ph::MOUSE_SCROLL,
                title: "Scrollbars stay out of the way",
                body: "They show while you scroll and fade out after, instead of covering lists whenever \
                       the mouse is over them.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.8",
        items: &[Item {
            icon: ph::CHART_PIE_SLICE,
            title: "Clearer choice of when an index starts",
            body: "For each stock in a custom index, \"Index starts\" is Without it (added the day after it \
                   lists, keeping the older stocks' full history) or With it (the index waits for it).",
            image: None,
        }],
    },
    Notes {
        version: "0.2.7",
        items: &[
            Item {
                icon: ph::SQUARES_FOUR,
                title: "A heatmap of the whole market",
                body: "The new button beside the layout grid (or Alt M) shows the S&P 500, the NIFTY 500 \
                       or the top coins, sized by market cap and grouped by sector. Click a tile to open its chart.",
                image: None,
            },
            Item {
                icon: ph::CHART_PIE_SLICE,
                title: "Custom indices reach back further",
                body: "A stock now joins an index the day after it lists, so one young stock no longer \
                       cuts years of history short. Choose when each stock counts, or leave it out with its tick box.",
                image: None,
            },
            Item {
                icon: ph::SCISSORS,
                title: "Splits and bonus issues read right",
                body: "A 2-for-1 split no longer shows as a 50% fall in returns, charts or indices.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.6",
        items: &[
            Item {
                icon: ph::ARROWS_LEFT_RIGHT,
                title: "Move Opentern to another computer",
                body: "Settings → Export and import saves your watchlists, layouts, scripts and more \
                       in one file. Pick what to bring, then merge or replace.",
                image: None,
            },
            Item {
                icon: ph::MONITOR,
                title: "Send it straight across your network",
                body: "A six-digit code connects two computers, encrypted, with no account or server. \
                       Windows and macOS may ask for permission the first time.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.5",
        items: &[
            Item {
                icon: ph::ALARM,
                title: "Alerts keep working when Opentern is closed",
                body: "Close the window and your alerts are still watched in the background, \
                       with desktop notifications as usual. Turn it off, or on at login, in \
                       Settings → General.",
                image: None,
            },
            Item {
                icon: ph::CHART_BAR,
                title: "Earnings and extended hours",
                body: "Stocks show an E for each earnings report: green for a beat, red for a miss. \
                       EXT shows pre-market and after-hours bars for US stocks.",
                image: None,
            },
            Item {
                icon: ph::GLOBE,
                title: "Your own timezone",
                body: "Click the clock at the bottom right to show the chart in any city's time.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.4",
        items: &[
            Item {
                icon: ph::CHART_LINE,
                title: "Seasonality as a chart",
                body: "See every year side by side as a line, with the average dashed in. \
                       The table also gets an Average row for each month.",
                image: None,
            },
            Item {
                icon: ph::SPARKLE,
                title: "The agent knows seasonality and your indices",
                body: "Ask Claude or Codex about a symbol's monthly returns, or have it make, edit, \
                       rebalance and compare your custom indices.",
                image: None,
            },
            Item {
                icon: ph::NEWSPAPER,
                title: "News that keeps up",
                body: "A refresh button for headlines, and News and Hotlists try again by themselves \
                       after a dropped connection.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.3",
        items: &[
            Item {
                icon: ph::CHART_PIE_SLICE,
                title: "Build your own index",
                body: "Make an index from any stocks, weighted by free-float market cap like NSE's. \
                       Chart it like any symbol, see its valuation, growth, margins and returns, and \
                       compare your indices side by side.",
                image: None,
            },
            Item {
                icon: ph::CALENDAR_DOTS,
                title: "Seasonality",
                body: "A new tab shows how the chart's symbol did in every month of every year, with \
                       a slider to pick the years.",
                image: None,
            },
            Item {
                icon: ph::USERS,
                title: "Switch agent accounts",
                body: "If you have more than one Claude Code or Codex account on this computer, pick \
                       which one the agent panel uses from its menu.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.2",
        items: &[
            Item {
                icon: ph::NEWSPAPER,
                title: "News for every market",
                body: "News now gathers headlines from many outlets at once. Indian stocks get news \
                       from Indian outlets, and crypto shows headlines about the coin you're viewing.",
                image: None,
            },
            Item {
                icon: ph::CALENDAR_DOTS,
                title: "A tidier calendar",
                body: "Market holidays show as dates with a clear Closed or early-close tag, and \
                       dividends are grouped by year with their amounts.",
                image: None,
            },
            Item {
                icon: ph::PERCENT,
                title: "Correct daily change for indices",
                body: "The watchlist's change for NIFTY, SENSEX and BANKNIFTY now matches the chart. \
                       It had been measured from the wrong day's close.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.1",
        items: &[
            Item {
                icon: ph::WIFI_HIGH,
                title: "Crypto charts stay up to date",
                body: "Binance prices now load on networks that block Binance's main servers, such as \
                       Jio in India. Charts and watchlists had been stuck on older prices there.",
                image: None,
            },
            Item {
                icon: ph::FIRE,
                title: "Hotlists show the period",
                body: "The change column says what it covers: the last 24 hours for crypto, today for stocks.",
                image: None,
            },
        ],
    },
    Notes {
        version: "0.2.0",
        items: &[
            Item {
                icon: ph::SPARKLE,
                title: "The agent can use the whole app",
                body: "Ask Claude or Codex to open charts, draw, run the screener, tune a strategy in \
                   the Strategy Lab, paper trade or set alerts. It does what you'd do with clicks.",
                image: None,
            },
            Item {
                icon: ph::REWIND,
                title: "Learn from real examples",
                body: "Ask the agent to teach you a pattern: it finds one in the chart's history, marks \
                   it and walks you through it in bar replay.",
                image: None,
            },
            Item {
                icon: ph::WINDOWS_LOGO,
                title: "Fixed on Windows",
                body: "Opentern's icon shows in Start, search and Settings, and symbol logos appear again.",
                image: None,
            },
            Item {
                icon: ph::GIFT,
                title: "See what's new after each update",
                body: "When Opentern updates, this card shows what changed. Settings → About opens it again.",
                image: None,
            },
        ],
    },
];

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Set by the updater when it restarts Opentern into a new version.
pub const UPDATED_FROM_ENV: &str = "OPENTERN_UPDATED_FROM";

/// The settings key with the last version this workspace ran.
const SEEN_KEY: &str = "seen_version";

pub fn release_url(version: &str) -> String {
    format!("https://github.com/ahaan-shah/opentern/releases/tag/v{version}")
}

/// The notes to show on this launch: every release newer than the one this
/// workspace last ran, up to the running one. `updated_from` (from the
/// updater's restart) wins over the saved version. With neither, someone
/// already onboarded has updated from a version before this existed, so they
/// see this release's notes; a brand-new workspace sees nothing.
pub fn to_show(
    releases: &'static [Notes],
    seen: Option<&str>,
    current: &str,
    onboarded: bool,
    updated_from: Option<&str>,
) -> Vec<&'static Notes> {
    match updated_from.or(seen) {
        Some(from) => releases
            .iter()
            .filter(|n| is_newer(n.version, from) && !is_newer(n.version, current))
            .collect(),
        None if onboarded => releases.iter().filter(|n| n.version == current).collect(),
        None => Vec::new(),
    }
}

/// The card's notes and pictures.
#[derive(Default)]
pub struct Card {
    pub notes: Vec<&'static Notes>,
    /// The scene across its top, on a few days of the year.
    festive: Option<Festive>,
    scene: crate::festive::Scene,
    images: HashMap<(usize, usize), egui::TextureHandle>,
}

impl Card {
    fn of(notes: Vec<&'static Notes>) -> Card {
        Card {
            festive: Festive::today(notes.first().map(|n| n.version)),
            notes,
            ..Card::default()
        }
    }

    /// This version's notes (Settings → About).
    pub fn current() -> Card {
        Card::release(VERSION)
    }

    fn release(version: &str) -> Card {
        Card::of(RELEASES.iter().filter(|n| n.version == version).collect())
    }

    /// For stills: `plain`, `christmas`, or `newyear[:<seconds in>]` on its own
    /// release's notes, whatever the day and this version.
    pub fn still(look: &str) -> Card {
        let (look, time) = look.split_once(':').unwrap_or((look, "0"));
        let (notes, festive) = match look {
            "newyear" => (Festive::NewYear.release(), Some(Festive::NewYear)),
            "christmas" => (VERSION, Some(Festive::Christmas)),
            _ => (VERSION, None),
        };
        Card {
            festive,
            scene: crate::festive::Scene::at(time.parse().unwrap_or_default()),
            ..Card::release(notes)
        }
    }
}

/// The card to open at launch, if there's news. Remembers this version
/// either way (the card shows once). Demo, still and headless runs start
/// as seen (`OPENTERN_STILL=whatsnew` opens the card for screenshots).
pub fn at_launch(store: &mut Store, demo: bool) -> Option<Card> {
    let still = std::env::var("OPENTERN_STILL").ok();
    let card = if demo || still.is_some() || crate::app::headless() {
        None
    } else {
        let updated_from = std::env::var(UPDATED_FROM_ENV).ok();
        let notes = to_show(
            RELEASES,
            store.value(SEEN_KEY).as_deref(),
            VERSION,
            store.value(crate::onboarding::DONE_KEY).is_some(),
            updated_from.as_deref(),
        );
        (!notes.is_empty()).then(|| Card::of(notes))
    };
    if store.value(SEEN_KEY).as_deref() != Some(VERSION) {
        let _ = store.set_value(SEEN_KEY, VERSION);
    }
    card.filter(|c| !c.notes.is_empty())
}

/// The card. Returns true when it should close.
pub fn card(c: &mut Card, ui: &mut Ui, t: &Theme) -> bool {
    let ctx = ui.ctx().clone();
    let mut close = false;
    ui.set_width(460.0);
    let mut list = 440.0_f32;
    if let Some(f) = c.festive {
        let margin = f32::from(crate::dialogs::MARGIN);
        crate::festive::banner(f, &mut c.scene, ui, t, margin, 15);
        // Room for it in a small window.
        list = list.min(ctx.content_rect().height() - f.height() - 190.0).max(120.0);
    }
    // The newest release being described (normally the running one).
    let version = c.notes.first().map_or(VERSION, |n| n.version);
    // Header: a gift in a soft accent tile, then the title.
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::hover());
        let p = ui.painter();
        let (wash, ink) = if let Some(f) = c.festive {
            let ink = f.colour(t, 0);
            (t.tint(ink, if t.dark { 0.2 } else { 0.12 }), ink)
        } else {
            (t.accent_soft(), t.accent)
        };
        p.rect_filled(r, CornerRadius::same(14), wash);
        p.text(r.center(), Align2::CENTER_CENTER, ph::GIFT, theme::regular(23.0), ink);
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.add_space(1.0);
            ui.label(
                egui::RichText::new(tr("What's new"))
                    .font(theme::display(23.0))
                    .color(t.text),
            );
            ui.label(
                egui::RichText::new(trf!("Opentern {version}"))
                    .font(theme::regular(12.5))
                    .color(t.text3),
            );
        });
    });
    ui.add_space(18.0);

    let notes = c.notes.clone();
    let several = notes.len() > 1;
    egui::ScrollArea::vertical()
        .id_salt("whatsnew-scroll")
        .max_height(list)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            // (What the scroll bar leaves: a full-width list pushed the card wider.)
            let width = ui.available_width();
            ui.set_width(width);
            for (ni, n) in notes.iter().enumerate() {
                if several {
                    if ni > 0 {
                        ui.add_space(6.0);
                    }
                    ui.label(
                        egui::RichText::new(trf!("IN {}", n.version))
                            .font(theme::semibold(10.5))
                            .color(t.text3),
                    );
                    ui.add_space(8.0);
                }
                for (ii, item) in n.items.iter().enumerate() {
                    point(c, ui, t, (ni, ii), item, width);
                    ui.add_space(16.0);
                }
            }
            // `OPENTERN_STILL=…,scroll-end` (screenshots): the last points.
            if std::env::var("OPENTERN_STILL").is_ok_and(|v| v.split(',').any(|p| p == "scroll-end")) {
                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
            }
        });

    ui.add_space(4.0);
    // A row, not a right-to-left layout (that takes all a modal's height).
    ui.horizontal(|ui| {
        if crate::widgets::button(
            ui,
            crate::widgets::Kind::Secondary,
            true,
            Some(ph::ARROW_SQUARE_OUT),
            tr("Full release notes"),
        )
        .clicked()
        {
            crate::app::open_url(&release_url(version));
        }
        // From the right, whatever its length in this language: a longer one
        // made the card wider than the scene.
        let rest = vec2(ui.available_width(), ui.min_rect().height());
        ui.allocate_ui_with_layout(rest, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close |= crate::widgets::primary(ui, tr("Got it")).clicked();
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        close = true;
    }
    close
}

/// One point: icon tile, a short title, a sentence, and maybe a picture.
fn point(c: &mut Card, ui: &mut Ui, t: &Theme, key: (usize, usize), item: &Item, width: f32) {
    let text_x = 50.0;
    // (The other colour follows the gift's.)
    let ink = c.festive.map_or(t.accent, |f| f.colour(t, key.1 + 1));
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(11), t.tint(ink, if t.dark { 0.16 } else { 0.1 }));
        crate::widgets::paint_icon(p, r.center(), item.icon, 17.0, ink);
        ui.add_space(text_x - 36.0 - ui.spacing().item_spacing.x);
        ui.vertical(|ui| {
            ui.set_width(width - text_x);
            ui.add_space(1.0);
            ui.label(
                egui::RichText::new(tr(item.title))
                    .font(theme::semibold(15.0))
                    .color(t.text),
            );
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(tr(item.body))
                    .font(theme::regular(13.5))
                    .color(t.text2),
            );
        });
    });
    let Some(bytes) = item.image else { return };
    let tex = c
        .images
        .entry(key)
        .or_insert_with(|| {
            let color = decode_png(bytes).unwrap_or_default();
            ui.ctx().load_texture(
                format!("whatsnew-{}-{}", key.0, key.1),
                color,
                egui::TextureOptions::LINEAR,
            )
        })
        .clone();
    let [iw, ih] = tex.size();
    if iw == 0 || ih == 0 {
        return;
    }
    ui.add_space(10.0);
    let w_img = width - text_x;
    let size = vec2(w_img, w_img * ih as f32 / iw as f32);
    let (slot, _) = ui.allocate_exact_size(vec2(width, size.y), Sense::hover());
    let rect = Rect::from_min_size(pos2(slot.left() + text_x, slot.top()), size);
    egui::Image::new(egui::load::SizedTexture::from_handle(&tex))
        .corner_radius(CornerRadius::same(12))
        .paint_at(ui, rect);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(12),
        egui::Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
}

/// An RGBA (or RGB) PNG as an image.
fn decode_png(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let size = [info.width as usize, info.height as usize];
    let px = &buf[..info.buffer_size()];
    Some(match info.color_type {
        png::ColorType::Rgba => egui::ColorImage::from_rgba_unmultiplied(size, px),
        png::ColorType::Rgb => egui::ColorImage::from_rgb(size, px),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE: &[Notes] = &[
        Notes {
            version: "0.2.5",
            items: &[],
        },
        Notes {
            version: "0.2.4",
            items: &[],
        },
        Notes {
            version: "0.2.3",
            items: &[],
        },
    ];

    fn versions(v: Vec<&Notes>) -> Vec<&str> {
        v.iter().map(|n| n.version).collect()
    }

    #[test]
    fn after_an_update_shows_whats_newer() {
        assert_eq!(versions(to_show(FAKE, Some("0.2.3"), "0.2.4", true, None)), ["0.2.4"]);
        // Skipped a version: both, newest first.
        assert_eq!(
            versions(to_show(FAKE, Some("0.2.3"), "0.2.5", true, None)),
            ["0.2.5", "0.2.4"]
        );
        // The updater's restart says where it came from.
        assert_eq!(
            versions(to_show(FAKE, Some("0.2.4"), "0.2.4", true, Some("0.2.3"))),
            ["0.2.4"]
        );
    }

    #[test]
    fn nothing_without_an_update() {
        assert!(to_show(FAKE, Some("0.2.4"), "0.2.4", true, None).is_empty());
        // A new workspace: nothing to announce.
        assert!(to_show(FAKE, None, "0.2.4", false, None).is_empty());
        // Running an older build than the notes: never shows future notes.
        assert!(to_show(FAKE, Some("0.2.2"), "0.2.2", true, None).is_empty());
    }

    #[test]
    fn existing_users_from_before_this_feature_see_this_release() {
        assert_eq!(versions(to_show(FAKE, None, "0.2.4", true, None)), ["0.2.4"]);
    }

    /// Every release from 0.2.0 on must say what's new (docs/notes/release.md →
    /// Releasing): bumping the version without notes fails here.
    #[test]
    fn this_release_has_notes() {
        if !is_newer("0.2.0", VERSION) {
            let notes = RELEASES.iter().find(|n| n.version == VERSION);
            assert!(
                notes.is_some_and(|n| !n.items.is_empty()),
                "add What's new notes for {VERSION} to whatsnew::RELEASES"
            );
        }
        // Newest first, so a skipped-version card reads top-down.
        assert!(RELEASES.windows(2).all(|w| is_newer(w[0].version, w[1].version)));
    }
}
