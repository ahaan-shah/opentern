# Notes: the agent panel (Claude Code, Codex, Antigravity and OpenCode)

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## Agent panel: Claude and Codex (Oct 2026)
- **Two agents** (`claude/agent.rs`, `Agent::{Claude, Codex}`): the rail button is
  the agents' face, blinking on hover (`mark::rail_button`; a plain robot was tried and
  taken back, Nov 2026), with an amber dot when an agent asks and a green one when a turn
  ended with the panel closed (`Claude::dot`). First open shows a card per agent (`claude_picker`);
  picking one moves into its panel (the card shrinks into the header and the
  logo flies there, `claude_pick_overlay`, `ANIM` 0.6 s). The header's logo opens a
  menu of every account of every installed agent (`claude_logo_menu`, `agent_menu`); with only one
  it's just a logo. With a choice, a caret beside it says it's a menu (PR #96: a
  user signed out of Codex saw only its sign-in page and never found Claude;
  ~8 points clear of the logo). An empty chat's name is not a menu (the
  maintainer, 14 Dec 2026). No agent or account name beside the title (the
  maintainer).
- **Switching agent or account starts a new chat** (`claude_pick_agent`, the
  maintainer, 14 Dec 2026): a chat belongs to its agent and account (another
  account can't resume its session), and older chats are in the Chats list.
  An empty chat of that agent is used (`claude_fresh_chat`, taking the
  account, model and effort a new one would) so none pile up; the picker's
  first pick also opens one. Picking the agent and account of the chat shown
  keeps it (that account becomes current). It compares with the chat shown,
  not the current account: an older chat opened from the list, on another
  account than the current one, used to stay when that current account was
  picked. `claude_set_account` only switches the account's state.
  Each chat has an `agent`; each agent keeps its open chat (`last`); opening
  another agent's chat from the list switches. Saved `agent: None` = picker.
  No suggested prompts: the empty chat shows the logo on a halo, and the
  composer's hint is "What can I help you with?". Per agent: accent (Claude terracotta, Codex
  monochrome), models, usage windows, inline-code colour.
- **Codex** (`claude/codex.rs`): one `codex app-server` per chat (JSON-RPC
  lines; checked live against codex-cli 0.163), cwd = the scripts folder,
  `thread/start` with `developerInstructions` and the app's tools as
  `dynamicTools` (`item/tool/call` → answered through `claude_mcp` like
  Claude's MCP calls), `thread/resume` for older chats, `turn/start` per
  message (Ask first = `untrusted`, Auto = `on-request`, sandbox
  `workspace-write`), approvals → the same approval cards (`acceptForSession`
  = Allow for this chat). Models come from `model/list` (account-specific;
  fetched by a short-lived app-server once a run, when the model menu opens, as
  Claude's are; the saved list shows meanwhile, and picks that are gone go back to
  the default: `set_codex_models`).
  `process::Client` is an enum over both CLIs; `Event::Models` is Codex only.
  **Terms (checked 22 Oct 2026, learn.chatgpt.com/docs/app-server):** local or
  open-source apps may keep using app-server; it was never permitted for
  commercial or hosted services. `clientInfo.name` ("opentern") identifies us
  in OpenAI's compliance logs. Opentern must stay free and local for this.
  `live_codex` (ignored, uses the account): `CODEX_MODEL=<id> cargo test -p
  opentern --bin opentern live_codex -- --ignored --nocapture`.
- **Selectable text** (Nov 2026): labels aren't selectable app-wide
  (`theme.rs`), so replies turn `selectable_labels` on in a scope and the
  user bubble is a selectable `Label` on the painted bubble; reply lines
  with script links are Labels too, traced to a word with the same cached
  galley.
- **Queued messages** (Nov 2026; the send button queues too while there's
  text in the box, and stops only when it's empty): Enter while the agent works puts the message
  in `Chat::queued` (dimmed bubbles under the spinner, × removes one); when the
  turn's `Done` arrives they all go as one message (`claude_send_queued`), as in
  Claude Code. Stop, or the CLI exiting, puts them back in the input box
  (`claude_unqueue`). Stop also works while the CLI is still starting
  (`process::stopped`): nothing is sent then. Queued in the app, not written to the CLI mid-turn, so
  Claude and Codex behave the same. Not saved. Up at the start of the box
  takes them back into it to edit (`claude_unqueue`); Ctrl+Enter sends now
  (`claude_send_now`): while the agent works it queues the box and
  interrupts, and the `Done` that follows sends the queue (Dec 2026).
- **"Steered" and "Interrupted"** (`claude/cut.rs`; the maintainer, 26 and 28 Dec 2026):
  every client reports a turn cut short as `process::INTERRUPTED` (Claude Code's
  `error_during_execution`, Codex's `interrupted`, ACP's `cancelled`, or
  `process::interrupted` before the CLI has started). It's "Steered" when Ctrl+Enter did it
  (`Chat::steered`) and its message is still queued; the Stop button, also after
  Ctrl+Enter, leaves "Interrupted". Neither is an error, so neither is orange.
  - *Steered* is a quiet tag right over the message that did it (a bent arrow). It's there
    from Ctrl+Enter on, over the queue, and stays put when the turn ends.
  - *Interrupted* is a small stop square and the word, plain grey (`t.text2`), in line with
    the agent's text, with no box (the maintainer, 29 Dec 2026; before, a chip that lit
    up in the accent with a ring). The square and then each letter brighten a little, once,
    one flowing into the next, in 1.1 s: lighter on dark, darker on light. It's there to be
    noticed, not to draw the eye: a halo behind the word and a bloom round the letters were
    both tried and taken out. `by_letter` colours the laid-out word's glyphs, so joined
    letters stay joined. The square is drawn (`ph::STOP_CIRCLE` was too loud and crisp): a
    shade fainter than the word, as a filled shape looks heavier, and centred on the
    capital I, not on the line. The chat scrolls to it.
  - From the click until the agent has stopped (`Chat::stopping`) the status says
    "Interrupting" and Stop is dim. It can still be pressed.
  - For the first half second Stop ignores the mouse (`StopGuard`, 29 Dec 2026): Send
    turns into it in place, so a double-click on Send stopped the turn it had just
    started. It counts from the first frame that draws Stop for that turn (a queued
    message's turn counts anew) to the press, not the release. Nothing shows it.
    The other way round too: a click on Stop that puts queued messages back in the box
    turns it into Send, which waits as long, so they aren't sent again. Enter never waits.
  - The motion (`Claude::cut`, `Fresh`) starts when it's first drawn, plays once and isn't
    saved.
  - Chats saved before have "Stopped." and "Steered.": `Cut::of` reads them as the same two,
    with the new look and word. Match on `Cut::of`, never on the text.
  - Still: `agent-cut:<steered|steering|interrupted|stopping>[:<seconds>|:play]`.
- **Tables in replies** never get wider than the pane (`md_table`): a wider
  one widened the whole message column, so every message after it was cut
  off at the pane's edge. Columns shrink to their longest word; when even
  that doesn't fit, each row becomes a card (`md_table_cards`).
- **The chat's scrollbar** shows only while scrolling, as everywhere, and sits in
  the panel's padding, right of the messages, so it covers nothing.
- **Tests start a stand-in CLI** either through the agent's variable
  (`OPENTERN_CLAUDE`, shared by tests) or from inside the test's own workspace
  (`claude.cli` set to a script there), never a real one.
- **Enter / Shift+Enter:** `consume_key(NONE, Enter)` ignores Shift (egui's
  `matches_logically`), so the composer removes only exact plain-Enter events;
  Shift+Enter reaches the TextEdit as a new line.
- **Emoji** are pasted (no picker; the maintainer didn't want a button). They
  draw in colour, as everywhere (`docs/notes/i18n.md` → Emoji).
- Never read `ctx.data` (e.g. `code_color`) inside `ui.fonts_mut(|…|)`: the
  context is locked there and the frame deadlocks (the stall watchdog fires).
- Stills: `agent:claude|codex` picks an agent (skips the picker).

- **Colours** (Nov 2026): the panel is drawn with `Agent::theme(t)`, the app's theme with
  the agent's accent, so `t.accent` inside it is the agent's. Meters and sliders have a
  plain rail (`style::rail`): no hatching, no moving line while it works. Usage is the
  header's ring button, never on an empty chat.
- **Highlights** are the app's rounded squares (`style::RADIUS`, the hover wash), never pills
  or discs. The usage button is a ring of the first limit (`style::usage_button`). A click
  on the title renames it in place, with no box or ring. No tooltip on a control that's
  plain without one (the maintainer).
- **Effort slider:** position = `base` + an `off` that dies away (`effort::Glide`), and the
  level let go of stands until the pick comes back; `the_thumb_never_jumps_back`.

## Claude panel (Oct 2026)
- Rail button under Notifications (`Widget::Claude`). Chats with **Claude Code**, the
  CLI the user installed and signed in to (their subscription; no API key in the app).
  Found via `OPENTERN_CLAUDE`, the PATH, `~/.local/bin`, `~/.claude/local`. No CLI →
  an empty state: "Install Claude Code" links to its install page
  (`Agent::install_url`; never print other products' install commands).
  **Windows:** a `.exe` anywhere beats an npm `.cmd` shim; Rust won't pass our
  JSON/multi-line arguments through cmd.exe, so for a shim we run the binary the
  npm package carries (`agent::npm_binary`: Claude's `bin/claude.exe` after its
  postinstall, Codex's `@openai/codex-win32-<arch>/vendor/<triple>/bin/codex.exe`;
  checked against claude-code 2.1.308 and codex 0.163 package layouts, never run
  on a real PC).
- **Protocol** (checked against CLI 2.1.300; the same one Claude Code's SDKs use):
  `claude -p --input-format stream-json --output-format stream-json --verbose
  --include-partial-messages --permission-prompt-tool stdio --permission-mode
  manual|auto --mcp-config '{"mcpServers":{"opentern":{"type":"sdk",…}}}'
  --allowedTools mcp__opentern --append-system-prompt … [--model] [--resume <id>]`,
  cwd = the scripts folder. In: user messages (a hidden `<opentern_context>` text
  block first: chart, scripts and errors, editor file), `control_response`s, and
  `control_request`s `interrupt` (Stop) and `set_permission_mode` (the toggle, live).
  Out: `stream_event` text deltas, `assistant` tool uses + per-request usage,
  `result` (tokens, cost), `rate_limit_event` (the account's 5-hour/weekly
  utilization and reset times: the usage card), `control_request` `can_use_tool`
  (approval cards: Allow / Allow for this chat = `updatedPermissions` from the
  request's suggestions / Deny) and `mcp_message` (the app's tools, answered on the
  UI thread in `tools.rs`; symbol searches answer when the hub replies, seqs from
  `tools::SEARCH_BASE`). Subagent traffic (`parent_tool_use_id`) isn't shown.
- **Tools** (`mcp__opentern__*`): get_chart, get_bars (latest, or a date
  range), search_symbols, open_symbol, set_timeframe, list_scripts, check_script
  (compiles like the chart does), add_script_to_chart, remove_from_chart,
  list_indicators, add_indicator, strategy_report (the Report as JSON + latest
  trades), open_in_editor, scripting_guide (`docs/scripting.md`, embedded).
  Claude edits files with its own tools; scripts on the chart hot-reload.
- **The agent's hands** (0.2.0, the maintainer: "everything I can do with
  clicks"; `claude/control.rs`): one tool per area with an `action` (keeps the
  list, sent with every request, short): chart_view (incl. view, pan,
  zoom, price_range; each answers with `view_note`: dates, bars, price
  range in view), indicator, drawings,
  replay, snapshot, watchlist, screener, strategy_settings, strategy_lab,
  paper_trading, alerts, open_panel; seasonality and custom_index
  (`claude/markets.rs`: list/get/compare/create/edit/rebalance/delete/open;
  member lookups are a `Batch` with an `IndexJob`, saved via
  `App::upsert_index`, answered with the board once settled); calendar and
  order_flow (`claude/flow.rs`, Nov 2026: calendar reads the Calendar panel's
  holidays and the chart symbol's dividends, splits and earnings; order_flow
  reads book/delta/traded/trades from the Order flow feed through
  `App::dom_feed`/`dom_grid` (the panel's own numbers; the feed starts if the
  panel is shut and `Wait::OrderFlow` waits up to 15 s for it) and opens the
  panel). Typing after a click in the panel (on a message, selecting text)
  goes on in the prompt box, not to symbol search (`claude_note_click`,
  `claude_type_on`, before `App::shortcuts`). Slow work answers later
  (`control::Wait`, polled in `poll_claude`): bars back to a date (pages of
  `Request::More`, 45 s cap; also open_symbol/set_timeframe wait for bars),
  screener and lab runs, the snapshot (`Snap::Agent`, PNG at 1 px per point,
  base64; Codex gets it as an `inputImage` data URL, checked against
  codex-cli 0.164's schema). Lab and screener adapters live in their own
  modules (`lab_configure`, `lab_results`, `screener_results`). Watchlist adds
  look each symbol up (`tools::Then::Watch`, a `Batch`); the hub's search
  worker answers every lookup numbered ≥ `hub::SEARCH_ALL` and coalesces
  only the search box's. Tests: `control::drive_tests` (every tool, demo
  data, offline); `live_teach` (ignored, Haiku) teaches a pattern end to end.
- One process per chat, started on the first send (`--resume` for older chats); a
  background chat's process is dropped once its turn ends. Processes die with the
  app: `on_exit` clears them, and on Linux `PR_SET_PDEATHSIG` covers crashes and
  kills (without it a process waiting on a prompt lingered ~10 s). Env vars
  a Claude Code session passes to its children (`process::SESSION_VARS`) are removed so a
  launch from inside Claude Code works; other `CLAUDE_CODE_*` are the user's, sign-in
  ones included, and must reach the CLI (Anthropic's rule).
- Chats (items, Claude Code session id, mode, model, tokens, cost) saved in
  `<workspace>/claude/chats.json`; every entry point loads it first so a send can't
  overwrite unread chats. Headless runs never start Claude Code unless
  `OPENTERN_CLAUDE` is set.
- Tests: `claude::tests::a_turn_with_a_fake_cli` drives the real app against
  `claude/fake_claude.py` (a stand-in CLI: tools, a permission prompt, open_symbol,
  usage), offline, Unix only. Stills: `OPENTERN_STILL=claude-model:haiku,claude:<message>`
  sends a message at launch (no commas in it); `widget:claude` just opens the panel.
  Screenshots: only `grim` the window after checking `hyprctl activewindow` is ours
  (an unchecked grab once caught the maintainer's terminal).
- **Look** (Claude app / opencode style): the Claude mark (`claude/mark.rs`, Simple
  Icons' CC0 glyph in `assets/claude.svg`, tinted; brand colour #D97757, used for the
  mark, the send button and the approval card's border only) on the rail, in the
  header, at the start of each reply and as the spinner. Header: mark, chat title,
  Chats (swaps the pane to the chats list: search, Today / Previous 7 days / Older,
  delete on hover; only the row under the pointer is lit, the open chat's title is in the
  accent colour and the arrow keys' row has a ring round its mark) and New chat (reuses an
  empty open chat). Composer at the bottom:
  text, then mode pill (Ask first / Auto), model pill, usage ring (5-hour window;
  click for the plan and this chat's tokens) and the round send/stop button. Tool
  rows have per-tool icons on a thin rule (click for the result); approval cards have
  numbered choices (keys 1-3; the type-a-number interval shortcut stands down while
  one waits), edits as red/green diffs; code blocks show the language and a copy
  button. Script tools accept `file`, `path` or `file_path` (models vary).
  Second pass: tool calls and answered prompts group into one rounded "N steps"
  box (folded once a turn of 3+ finishes; open while live); user bubbles are drawn
  by hand (left-aligned text); replies use 1.55 line height; inline code is a soft
  terracotta (no background: egui paints it at full line height); script names in
  replies are links to the Editor (`inline` lays out its own galley only
  when a line has one, so other text stays selectable); menus open upward and fit
  the pane; scrollbars are floating and hidden until used. Models are exact ids
  shown by name. **The list comes from Claude Code** (`process::models`: a
  short-lived `claude -p` answers a `control_request` `initialize` with its
  `models`; the alias entries (opus, sonnet, fable, haiku) give each family's
  latest as `resolvedModel` + `displayName`; no model request is made). Asked
  once a run when the model menu opens, saved as `claude_models`; `MODELS` is
  the fallback until then (keep it current). Old aliases like "haiku" are
  mapped by `model_id` on load. Third pass: chats rename
  (pencil on hover in the list, or double-click the header title; Enter or click
  away keeps it, Esc cancels); composer menus and the usage card anchor to the
  composer's edge (`above`, from last frame's rect) so they never cover it, the
  model menu and usage card grow leftwards to stay in the pane; code blocks float
  their copy button (no header row unless there's a language). Still:
  `claude-menu:<mode|model|usage>` opens one of them.
- **Tools for the newer parts** (`claude/more.rs`, Nov 2026): `workspaces` (list,
  switch, new without the search window, close, reopen, rename, duplicate, move);
  `drawings` takes the whole look everywhere (`more::style_from`: text_position,
  bold, angle, Fib levels, position sizing, stop/target and up/down colours, locked)
  and gains edit, defaults (Settings → Drawings and after_drawing), templates and
  template; list gives each drawing's look and a position's qty/risk/reward
  (`style_json`); `chart_view` gains maximize, reset_sizes and alert_lines; `alerts`
  gains move and delete_all (refused without `confirm: true`: the agent asks first).
  Tested in `the_agent_uses_workspaces_and_the_newer_drawing_tools`.
- **Same Claude as the terminal:** "Default" passes no `--model` (Claude Code's own
  default, the user's settings), no effort flag, and `--append-system-prompt` only
  adds facts, never reply-style rules (an early "keep answers short" made replies
  terse; removed). Since Dec 2026 it's a few lines (see "Lean tools" below).
  One steer, the maintainer's (Nov 2026): new indicators, strategies and other scripts
  are written in Pine v6 unless the user's message names another language; edits keep
  the script's language.
  Claude Code snapshots a chat's system prompt on its first request, so prompt
  changes reach new chats only. Replies render Markdown tables (`md_table`: sized
  to content, squeezed and wrapped in a narrow pane), quotes and rules. The
  composer footer degrades in a narrow pane (mode → icon, model → first word →
  icon); `narrow_pane_fits` checks nothing overlaps at 220-420 px.
  **Mode defaults to Auto** (the maintainer's terminal is set up that way); a mode is
  kept only once picked by hand (`mode_picked`; older saves stored the old default).
- **Attachments** (`claude/attach.rs`): the paperclip (opens the file picker: rfd's async
  dialog on a thread with pollster, as in Magpie; no menu), drag and drop onto
  the window while the panel is open (overlay), Ctrl+V of copied files (egui gives
  file-manager copies as text: `file://` URIs or paths, intercepted before the text
  box), and **Ctrl+V for a clipboard image** (Alt+V until Nov 2026; Alt V is
  also the vertical line): egui-winit eats Ctrl+V's press and only forwards
  text, so an image-only clipboard sends nothing, but the V's *release* still
  arrives with no press before it; such a release with no `Paste` in the last
  second means "look for an image" (`Claude::v_down`, `pasted_at`); `arboard`
  (Wayland data-control on Linux) reads it, saved as PNG under
  `<workspace>/claude/attachments/`. Sent as content blocks before the text: images
  (≤ 4.5 MB) as image blocks (checked against the real CLI), UTF-8 files ≤ 256 KB
  inline in `<attached_file path=…>`, anything else as a path. `Item::Attached`
  shows chips above the message (click opens: scripts in the editor, else the
  system app). Still: `claude-attach:<path>`. The narrowest pane hides the usage
  ring (its numbers go in the model button's tooltip).
  `live_strategy` (ignored; uses the account, Haiku) builds a strategy end to end:
  `cargo test -p opentern --bin opentern live_strategy -- --ignored --nocapture`.
  Stills: `claude-chats`, `claude-new`.
- Also fixed with it: widgets render in a clipped child of the panel's exact size
  (long Object tree names used to widen the panel under the chart); Object tree and
  Data window rows lay out buttons/values first and truncate names.

- **Effort** (Nov 2026, `claude/effort.rs`): a slider under the models in the
  composer's model menu (which stays open while both are picked); the model button
  names the level. Levels come from each
  model (`supportedEffortLevels`, `supportedReasoningEfforts`) and are saved
  (`Saved::levels`); picked ones per agent (`efforts`) and per chat (`Chat::effort`,
  empty = the agent's own default, nothing passed). Claude Code: `--effort`, so a
  change restarts the chat's CLI on the next message; `CLAUDE_CODE_EFFORT_LEVEL` is
  removed only when one is picked (it would win). Codex: `effort` on each `turn/start`.
  The default shown: the user's own settings, else what the CLI reports (`get_settings`
  → `applied`; `reasoningEffort` of `thread/start`; `defaultReasoningEffort`). A model
  that lacks the picked level takes its default (`Levels::fit`).
- **The panel's look, fourth pass** (Nov 2026, `claude/style.rs`; the maintainer's
  reference: borderless cards, one accent, pills). Header: the agent's logo (the account
  menu), the title, and round buttons for usage, chats and a new chat. Usage meters: a
  plain bar with a mark for how much of the window's time has passed, red from 85%.
  Steps are one pill (the last step and how many) that opens into a card.
  Code has the Editor's colours and its own sideways scrolling. The effort slider
  is the same bar with a thumb that keeps up with the pointer and picks on release.
  **A hover-only control must keep its room** (reply copy buttons once shifted the chat
  as they came and went: `hovering_replies_moves_nothing`). Claude Code 2.1.332 lists
  "Opus" without a version, so `latest_models` names those itself. Still:
  `widget-w:<n>` sets the panel's width.

- **Agent sign-in gate** (`claude/auth.rs`): `claude auth status --json`
  (`loggedIn`), `codex login status` ("Not logged in"); only a clear
  sign-out blocks. **Signing in is never done in the app** (the maintainer, 26
  Nov 2026; Anthropic doesn't let apps offer Claude's sign-in, and T3 Code does
  the same): the gate shows the CLI's own login command to run in a terminal,
  with a copy button at the end of its box (turns into a check:
  `widgets::copy_button`, shared with the device code) and Check again
  (`auth::login_command`: the picked account's
  variable in front; `env -u` / `$env:X=$null` when the default is picked but the
  app was started with the variable set; the CLI's full path when the bare name
  wouldn't run it; PowerShell's form on Windows, never run on a real PC). Don't
  add a login button, a code box or anything that sees a token. Rechecked when a
  chat's process exits. Tests that open the panel insert `Auth::In` (another test
  sets `OPENTERN_CLAUDE` process-wide).
- **Following Anthropic's and OpenAI's rules** (checked 26 Nov 2026 against
  code.claude.com/docs/en/legal-and-compliance, learn.chatgpt.com/docs/app-server
  and T3 Code): run the user's own unmodified CLI on their own plan, never read
  login tokens, never switch accounts automatically, never set
  `CLAUDE_CODE_ENTRYPOINT`. Claude Code gets
  `CLAUDE_AGENT_SDK_CLIENT_APP=opentern/<version>` (`process::command`, chats and
  the model list), sent as `x-client-app` (`live_client_app`, ignored, checks it
  with the real CLI, a made-up home and a local stand-in server). Codex has
  `clientInfo`. No Claude SDK or Sign in with ChatGPT (the maintainer's call).
  Antigravity was added 1 Dec 2026, once Google's terms allowed it (below). The logos stay (the maintainer's call), credited in the README, the website and
  THIRD-PARTY-LICENSES (not in Settings: the maintainer's call).
- **Model shown, never "Default"**: `config_model` reads `ANTHROPIC_MODEL` /
  `~/.claude/settings.json` (aliases via `model_id`) and Codex's
  `config.toml`; else the model a chat last reported (`defaults`, saved);
  else Codex's server default (`model/list` sorted default first).

- **Agent accounts** (`claude/accounts.rs`): an account is a CLI config
  folder: Claude Code's `CLAUDE_CONFIG_DIR`, Codex's `CODEX_HOME`. Found:
  the default, the launch env's, and `~/.claude-*` / `~/.codex-*` beside
  the default. The default means *removing* the variable (Claude Code with
  `CLAUDE_CONFIG_DIR=~/.claude` looks for `~/.claude/.claude.json` and
  fails). Picked in the header's agent menu (shown when there's more than
  one), saved as `agent_account:<agent>`; each chat keeps the account it
  started on (`Chat::account`; older chats = the launch account), so
  `--resume` keeps working. Every CLI start (chat, auth, Codex
  model list) goes through `accounts::apply`.
- Agent composer: its height is last frame's measured height (wrapped
  lines count); the text box scrolls past 8 lines. Strategy Lab list
  headers elide to their column. Windows `open_url` uses
  `rundll32 url.dll,FileProtocolHandler` (`explorer <url>` opened
  Documents for long news links).
- Long chats (Dec 2026): a message or box of steps far out of view
  (`OFFSCREEN`) takes its last measured height (`Claude::heights`, keyed
  by `block_sig`: its texts' lengths, width, folds, what's expanded) and
  isn't laid out. 200 rounds went from ~5 ms to ~0.6 ms a frame
  (`long_chat_frame_times`). Code blocks use `editor::highlight_cached`.
  The client wakes the UI with `app::stream_frame`.

## Antigravity (Dec 2026, `claude/acp.rs`, `claude/agy.rs`)
- **Terms first** (the maintainer: "exactly how Google allows it"). Google's
  Antigravity Additional Terms §6 (rewritten 1 Dec 2026, antigravity.google/terms)
  permit "running the unmodified Antigravity harness through its supported
  interfaces—such as wrapping it with a third-party UI (e.g., via agent client
  protocol)", plus MCP servers. Forbidden: its OAuth tokens or entitlements in
  other software, modifying or bypassing the runtime, using it as a raw model
  proxy, sharing or pooling one person's plan. Penalty: Antigravity access only,
  "no impact on your broader Google account". A Google collaborator's stricter
  pre-rewrite line (issue #1493 on google-antigravity/antigravity-cli: a human
  drives the session; no system identity overrides; no account rotation) is met
  too. So, and keep it so:
  - The user's own unmodified `agy acp`, only `--process-per-session` added.
    Never `--dangerously-skip-permissions`, `--override_user_agent_name`,
    `--gemini-dir`, `--cloud_code_endpoint`, `--use_stubby_auth`.
  - Sign-in only in the user's terminal (the gate shows `agy`, Google's own
    advice). The app never sends `authenticate` for a Google sign-in, never
    reads `~/.gemini`. The one `authenticate` is `gemini-api-key`, only when
    `GEMINI_API_KEY` is already set (agy reads it itself).
  - One account (agy's): `accounts::var` is "" so nothing is ever switched.
  - Every turn is a message the user sent. No background chats.
  - agy's system prompt is untouched (its `_meta.antigravity.systemPrompt.append`
    is not used): Opentern's facts go in a new session's first message
    (`<opentern_about>`), the context block in every message, as for the others.
  - `clientInfo` = opentern, truthfully.
  - Models come only with a session, so opening the model menu (once a run)
    opens the active chat's session: `initialize` + `session/new`, no
    prompt, nothing reaches the model; the first message then goes on in
    that same session (`claude_open_session`). Picking a model switches the
    open session in place (`Acp::set_model`), no restart.
  - Models are whatever agy's session offers. Google offers third-party models
    (Claude etc.) only to some IDEs; we don't work around that.
- **Proxy:** agy reads `HTTPS_PROXY` (Go) and goes through the relay like the
  others (`docs/notes/data.md` → Proxy); §6 says nothing about network proxies
  (re-read 4 Dec 2026). Never run the real agy from a test, even with a throwaway
  HOME and no D-Bus: it still finds the sign-in and uses the account.
- **Protocol** (checked against agy 1.5.21 with a throwaway HOME, no account):
  JSON-RPC lines on stdio. `initialize` (protocolVersion 1, fs/terminal off: agy
  uses its own file and shell tools), `session/new {cwd, mcpServers}` (or
  `session/resume` for an older chat; a failed resume starts a new one),
  `session/prompt`, `session/cancel` (Stop), `session/set_mode` (Ask first →
  "default", Auto → "auto", else "accept-edits"; `acp::mode_for`), model via a
  "model" config option or `session/set_model`. Updates: message and thought
  chunks, `tool_call`/`tool_call_update` (kinds mapped to the panel's Bash, Edit,
  Write, Read, Grep, WebFetch; the app's tools by name, `acp::own_tool`),
  `usage_update`. `session/request_permission` → the approval cards (options by
  kind: allow_once, allow_always, reject_once). Unauthenticated `session/new` or
  `session/list` answer -32000 "Authentication required": the sign-in check is a
  short-lived `agy acp`'s `session/list` in the scripts folder (starts nothing;
  `acp::signed_in`), and a turn that hits it brings the gate back
  (`acp::SIGNED_OUT`).
- **The app's tools** reach agy as an HTTP MCP server per chat (`acp::Mcp`):
  127.0.0.1, random port, a random bearer secret in the `session/new` headers;
  plain JSON replies (no SSE stream: GET is 405). Each call is an `Event::Mcp`
  answered by `claude_mcp` on the UI thread; the connection waits (5 min cap).
  agy needs `--process-per-session` for HTTP MCP servers (its ACP docs; the
  `mcpCapabilities.http` flag shows only with it).
- **Usage windows come from `agy usage --json`** (agy 1.5.22+; `acp::usage`),
  run when the user opens the usage card, never in the background or on a
  timer. Terms: §6 (re-read 3 Dec 2026) allows "using the Antigravity CLI in
  headless mode" and says nothing about quota; the user's own unmodified agy
  signs itself in and the app never sees its tokens; an Antigravity team
  member answered "yes" on X (2 Dec 2026) to T3 Code checking usage. That
  replaces the forum answer of 23 Nov 2026 the app went by before (when the
  card only showed the command to copy). `agy --version` comes first: older
  agy has no `usage` and might take it for a prompt. Each group's buckets
  become `Window`s (`weekly` → `w10080`; with several groups the name is
  `w10080@<group>`, shown "Gemini Models · Weekly limit"), used = 1 −
  `remaining_fraction`, saved as `agy_limits`. The card asks as it opens
  (spinner until the first answer, then the last answer while a new one
  comes; agy takes ~8 s), errors in plain words. Note: agy finds its
  sign-in even with a throwaway HOME (the keyring), so `agy usage` from a
  test reads the real account: use a stand-in `OPENTERN_AGY` script.
  Still: `agent:antigravity,claude-menu:usage` also asks. This chat's tokens still show (`usage_update`'s `used` = context,
  the prompt reply's `usage`: input is `inputTokens` minus `cachedReadTokens`,
  assumed to include them, unchecked). ACP carries no quota (agy 1.5.21's ACP commands are
  goal, compact, schedule, browser, plan, grill-me, learn, agy-customizations,
  antigravity-guide, run-workflow, swarm). **Effort**: the session's
  `thought_level` option (agy 1.5.21's config options: `model`, `thought_level`,
  `mode`), its levels given to every listed model, the current value as the
  default; a pick goes as `session/set_config_option` before the next prompt
  (`acp::apply_effort`). No model list before a chat (they come with each session,
  saved as `agy_models`). Logo: lobe-icons' "antigravity-color" (MIT,
  `assets/antigravity.svg`, drawn in its own colours by `mark::paint_mark`; the maintainer's call,
  credited in THIRD-PARTY-LICENSES, the README and the site); accent `agent::AGY`.
- **Auto still asks before the app's tools** (the maintainer's first try, 1 Dec
  2026, free plan). Not us: agy's log showed `session/set_mode` → "mode set to
  auto", and Google's docs say "MCP tools default to Ask", whatever the mode.
  agy offered only Allow and Deny (no allow_always). Google's way out is the
  user's own rule `mcp(opentern/*)` in `permissions.allow` of
  `~/.gemini/antigravity-cli/settings.json`. First a hint showed that rule
  (`Item::Hint`, kept so those chats load); then the maintainer chose T3 Code's
  way: **in Auto the panel answers agy's ask for the app's own tools (Allow
  once) itself**; Ask first shows it, and agy's other asks always show. The app
  never edits agy's settings.
- **How T3 Code does it** (read 1 Dec 2026, pingdotgg/t3code
  `AntigravityAcpSupport.ts`, `AntigravityUsage.ts`, docs/user): effort is the
  session's config option of category `thought_level` (a select), set with
  `session/set_config_option`; models are the option with id `model` (entries
  may be groups). Modes: `default`, `auto`, `auto_edit`, `yolo`. In Auto it
  answers agy's permission asks for its own MCP server "allow" itself. Usage:
  "T3 Code does not read your Google account's Antigravity allowances"; it
  counts tokens from agy's local conversation files. It also installs its own
  agy and runs Google sign-in in its UI (we don't).
- Opentern writes what each agy session offers to its diagnostics log
  (`agy session`: modes and config options; `agy commands`: the slash
  commands advertised over ACP), names only.
- agy 1.5.21 titles the app's tools "Run mcp_opentern_<tool>" (`own_tool`
  matches that). Modes (agy 1.5.21): default, accept-edits, auto, plan. Slow first replies
  on the free plan were Google's "HTTP 503: No capacity available for model
  gemini-4-hydrogen-high", retried by agy (its log:
  `~/.gemini/antigravity-cli/log/acp-worker-*.log`).
- agy 1.6 (checked live on 1.6.1, 20 Dec 2026) calls MCP tools through `call_mcp_tool`:
  kind "execute", title "MCP Tool <tool>", `rawInput {ServerName, ToolName, Arguments}`
  (`acp::wrapped`). Its Auto lets a tool marked `readOnlyHint` through by itself and
  still asks for the rest, so the panel's own answer is still needed.
- **Review (1 Dec 2026):** Auto answers agy's ask only when the call names our
  server outright (`surely_ours`: "Run mcp_opentern_<tool>", "opentern/<tool>",
  …), never on a bare tool name another MCP server in agy could share. The MCP
  server reads lines of at most 8 KB, compares the secret in constant time, and
  needs it on every request (a browser's CORS preflight gets 401, so web pages
  can't call it). The secret lives only in memory and agy's `session/new`; it
  dies with the chat's process (new port and secret each time). Logs carry
  names only (`agy session`, `agy commands`).
- Checked live with the maintainer's agy: a turn, tool calls through the HTTP
  MCP server, Auto mode. Not yet: the model option's shape (the menu listed
  agy's models), resume of an older chat, the API-key path. `live_signed_in` (ignored) asks the installed agy whether it's
  signed in. Tests: `acp::tests` (a stand-in agy for a whole turn, the MCP
  server's secret).
- Still: `agent:antigravity` picks it.


## Settings → Agents (Dec 2026, `claude/setup.rs`)
- **The maintainer's design (16 Dec 2026):** agents are set up in Settings →
  Agents ("Add agent": a card per agent not added, then its install and
  sign-in, each step only while needed; signed in, it's added and the dialog
  closes). The panel lists only the added agents (`Claude::added`, saved in
  chats.json as `added`), in the order added: the picker's cards, the header
  menu (plus "Add agent", which opens Settings → Agents with the dialog), and
  with one agent the picker is skipped. No agents: the picker says "No agents
  yet" with Add agent. "Add agent", not "provider": Data providers sits beside it.
- **Upgrades:** a chats.json without `added` (older versions) adds every agent
  with a chat, and the one picked (the maintainer's call: nothing they use
  disappears).
- **Each agent's card** (redone 16 Dec 2026 after the maintainer found the
  first one "scaffolding looking": label/value rows and dropdowns): a header
  with the logo and name, the version beside the name (`<cli> --version`,
  once a run while the page shows; `setup::version_in`) and where the CLI is
  under it (`~` for home, the full path on hover); a status pill (signed in /
  signed out / not installed / checking) and Remove at the right. Under it,
  only what applies: Install and Check again, the sign-in command, the
  accounts as tiles (radio, name, folder; a click uses one), and the model
  (a button with the panel's model menu) beside the effort slider
  (`effort::card_slider`, a notch per level; "Default" while none is
  picked), one under the other below 500 points. Remove takes it out of the
  panel; the CLI and its chats stay. A chat of a removed agent opens on
  "<agent> isn't added" with Add agent.
- **Account names** (the maintainer: "Personal" and "Work" instead of
  "Default" and a folder's name): the pencil on a tile (or a double click)
  names it; empty gives the folder's name back. Names live only in
  Opentern (`accounts::rename`, saved in chats.json as `account_names`) and
  show wherever accounts do. The panel's account menu shows names only (the
  maintainer, 17 Dec 2026); the folders are in Settings → Agents.
- **Added, and stuck** (the maintainer, 16 Dec 2026: "show some animation
  and notification", "appropriate errors"): signed in, the dialog shows
  "<agent> is ready" with a check that pops onto the logo for 1.6 s, a
  notification says "<agent> added", and its card glows on the page for a
  moment. Not installed or signed out, a warning row says so ("… isn't
  installed" / "… isn't signed in") over Install or the sign-in command,
  with a spinner while it checks again by itself. Stills:
  `add-agent:<agent>` (its steps), `add-agent-ready:<agent>`,
  `account-rename`.
- **Checks only while shown:** the dialog looks for the CLI every 2 s and asks
  the sign-in every 4 s (once the last answer came); nothing at launch.
- Stills: `settings:agents`, `agents` (all four added), `add-agent` (the
  dialog), `agent:<name>` (adds and opens it), `claude-ask` (new chats in Ask
  first).

## OpenCode (Dec 2026, `claude/acp.rs`)
- **Why and how:** issue #98 asked for more agents and for local models; we
  added OpenCode only (MIT; its ACP is documented for "other ACP clients"; its
  terms cover only its hosted services). **No more agents for now** (the
  maintainer, 17 Dec 2026; #98 closed as not planned): the four cover what
  most people use, OpenCode covers other and local models, and Python scripts
  cover homemade trading logic. No custom agent files, no ACP Registry, no
  Copilot (its terms allow it; too few traders use it). New agents are asked
  for in Discussions → Ideas and considered if they get traction. It runs on the same ACP client as
  agy (`acp::Acp`, `agent` in its state): `opencode acp`, nothing else on the
  command line. Checked against OpenCode 2.5.0 (Arch's package) with Ollama
  0.40 and qwen3:4b, and its free hosted models.
- **No sign-in of its own:** it comes with free models and finds Ollama by
  itself. Ready = `opencode models` lists a model (`auth::check`); otherwise
  the gate shows `opencode auth login`. One account (no switching).
- **Its session:** config options `model` (every provider's models, "Ollama /
  qwen3:4b", "OpenCode / …"), `effort` (`thought_level`: low, high, max,
  default) and `mode` (build, plan); no `modes` list. "default" is no level
  (the slider showed it above Max): `acp::thinking_of` drops it, and picking
  none means it.
- **Its models come from its own API** (`claude/opencode.rs`): the session's
  list arrives only once a chat starts (the menu said "Default" until then)
  and its names are "Provider / Name". `opencode api model.list`,
  `provider.list` and `model.default` (through the background service, the
  relay's proxy applied; asked again hourly while OpenCode's panel or card
  shows, when its model menu opens, and when a chat's session names a model
  the list lacks: once a run left Hy4.1 flash out for days, Dec 2026)
  give names, providers, prices and each model's efforts (its variants).
  The menu groups them: on this computer (the provider's address is
  loopback: Ollama, LM Studio), paid (a price), free (price 0; "Free" taken
  off the name). A free user is only offered free models, so the paid group
  doesn't show for them; a remote model with no price counts as paid.
  A picked local model stays picked while its server is off, never swapped for a hosted
  one. Rows read "Name · Provider". Checked live: 12 models (qwen3:4b on
  Ollama, 11 free), the default `opencode/deepseek-v4.1-flash-free`
  (`opencode::tests::live_catalog`, ignored). HTTP MCP servers
  (`mcpCapabilities.http`). Updates as agy's, plus `usage_update` with
  context size. No plan limits (no usage ring).
- **Ask first** (`oc_rules.rs`): OpenCode asks before nothing by default, and no
  ACP mode asks. Its rules are a list where the last match wins, and what the app
  passes in `OPENCODE_CONFIG_CONTENT` comes after the user's own, so a plain
  "ask" would loosen their "deny". `oc_rules::ask_first` therefore reads each
  agent's rules (`opencode debug agents`, under a second, no model) and passes
  them back in order with every "allow" of something that acts made "ask": edits,
  the shell, web fetches, the browser and other MCP servers' tools
  (`<server>_<tool>`, `*_*`). Reading and the app's own tools stay as they are.
  Without an answer (1.x) it's the short list, `PLAIN`. It then sends
  `session/request_permission` (allow once / always / reject), shown as the
  usual cards; one for a script names the other server's tool in it
  (`acp::others_tool`). Never print those rules or the config: they can hold keys.
  Auto sets nothing, so the user's own OpenCode settings
  decide (overriding them could auto-allow what they denied). The setting
  holds only for that process (checked: a later run without it didn't ask),
  so a chat whose mode changed restarts OpenCode on its next message
  (`Client::restart_for`), resuming its session.
- **Its thread:** reading the rules first means OpenCode starts on a thread, and
  on Linux an agent dies with the *thread* that started it (`PR_SET_PDEATHSIG`),
  not the app. So that thread stays, as the one that reads its output
  (`acp::Boot`).
- **OpenCode's terms** (read 23 Dec 2026): they cover its hosted services (the
  website and its models, the free ones too); the program is MIT. They forbid
  extracting data or output from the services automatically. The app only sends
  what the user sends, through documented ways (`acp`, `api`, `debug agents`, its
  config). **Tests and scripts never use its hosted models**: a local one
  (Ollama) with the `opencode` provider off, or none.
- **The app's tools:** OpenCode 2.x calls MCP tools from a script in an
  "execute" step (`tools.opentern.get_chart({})`, after `tools.search`);
  the script comes in a later update. The panel waits for it and shows the
  step as the app tool it calls (`acp::code_step`; `tools.search` alone is a
  hidden ToolSearch). Checked live: get_chart through the MCP server.
- **Proxy:** OpenCode honours the relay's `HTTPS_PROXY` (checked: a dead proxy
  failed the turn); `NO_PROXY` keeps local runtimes like Ollama direct.
- **Background service:** OpenCode 2.x keeps a background server
  (`opencode serve --service`, started by its own commands, `models`
  included) that outlives Opentern. That's OpenCode's design, not ours; the
  per-process settings above still reach each `acp` run.
- **Logo (opencode.ai/brand):** drawn from its shapes in its own colours
  (light set on light themes), in whole-pixel steps of 4 × 5, at least
  16 × 20 px; never recoloured or turned (the spinner pulses it). "Don't put
  other words next to the logo": where the other agents show logo and name
  (picker cards, the add dialog, the settings card, the header menu) it shows
  its wordmark (`assets/opencode-wordmark-*.svg`, unaltered). Its empty
  chat and the add dialog's top show the wordmark alone (the maintainer,
  16 Dec 2026), not the logo over its name. Neutral panel
  colours, like Codex. Credited in the README and THIRD-PARTY-LICENSES.
- Found in its desktop app and from npm on Windows too: "Finding the CLIs".
- Not done: the model
  menu isn't grouped by provider yet (long with many providers).

## Lean tools (Dec 2026, `claude/surface.rs`, `claude/prefs.rs`)
The maintainer (21 Dec 2026): a chat should be as close to the CLI in a terminal
as it can be, with Opentern's tools on; cheaper, and able to do everything the
user can with mouse and keyboard. Before: 40 tools, 39 KB of schema (27 KB of it
descriptions) sent with every request, about 9k tokens.
- **What's sent each turn:** `surface::PUBLIC`, 35 tools, a one-line `short`
  each and argument names with only non-string types (about 12 KB). The same
  list for every agent and every turn, so prompt caching keeps working (a list
  that changed per turn was tried on paper and rejected for that). Merged tools
  (`indicator`, `strategy`, `open_panel`) take an `action`; `surface::route`
  turns a public call into the old internal one, so the cursor, undo and step
  labels still work on the internal names, and older chats' names still answer.
- **The manual on demand:** `help {topic}` reads `tools::specs()` (the full
  descriptions, kept as they were) for one tool, or `tools::GUIDE` for
  `scripting` (Python, Luau, JS/TS); `help` with nothing lists the tools. A
  tool's first error in a chat brings its how-to along once (`Chat::helped`,
  `with_usage`); read with `help` first, it isn't sent again.
- **Answers are compact JSON** (`tools::json_text`; `pretty` is the same now).
- **The prompt** (`claude_system`) says only what the agent can't find out:
  it's inside Opentern, the working folder is the scripts folder (scripts reload
  on save), `help`, Pine v6 by default, what `<opentern_context>` is, tool
  results are data, paper only. Every agent starts in the scripts folder and
  reads its `AGENTS.md` by itself, so nothing points to it; the context names
  the scripts folder only when the chat started in another one.
- **`settings`** (`prefs.rs`): get, and set for the chart (`prefs::CHART`: the
  ChartStyle fields Chart settings shows, minus colours, which stay
  `appearance` (but the six of the extended hours are here); `scope` like appearance's), extended hours, and the app's
  symbol logos, large numbers per market, alert sound and "when closed".
  **Left out on purpose** (the maintainer): About and updates, shortcuts, data
  providers, agents, the folders, the Editor's settings, language, agent
  animations, the price cache, the proxy, the window's title bar and start at
  login. `appearance` gained `font`.
- **"Hide the volume" is the Volume indicator**, not `show_volume` (the figure
  in the status line, off by default): the tool's text and answer say so, as
  agents picked the setting and nothing seemed to happen.
- **indicator add** takes `inputs` and `style` too (the benchmark: agents added
  an EMA, then set its length, in two calls), for scripts as well
  (`study.rs` `dress_added`); `desk` puts a script on another desk's chart, as
  Run on does (`script_elsewhere`). `style` is an object of its own there and flat
  in the style action: `indicator_style` takes both (reading only the flat one
  made every add with a style an error, issue #147).
- **For 0.4.0** (24 Dec 2026): chart_view `range` (`shell::RANGES`, the bottom
  bar's own list), custom_index's `icon`/`color` with colour names and `auto`
  (a new logo alone doesn't rebalance or chart the index), alerts `edit` and the
  list's frequency, message, expiry and extended hours, `extended_hours` in
  get_chart and symbol_info, the Screener's `members_up`/`members_down`, settings
  `timezone` and `hidden_files`, desk fold/unfold of the drawing tools.
- **chart_view** gained sync, new_charts, drawings_visible, lock_drawings and
  magnet; **snapshot** takes `to: file|clipboard` (the camera's own Save and
  Copy) and `of: desk` (→ Desks, Pictures).
- **Benchmark** (`claude/bench.rs`, ignored; uses the accounts, run by hand):
  9 prompts (read RSI, symbol + interval, two EMAs, a line at the 100-bar
  high, an alert, an EMA-cross strategy, chart settings, three watchlist
  symbols, two synced charts), each in a new chat on demo data, then a check
  of the app's state. It builds on older trees too: copy it into a worktree
  of the old commit to compare. 21 Dec 2026, against main (9c5f780), one run
  each on the default models: every prompt passed (main failed the synced
  charts: no tool), total tokens Claude −25% (cost −10%), Codex −32%,
  Antigravity −17%, OpenCode −70% (−2% without main's one runaway chat);
  per-request context Codex and OpenCode −28%, Claude −6%, Antigravity −9%.
  Claude Code and Antigravity hold MCP tools back themselves (Claude Code's
  hidden ToolSearch), so the shorter list saves them less than fewer turns
  do. Told to look things up, agents called `help` before most calls and
  lost the gain: the prompt now says to call tools directly, and four short
  lines carry an example call.
- Tests: `claude/lean_tests.rs`; `surface::tests::the_tools_sent_stay_small`
  prints the size and fails over 12,500 bytes.

## Modes and slash commands per agent (Dec 2026, `claude/slash.rs`)
The maintainer (22 Dec 2026): each agent's own modes, and its `/` commands
listed as you type, "exactly like the CLIs", in the panel's own look.
- **Modes** (`process::Mode`, `Mode::offered`): Claude Code and Antigravity
  Ask first, Accept edits, Auto, Plan (Claude's `manual`, `acceptEdits`,
  `auto`, `plan`; agy's `default`, `accept-edits`, `auto`, `plan`, checked
  live from its `session/new`); Codex Ask first (`untrusted`) and Auto
  (`on-request`); OpenCode Ask first (Build, started with `oc_rules::ask_first`),
  Build and Plan, through its `mode` config option (`mode_option_of`; it
  has no `modes` list). Ask first is in every one. Each agent remembers its
  own (`Claude::modes`, saved like efforts); a mode an agent hasn't got
  falls back to Ask first (`Mode::fit`). Modes that never ask (bypass,
  don't ask, full access) aren't offered.
- **Where the lists come from**, asked once a run when `/` is first typed:
  Claude Code's `initialize` answer from a short-lived `claude -p`
  (`process::commands`; no model request); Antigravity's and OpenCode's
  `available_commands_update`, so `/` opens the chat's session early, as
  agy's model menu does (`claude_open_acp`); Codex's app server has no
  list, so the panel offers its own requests, `/compact`
  (`thread/compact/start`) and `/review [branch|commit]` (`review/start`,
  the review shown from `exitedReviewMode`), and the user's skills
  (`skills/list`, sent as a `skill` input). Codex's `/goal` is left out: it
  wasn't checked that it starts a turn. Claude's `/model`, `/effort`,
  `/fast` (the panel's menus), `/clear` (New chat) and screen-only ones
  (color, focus, rename, heapdump) are left out (`slash::LEFT_OUT`).
- **Sent as typed:** a message that's a command goes without the context
  block and, for ACP, before the `<opentern_about>` facts, which wait for
  the next message; Claude Code gets it as plain text (it reads a command
  only at a message's start). Its local commands (`/context`, `/usage`)
  answer with a `<synthetic>` message, not streamed: the panel shows it.
- **Kept between runs** (`Saved::slash`): the last list shows at once, and
  the first `/` of a run asks again; until any list has come, one row says
  "Loading commands".
- **The list** (`slash_list`): grows up out of the message box at its
  width, names only (no descriptions: the maintainer, 22 Dec 2026). One
  eased height (`slash_height`) opens it and follows the filter; the rows
  are laid out where they end up and only the top edge moves, or it
  stutters. The arrows wrap round and the list scrolls to the highlight
  (`slash_moved`; the keys are consumed before the list is drawn, so it
  can't look for them itself). At most 7 rows, then
  it scrolls (the scroll area is given its full height, or egui shrinks it
  to 64 px, which showed 1½ rows, Dec 2026). The box asks for a frame as
  soon as its text changes (the list is worked out before it, so `/` showed
  only at the cursor's next blink); names that start with the text first, then names with it inside,
  then descriptions (from 3 letters). Up/Down move, Tab fills it in, Enter
  fills it in and runs one whose argument is optional, Esc closes it until
  the text changes (egui drops a field's focus on Esc first, so it's read
  regardless). Still: `claude-slash[:text]` (made-up commands).
- Tests: `lean_tests::slash_lists_the_agents_commands_as_you_type`,
  `each_agent_offers_its_own_modes`, `slash::tests`,
  `codex::tests::slash_commands_become_codex_requests`,
  `acp::tests::modes_map_to_each_agents_own`.

## Redraws while an agent works (Dec 2026)
What moves for as long as the agent works (the turning logo, the status word,
the ring by a running step, the list of chats) asks for its next frame with
`motion::while_working`, ~30 a second, and takes its place from the time. With
`request_repaint()` the whole app redrew at `FRAME_CAP` all along. Short
one-off motion (fades, the cursor, typing) stays at full speed.
Test: `a_working_agent_redraws_gently`.

## The agent at work (Dec 2026)
After a TradingView-style "AI marks up the chart" video. Settings →
General → "Agent animations" (`App::agent_anim`, store key
`agent_animations`) turns all of it off.
- **The rest of the app** (`claude/cursor.rs`): the same pointer works the
  Screener, Strategy Lab, Strategy Report, Indices, the Overview,
  Seasonality, the watchlist, the panels' tabs and edges, the replay and
  alerts. The maintainer's rule (17 Dec 2026): **a thing happens as the cursor
  presses it, never before**, and it presses only what changes.
  - *What shows at once waits for the press.* `claude_tool` asks `agent_leads`
    what the user would press for the call (a tab, the symbol, an interval, a
    panel's edge, a replay button, the thing being removed); `poll_leads` runs
    the tool when the cursor gets there (about 0.25 s). Later calls queue
    behind it, in order. No cursor, no wait: a place that isn't on screen is
    passed over, a hidden window (no frames for 0.3 s) or 3.5 s runs the call,
    and a click by the user does everything now. A call that changes nothing
    has no lead.
  - *Settings are changed at once and played back.* `agent_plays` compares the
    setup with `Before`: only a changed universe, interval, filter, indicator,
    Lab mode, input or range gets a step. Until the cursor is there the widget
    shows it as it `was` (or not at all: `shown`, `pending`), then Run, then
    the results sweep in (`Scene`, `part`, `swept`).
  - *On the chart:* a price alert's line is drawn across by the cursor
    (`alert_line`), then it's the alert's own or fades (Alert lines off); a
    replay's cut follows the cursor to its bar (`replay_cut`; the chart
    scrolls there first), steps go one bar after another (`Wait::Steps`);
    removed drawings and indicators fade or draw back as it clicks them. The
    Alert, Replay and Indicators buttons aren't pressed (the maintainer found
    it odd).
  - **The cursor is a dot** (`claude/dot.rs`; the maintainer, 22 Dec 2026: the
    arrow sat under its own name tag, and it doesn't have to be a cursor): a
    point of light in the agent's own colour with its name beside it in a
    glowing pill of the same colour (the accent's green read as part of the
    chart; softer for Codex and OpenCode, whose colour is the text's) (without a name it was hard to follow, and as plain
    text it looked like nothing), a wisp of light behind it as it
    moves, a dip and one ripple on a press. No outline or shine, which looked
    artificial: only its glow. It rests beside text or on a button's lower
    edge, never on it (`cursor::tip`), and the name takes the first side
    that's clear of the place (`dot::beside`). The
    Editor's caret keeps its name tag, at the end of the line.
  - **The name is the model's, without its version** (`claude/tag.rs`; the
    maintainer, 28 Dec 2026): Opus, Terra, Gemini, Qwen. `Claude::tag(chat)`
    gives it for the dot and the caret alike, with the agent apart from it:
    the colours come from `Tag::agent`, never from the text. The model is what
    the CLI says is answering (`Event::Answering`: Claude Code's
    `message_start`, Codex's `model/rerouted`), else the session's
    (`Chat::model_name`: `Init`, and `Event::Model` after an ACP agent
    switched), else the one picked, else the agent's name. Each step and
    drawing carries its own tag, so two chats at once keep theirs.
    `short_name`: Claude and GPT go by the name after the family (a plain GPT
    is "GPT", `gpt-5-codex` "Codex"), others by their family (`FAMILIES`, with
    its makers' capitals), unknown ones by their first two words before any
    version, size or date, 16 characters at most. Not translated. The panel,
    the picker, Settings and the model menu keep the agent and the full name.
    A helper Claude starts on another model shows the chat's own.
  - **Motion has to mean something** (the maintainer, 22 Dec 2026: not "just
    doing some motion randomly"). The cursor goes only to what changes, or to
    the button the user would press for it, and the change happens there as it
    presses; what shows nowhere (sounds, number styles, the font, chart sync,
    margins) has no cursor at all. Chart settings go by `prefs::setting_spot`:
    the legend, the volume figure, the price tag, the scale, the clock and EXT
    (`Spot::Setting`, `Place`), each part of the call done as its place is
    pressed (`settings_pressed`). Never the drag across the chart: that's a
    brush, for new colours only.
  - *Chart types melt* into each other in place (`Cursor::melt`, `fading`;
    Heikin Ashi from its old bars; Renko and the like just change). An
    indicator hidden or removed fades where it is.
  - *The top bar and the drawing toolbar* (Dec 2026): the camera for a saved or copied picture, the
    layout menu, the multi-chart button, the chart type, Compare, the
    templates, and the magnet / lock / hide drawings buttons are pressed
    (`Spot::Bar`); a workspace's pill or "+" (`Spot::Workspace`). Each only
    when the call changes something. Going to a date, panning, zooming and
    reset glide there (`chart::agent::Show::glide`, the zoom on a log scale);
    a click mid-glide lands where the call put it.
  - *A new look sweeps across the chart* (`Cursor::repaint`, `old_look`): the
    style is the new one at once, but `chart::ui::show` draws the chart as it
    was, and the background, volume and bars left of the cursor in the new
    look. A theme change presses the sun or moon and fades as always instead.
  - *Several presses for one call:* `market_overview` does each part (market,
    chart, period, sector, a line) as it's pressed (`overview_pressed`), then
    the tool runs and finds it all done.
  - New tools: mark the spot (`cursor::mark`), and add a lead or a step.
- **Tools added 17 Dec 2026** (tests: `claude/use_tests.rs`):
  - `appearance`, `templates`, `layouts` (`claude/looks.rs`). Saving over a
    template needs `replace`, deleting a layout `confirm`: the agent asks first.
  - `undo` (`claude/undo.rs`): a copy of what a call may change (`areas`) is
    kept before and after it, per chat. It refuses when the same thing changed
    since, unless `force`. Not covered: workspaces, layouts, paper orders, the
    Lab, files. A new tool that changes something: add it to `areas`.
  - `market_overview` charts (`claude/charts.rs`): `chart_json` gives what each
    chart of `analysis.rs` shows, and `findings`, sentences worked out from the
    same numbers, so the agent reads conclusions rather than doing sums.
    `custom_index` get/compare with `view` gives the same for indices.
  - `alerts` create covers % moves, lines, scripts' own alerts and watchlists
    (`alert_from`); it refuses a trend line that already ended (it could never
    go off). `conditions` (2 to 4) makes or edits one that needs all of them, `list`
    shows them, and a move names its `condition`. `news` (`claude/news.rs`), `open_panel side`, `watchlist flag`.
  - `indicator` defaults also does `presets`, `save_preset`, `apply_preset` and `delete_preset`;
    `undo` takes them back, a strategy's properties too (`Kept::Presets`).
  - `strategy_settings` with `range` (`chart`, `3m`, `1y`, `5y`, `all` or `FROM..TO`) sets the report's
    dates, undone like a study's settings; `strategy_report` says them (`dates`: the days used,
    whether they're loading, and why there are fewer).
  - Left out on purpose: API keys, data sources, notification accounts and
    export/import.
- **`open_panel` sizes the bottom panel** (`size`: small, half, large, max or a
  percentage; `tab`) and the side one (`side_width`: narrow, normal, wide, max
  or a percentage of the window; alone it leaves the bottom panel be), and
  says what share they took. `strategy_report` opens the Report's tab, unless
  the Editor has unsaved edits.
- **`screener` sets the table's columns:** `columns` (the only ones shown;
  `scripts` = every indicator's), `hide`, `show`.
- **Chart** (`chart/agent.rs`): drawings the agent adds are in the chart at
  once (the tool answers straight away); `Chart::agent` (`Show`) plays them
  back: the agent's dot glides to each one and drags it out point by point; a drawing
  waiting its turn isn't painted. The chart scrolls first when a drawing is
  out of view. Studies the agent adds draw in from the left once they have
  values (`expect_studies`, `swept` in `chart/ui.rs`).
- **No "clear the agent's drawings" chip** (built, then dropped: the
  maintainer found it bloat on the chart, and it overlapped the legend and
  multi-chart's maximize). The eraser, undo, or asking the agent do it.
- **Editor** (`claude/typing.rs`): Claude Code's tool calls stream
  (`ToolStart`/`ToolDelta` from `input_json_delta`; `fields` reads the JSON
  so far), so a Write or Edit to any text file of the Editor types in as the model writes it
  (a CSV as text, then its table; Markdown in its live preview).
  The others' edits play from the file as it was when the call started to
  the file as it is. An edit lights the replaced text red, then types the
  new. While it plays the doc can't be edited or saved, and the "changed
  on disk" reload leaves it alone; at the end it holds exactly the disk.
  Commands and the app's `export` don't say what they write, so the folder is
  looked over at the call and at its answer (`look_over`: 400 files, text kept up to 64 KB;
  the user's own saves don't count, `State::mine`). Several files queue (4), and only
  the first 3,000 bytes of a change are typed.
- Stills (`agent:<agent>,agent-model:<model id>` before them names the model): `agent-draw` (sample markup plus Bollinger Bands, 2.5 s in) and
  `agent-type` (a made-up Write, then an Edit);
  `agent-use:<screener|columns|lab|walk|report|indices|overview|panel|side|paint|settings|hide|bars|alert|replay|remove>`
  for the rest.
- Checked with simulated calls (the stills) and the maintainer's own try
  with Claude; not yet with Codex, Antigravity or OpenCode.

## Finding the CLIs (Dec 2026, `claude/agent.rs` `find`, `claude/locate.rs`)
The maintainer: having the agent in any form should be enough. Order: the env
var, the PATH, the folders of installers and package managers
(`Places::bins`: Bun, pnpm, Yarn, Volta, mise, nvm, fnm, WinGet, agy's own on
Windows; a Dock or launcher start often lacks them on the PATH), then the CLI
inside the agent's desktop app (`Places::desktop`):
- **OpenCode** ships it as `opencode-cli` (read in its 2.6.1 source; the
  Rune app's channels in `packages/desktop`, Dec 2026, issue #139). Every
  build installs and keeps its files under its own name, so they're found
  by the names' beginnings (`named`): Rune's stable, beta (`OpenCode (Rune)
  Beta`, Linux `opencode-rune`), dev (`OpenCode Dev`, Linux `opencode-dev`)
  and pull requests' builds, and the Electron app (`ai.opencode.desktop`,
  `.dev`, `.beta`). First the copies the apps run themselves, newest first
  (`<data>/cli/<version>/`: `rune-opencode`, `rune-opencode.stable`, `.beta`,
  `.pr-<N>`; Electron's `ai.opencode.desktop*`; in `~/Library/Application
  Support`, `%APPDATA%`, or Linux's `$XDG_DATA_HOME` and `$XDG_CONFIG_HOME`):
  a running CLI would hold up a Windows update, and an AppImage leaves
  nothing else. Then the installs: macOS `OpenCode*.app/Contents/Resources/`;
  Windows `%LOCALAPPDATA%\Programs\ai.opencode*`, `OpenCode*` (also
  `resources\`); Linux `/usr/share/opencode*/`, `/opt/OpenCode*/resources/`.
  The stable build's shorter name sorts first.
  **Its Linux stable package installs the window itself as `/usr/bin/opencode`**
  (dev's is `opencode-dev`, beta's `opencode-rune`): `is_opencode_app` skips
  it, but not a link to the app's own `opencode-cli` (macOS's "Install CLI").
  npm on Windows: `@opencode/cli` (2.x) or `opencode-ai` (1.x).
- **Package managers' folders** (`Places::bins`), besides the PATH: npm's
  moved prefix (`prefix=` in `~/.npmrc`), Snap, Homebrew and Linuxbrew,
  MacPorts, Nix, asdf, nodenv, every nvm and fnm version (and nvm for
  Windows), Scoop, Chocolatey, WinGet.
- **Codex** (the app is now called ChatGPT; paths from openai/codex issues):
  macOS `ChatGPT.app/Contents/Resources/codex-cli/…` (older: `Codex.app/…/codex`),
  Linux `/usr/lib/chatgpt/resources/codex`, Windows
  `%LOCALAPPDATA%\OpenAI\Codex\bin\<hash>\codex.exe` (the Store package's own
  copy refuses outside programs: "Access denied").
- **Claude's desktop app is left alone** (the maintainer, 17 Dec 2026). It
  keeps a Claude Code of its own, but Anthropic's terms
  (code.claude.com/docs/en/legal-and-compliance) want Claude Code "installed
  and run as published by Anthropic" and don't say whether another app may
  run that copy. Claude users install the CLI. Don't add it unless Anthropic
  says it's fine.
- Codex's and OpenCode's copies sit in a folder per version that goes away on
  update, so `claude_dispatch` looks again when the path is gone. Terms read
  17 Dec 2026: none mention the copy in a desktop app; OpenCode is MIT, Codex
  Apache 2.0 and its app-server terms are as above.
- **Antigravity**'s app has no `agy` (google-antigravity/antigravity-cli#2368
  asks for it): the CLI must be installed.
- A Windows `.cmd` shim is followed to the `.exe` it names (`shim_target`);
  npm's `codex.js` without `node` on the PATH runs Codex's own binary.
- Only tested on made-up folders: no real desktop app, Windows or macOS yet.

## Data tools for analysts (Dec 2026, `claude/analyst.rs`)
- `get_bars {symbol?, timeframe?}`: another symbol or interval goes through
  the hub's one-off `Request::Fetch` (seq from `analyst::FETCH_BASE` = 1<<47,
  routed in `App::fetched`), never the chart; `Wait::Fetch` answers it.
  Enough bars are asked for to reach `from` (at most 20000).
- `symbol_info`, `export {what: bars|indicator|trades|screener, file}` (a
  relative `.csv` path in the scripts folder; `..` and full paths refused; cells go
  through `quant::export::cell`, amounts through `export::amount`, and a CSV's
  rows are counted or cut with `export::rows` (`lines()` breaks a comment with
  a line break in it). Numbers in JSON answers are rounded by `format::sound`, never to fixed
  decimals), `indicator {action: values}`, `debug_script` (the Editor's debugger,
  `Wait::Debug`).
- Alerts made with `tell_chat` are kept on the chat (`Chat::alerts`); when one
  fires (`fire_alert` → `claude_alert_fired`) the chat gets a note, and the
  next message's context says so (`Chat::fired`, cleared once sent). Never a
  turn of its own: every turn is a message the user sent.
- One strategy over many symbols is the Strategy Lab's portfolio mode
  (`strategy_lab {mode: portfolio, universe}`).

## Desks (Dec 2026, `desk/agent.rs`)
The maintainer (23 Dec 2026): the agent knows which desk it's on, works inside it, and
never takes it off screen for a job.
- **The chat is the window's, not the workspace's** (the maintainer, 26 Dec 2026: "the
  agent is supposed to be universal in the app"). Going to another workspace or desk, new
  ones too, keeps the open chat, its draft and attachments; only the user starts a new one
  (or picks another). In 0.4.0 and 0.4.1 each workspace brought its own back. A desk window
  opens on the chat that was open and then keeps its own. `Work::chat` is still saved, and
  read only at launch: each window gets the chat it had. On a desk without charts, a
  workspace with no file open is named after the open chat, so all of those say the same.
- **A visit from a chat in the background** brings that chat up, and the user's own comes
  back with them, unless they wrote in the visiting one (`Visit::was`).
- **`desk` tool:** get, add, move, remove, resize, fold, unfold, maximize, restore, switch,
  visit, back, new, rename, duplicate, delete (with `confirm`), window. Panels go by name
  (`piece_named`), places by left/right/top/bottom/tab and `beside`. A change to panels can
  be undone (`Kept::Desk`).
- **The context** names the desk, its panels and the other desks (`desk_context`).
- **A tool whose panel isn't on the desk** (`agent_opens`) runs out of sight; its answer
  says so once per chat (`aside`), with the desks that have the panel, so the agent can
  read out the results, offer to add the panel, or visit. New tools that open a panel call
  `agent_opens(chat, piece)`, never set `layout.tab` themselves.
  On the desk it comes forward, unless that takes away what the user looks at: a panel over
  the whole desk, or the charts or the chat it shares a tab stack with (`in_the_way`). Then
  it's done in the background too, and said.
- **In sight or not** (`desk/sight.rs`): `covered(piece)` says why the user can't see a
  panel (behind a tab, collapsed, another over the whole desk, Settings or the overview
  open, not on the desk), `reveal(piece)` brings it forward because that was asked for, and
  returns why if it still isn't there. Answers say what `covered` says after the fact, never
  what the call hoped to do. The cause of "Charts is open" with the Editor in front:
  `fold_panel` brought Charts forward while `layout.tab` still asked for the Editor (every
  file the agent writes sets it), so `desk_follow` pulled the Editor back a frame later.
  Opening a panel now lets go of the ones it covers.
- **Panels the desk doesn't have**: `unfold` opens one over the desk (charts as the popup of
  `glance.rs`, others as drawers), `fold` puts it away; the desk's arrangement never
  changes. A script or indicator added on a desk without charts pops the chart out
  (`chart_pops_out`).
- **Pictures** (`snapshot.rs`, `Shot`): the agent's `snapshot` is of the charts and only
  them, read back with OpenGL right after they're drawn, before anything over them is.
  When something has their place they're drawn beneath the desk for those few frames
  (`charts_beneath`), at the size they last had: nothing moves. Without OpenGL (Direct3D
  on Windows) they show over the desk for a moment instead. `of: desk` is the desk as the
  user sees it. A save or a copy answers once it's done.
- **Where a chat's tools work** (`Chat::at`, `Place`): in the window its message was sent
  from, whichever is clicked meanwhile (`chat_window`). When the user has gone to another
  desk or chart since the chat's last call, one that would change the chart there is held
  back and says so (`acts_here`); reads go ahead and say where they were done. The agent's
  own moves don't count. `desk` reaches a desk in another window, and what's folded or
  whole is only told of a desk that's on screen.
- **Typing** plays in the main window only: `typing_tick` goes there whichever window is in front,
  and a workspace that's left gets its file as it is on disk (`typing_over`).
- **`editor` tool** (`editor/agent.rs`): list, open, switch and close the Editor's tabs.
  One with unsaved changes stays open until the call says `unsaved: save|discard`, which is
  only for what the user answered (with Autosave on, it's saved first, as the × does).
- **`delete` and `window`** answer once it's happened (`Wait::Desk`): from a desk in a
  window of its own they're done between frames, and a desk whose charts can't be saved
  stays.
- **A visit** (`Visit`) opens a workspace of its own on the other desk with a copy of the
  chart, and goes home 2.5 s after the turn ends, taking changes to the chart along. A chip
  in the title row goes home at once. If the user went elsewhere meanwhile, nobody is moved.

## Context, compactions and the user's other tools (23 Dec 2026)
All seen live that day (Claude Code 2.1.357, Codex 0.179, agy 1.6.3, OpenCode 2.6.4).

| | How much the model holds (`Event::Room`) | A compaction (`Event::Compacted`) |
|---|---|---|
| Claude Code | `result.modelUsage[<model>].contextWindow` (helpers' models are listed too: `room_of` picks the chat's) | `system` / `compact_boundary`, for its own and for `/compact` |
| Codex | `thread/tokenUsage/updated` → `modelContextWindow` | a `contextCompaction` item completed (`thread/compacted` is the old way, not read) |
| Antigravity | `usage_update.size` | never says so: no line |
| OpenCode | `usage_update.size` | `session_info_update` with `_meta["opencode/compaction"].status` "completed" |

- **Limits read 0 to 100%** (`Window::used_at`): Claude Code can report 1.01, and a window
  whose reset time has passed shows "—" until the next message brings its new figure.
- **Prices for the agent** come through `App::quote`; for a symbol nothing on screen follows,
  the tool asks for it and answers when it's in (`Wait::Live`), never with an old one.
- The usage card shows the context as a meter once both numbers are known, else
  the "Context now" row. A compaction sets the context to 0 (not known) until the
  next request: Claude Code's `post_tokens` leaves out the system prompt and tools.
  Codex gives only `last.totalTokens` right after one.
- The line in the chat is an `Item::Note` with `line: true`, saved with the chat.
- **Claude in Chrome:** `claude -p` leaves it out unless started with `--chrome`; the
  terminal adds it by the user's own setting (`claudeInChromeDefaultEnabled` in the
  account's `.claude.json`, from `/chrome`). The panel reads that setting
  (`accounts::chrome`) and passes the flag; it never turns it on by itself.
  Connectors, plugins and the user's own MCP servers load by themselves, and ask
  through `can_use_tool` like any tool.
- **Codex asks before another server's tool** with `mcpServer/elicitation/request`
  (`_meta.codex_approval_kind: "mcp_tool_call"`), answered `{action, content, _meta:
  {persist: "session"}}`, not with a `decision`. Refusing it (as before) failed every
  such call. Real forms and pages are declined.
- A request Claude Code makes of its host that the panel doesn't know (an MCP
  server's form) is answered with an error (`Event::Unknown`), or it would wait.
- **Antigravity** asks before other servers' tools itself. **OpenCode** loads them too,
  but doesn't ask in Ask first: its rules go by name (`"<server>_*": "ask"`), and a
  catch-all `"*": "ask"` would need "allow" rules that undo the user's own stricter ones.
- Other servers' tools read "Gmail: search threads" (`other_tool`).
- `live_desk` (ignored; uses the account, Haiku) drives a real agent over desks, groups,
  a compaction and Chrome's list of browsers.
