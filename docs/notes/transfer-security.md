# Notes: export and import, security, fuzzing

Moved out of `AGENTS.md` (Nov 2026) to keep the briefing short. Keep it current: update it in the same commit as the code.

## Export and import (Nov 2026, 0.2.6)
- **Settings → Export and import** (`app/src/transfer.rs`, `Cat::Transfer`). Export view:
  a checkbox per `transfer::Item` (all on, with counts), Export (a save dialog) and Send to
  another device. Import view: From a file (or drop one on the page) / From another device.
  Both end in the same review: items in the file, Merge or Replace, Import and restart.
- **The file** (`core/src/transfer.rs`, `.opentern`): a zip of `manifest.json`,
  `data/<item>.json` and `scripts/<path>`. JSON, never the raw database, so versions can
  differ; bump `FORMAT` only for what older apps can't read (they ask for an update).
  Never included: secrets (keychain), folder settings, login items, agent accounts and
  chats, bar cache. A **new setting that belongs to an item must be added to that item's
  `gather`/`apply_item`**, or it won't travel. Script paths are checked on the way in.
- **The Editor's whole folder travels** (Dec 2026; `folder_files`), except hidden files,
  installed packages (`node_modules`, a Python venv), exports, and what could run by
  itself (`runs_by_itself`: programs, compiled Python, `opencode.json`), which is refused
  on import too. Over 1 GB, Export says so and the routine backup keeps scripts and notes.
  The daily backup always has only those two. `Manifest::whole` says which it is: Replace
  clears everything only for a whole one. The review warns of `AGENTS.md`-like files
  (`Inspection::instructions`): the agent follows them.
- **Merge** matches by name (watchlists, layouts, templates, paper accounts), symbol
  (drawings), ticker (indices), path (scripts) or what the alert watches (`alert_identity`);
  the file wins and the rest stays. **Replace** clears the ticked items first.
- **Importing happens at startup:** the app verifies the file, saves everything to
  `<workspace>/backups/before-import-*.opentern` (latest 5), stages it
  (`import/pending.*`) and restarts (`Updater::relaunch`, which drops `OPENTERN_STILL`).
  `main` applies it before the store opens (`daemon::apply_pending_import` takes
  `app.lock` first); the database commits as one transaction; the outcome is reported
  once by `App::import_outcome` (settings key `import_result`). The daemon isn't started
  while an import is pending. A failed import isn't retried.
- **Routine backup** (issue #71, Dec 2026; `app/src/backup.rs`, core
  `transfer::routine_backup`): the Backup tab. On, a folder and Daily/Weekly/
  Monthly (`routine_backup`, `routine_backup_dir`, `routine_backup_every`; on
  this computer only, no item carries them). Everything goes to
  `opentern-<device>-<date>.opentern` in that folder; the device's name keeps
  two computers sharing a synced folder apart, and only this device's latest
  `KEEP_ROUTINE` (7) stay. "Due" comes from the newest file's date, so a new
  folder backs up at once. `App::poll_backup` looks 15 s after launch, then
  hourly (`request_repaint_after` wakes an idle app), and skips the disk while
  the last one is known not due. A missing folder is an error (a drive
  unplugged), never made again; the first failure of a run notifies.
  No cloud APIs on purpose: the user's own sync app does the uploading.
- **Past versions of the Editor's files stay behind** (`versions.db`, issue #184): exports, handoffs
  and backups carry the files as they are now.
- **Security: a file is untrusted input, whoever sent it** (a signature couldn't help:
  there's no identity to check). Don't weaken these. `app::open_url` opens only `http(s)` links (`may_open`). `manifest.json` is only for display;
  warnings use `transfer::inspect` (the real contents). Python has no sandbox, so an import
  records each `.py`'s SHA-256 in `PYTHON_HELD_KEY`; `App::start_script` (the only thing that
  spawns Python) won't start a held one, and only the editor's Run, pressed twice, clears it
  (`trust_python`; the agent's `add_script` can't). By content, so no path spelling gets
  past it. Any script path from saved data goes through `transfer::stays_inside`. Alert
  delivery settings only fill blanks (the keychain's mail password goes to whatever server
  they name). Symbols name files in logos and snapshots: sanitise. Luau: `require`,
  `loadstring` and friends are removed in `luau.rs` (mlua adds them); `script/tests/sandbox.rs`
  tries to break out. Handoff: `is_local` on every peer, `MAX_TRIES` per search,
  `HANDSHAKE_LIMIT`. Attacked for real before 0.2.6 (hostile files in real windows, loopback
  fuzzing). Known limits: 5 guesses at a 6-digit code per offer; a LAN device can end an offer
  or a search (fails safe); the agents can
  read imported scripts, so a hostile script could try to talk them into something.
- **Input presets** in an import (`presets.rs`, issue #184) are untrusted as well: values are held to the
  study's own limits, choices and kinds when applied, anything else skipped.
- **Network input is untrusted too** (reviewed Nov 2026). Don't weaken: TLS
  verification is only skipped for the IBKR gateway on this machine
  (`ibkr::is_loopback` compares the host exactly: `contains("://localhost")`
  passed `localhost.attacker.example`); requests carrying keys never follow
  redirects (`get_json_with`; Alpaca's keys are custom headers ureq would
  forward); websocket messages ≤ 8 MB (`WS_MAX_MESSAGE`); downloaded logos:
  SVG `<image>` only from data in the file (`logos::svg_options`; usvg's
  default reads any path from disk), PNGs sized from the header before
  decoding (≤ 2048 px, 32 MB); CSV text cells that start like a formula get
  `'` (`quant::export::cell`; order names come from scripts); the agents'
  system prompt says tool results are data, not instructions. Links open
  only as http(s) (`may_open`); file names from symbols are sanitised; the
  only listeners are the code handoff while it's sharing and nearby
  devices' (below: nothing at all until a device is paired).
- **Fuzzing** (Nov 2026; stable Rust, no cargo-fuzz: `opentern_core::fuzzing`
  mutates JSON structure, text and bytes, catches panics, says where):
  every provider reply parser (`data/src/fuzz.rs`), Pine scripts (all of
  `tests/corpus`, compiled and run: `pine/tests/fuzz.rs`), logos (SVG kinds,
  PNG, logoapi), `.opentern` imports (bytes, and good zips with mutated
  JSON and hostile script paths). Short runs in `cargo test`; long:
  `OPENTERN_FUZZ_ROUNDS=40000 cargo test --all fuzz` (Pine:
  `OPENTERN_FUZZ_TRACE=<file>` keeps the last input, for aborts). Found and
  fixed: seconds → ms overflow on absurd times (`provider::secs_ms`/
  `sane_ms`), a `ta.*` length reserving petabytes (`Hist::new`),
  `str.repeat` of repeats, stack overflow on deep nesting in the Pine
  parser (`MAX_DEPTH`; each link of an operator chain counts as a level)
  and in formulas (`MAX_NESTING`, `MAX_TOKENS`: a 1,000-member custom index
  fits; `Expr::eval`/`render` loop down the left-leaning chain). Stack
  tests run on 256 KB: Windows' main thread is 1 MB and its debug frames
  are the largest (CI caught a 2,000-member formula overflowing there). Aborts (out of memory, stack) can't be
  caught: bound every allocation and recursion a script or reply controls.
- **cargo-deny** (`deny.toml`, CI job `deny`): crates.io only, an allow-list
  of licences, yanked crates fail. Ignored (both `deny.toml` and
  `.cargo/audit.toml`, 30 Nov 2026): RUSTSEC-2026-0620, curve25519-dalek 4's
  AVX-512 backend (via spake2), compiled only on nightly; we build on stable.
  Drop it when spake2 moves to curve25519-dalek 5.1+.
- **Keychain** (`core/src/secrets.rs`; 30 Dec 2026, RUSTSEC-2026-0724, -0740 and -0741 in the
  zbus 4 that keyring 3 brings in on Linux). macOS and Windows keep keyring 3's own stores
  (`secrets/native.rs`), which wrote every key so far. Linux uses `secret-service` 6 on zbus 6
  directly (`secrets/secret_service.rs`), not keyring 4: that brings zbus 5 along, has no time
  limits, refuses duplicates, and its errors carry the service's own words.
  - **Entries stay as keyring wrote them** (`service`, `username`, `target` = `default`,
    `application` = `rust-keyring`), so older versions find them too. Don't change these.
  - Of duplicates the newest counts; the others go only once the new value reads back. An item
    is changed or deleted only when it's unlocked and its own attributes are ours.
  - Locked, missing, silent and broken are errors, never "no key" for a save or a removal.
    An answer gets 25 s, a whole call 240 s (time to type a password).
  - D-Bus error texts can hold the secret: only our own sentences leave the module.
  - The session is always encrypted (DH); never `EncryptionType::Plain`. No fallback store.
  - **Never on the UI thread:** the app goes through `app/src/keychain.rs` (`with_keychain`,
    `look_for_keys`, `save_keys`), which finishes in `run_logic`.
  - **Keys it couldn't give are waited for** (31 Dec 2026: locked, slow or not there yet as the
    app started, they were gone until a restart). `keychain::wait_for` sleeps on a thread of its
    own until there's a reason to look: on Linux the keychain's own signals (`secrets::watch`:
    anything from `/org/freedesktop/secrets`, or its service coming; gnome-keyring sends
    `CollectionChanged` and `Locked` on an unlock), and everywhere the window being returned to
    (macOS and Windows say nothing). The looks rest 1 s, doubling to 60, so a chatty keychain
    isn't polled. No timer in the app. What it finds goes the way it does at the start:
    `keys_readable` sends the providers' keys and the proxy's password (with it, the charts
    connect again; the agents' relay reads the same proxy), and `keychain.unlocked` tells the
    providers form to check again. Telegram's and email's are read when an alert is sent.
    `--daemon` runs the same `wait_for`, with a timer too (30 s, doubling to 5 min).
  - **One dialog, not one per key or per alert:** once a key couldn't be read, `secrets::read`
    only peeks (`secrets::UNREAD`) until those can be; a save or a Test button asks again.
    `peek` never asks: on macOS it turns the keychain's dialogs off for the moment it takes
    (`SecKeychainSetUserInteractionAllowed`, one switch for the whole program, hence the lock).
  - Not saved (`Ok(None)`) and unreadable (`Err`) stay apart all the way: `read_credentials`
    lists only the second kind.
  - Tests use a stand-in service on a D-Bus of their own; with `OPENTERN_HEADLESS` set there is
    no keychain. macOS' and Windows' tests run only on CI (`CI` set), under a made-up name.
- **macOS notifications** go through `mac-notification-sys` directly: `notify-rust` 4.18 and later
  send when the handle is dropped and lose the error, which an alert's row shows.
- **Permissions:** Windows Firewall and macOS Local Network ask once. `NetHelp` offers the way
  back: `handoff::firewall` runs `opentern --allow-firewall` elevated (clears the exe's block
  rules, adds rule "Opentern transfer" for ports 47811 and 47812–47815; stays after uninstalling on a per-user
  install, harmless) and macOS opens its settings page. Windows CI runs the real `netsh` and
  elevation (`firewall` tests, `CI` set). Stills: `send@windows`, `notfound@mac`.
- **Send** (`core/src/handoff.rs`): sender listens only while its code shows (TCP and UDP
  `PORT` 47811, TCP falls back to any). Receiver broadcasts, or takes a typed address once
  the search fails. SPAKE2 on the six-digit code, ChaCha20-Poly1305 per direction; five
  wrong codes end the offer, the code lasts 15 minutes. The sender's code keeps working
  after a dropped connection. **Only run between processes on one machine so far; real
  two-machine runs, Windows Firewall and macOS's local network prompt are unverified.**
- Stills: `settings:transfer` plus `transfer:import|saved|send:<code>|receive:<code>|
  review:<path>|import-now:<path>|sending:<pct>|sent|send-failed|receiving:<pct>|notfound|wrong`.
  Two windows with `send:` and `receive:` of one code run a real transfer.

## Nearby devices (Dec 2026)
AirDrop-style sending without a code (`core/src/nearby.rs`, `app/src/nearby.rs`, the
radar and Receive pages in `app/src/transfer.rs`). Export → **Send to another device**
opens a radar of nearby Opentern apps; **Use an OTP instead** there (and on the Receive
page) is the old code flow, unchanged. The maintainer asked for it airtight: "nothing
of the user's PC exposed even with Opentern open". Don't weaken any of this:
- **Pairing is deliberate.** A new device shows up only while its Import → Receive page
  is open (`Flow::Visible`, at most `PAIR_WINDOW` = 10 min, closed after 3 declined
  requests), like AirDrop's "Everyone for 10 minutes". Noise XX, then a four-digit code
  from the handshake hash and two nonces; the receiver commits to its nonce first, so a
  device in the middle can't steer both codes to match. The receiver presses **Trust**
  (a popup over the whole app) and the sender **Pair**: both, because the sender's data
  would otherwise go to whatever answered as "Laptop". Nothing is sent before both.
  Both then keep each other's public key (`nearby_paired` in settings, max 16).
- **Paired devices** skip the code and go straight to the popup's review. A probe is a
  nonce plus an HMAC tag per paired device (key: the pair's X25519 shared secret, over
  the nonce and the target's key): random bytes to anyone else, nothing linkable. A
  device answers only a tag meant for it, its name and port sealed under the pair's key,
  and only then opens TCP for `KNOCK` (60 s) to that address alone. The connection is
  Noise IK with both keys pinned: an unpaired key gets no reply at all. The popup shows
  only after the first sealed message (a replayed handshake gets nothing).
- **Nothing listens** on a fresh install, or with **Findable by trusted devices** off
  (Import page, with the paired list and Forget): `App::poll_nearby` runs the service
  only for (findable and a paired device) or the Receive page, and dropping it closes
  every socket. One window per workspace (the app lock). Each Opentern on a computer
  takes its own UDP port from 47812 (four), exclusively: a shared port hands a packet to
  one socket only, and broadcast/multicast don't loop back on every machine (they don't
  on the maintainer's), so the radar asks all four.
- **Every import still needs Accept and restart** (Merge or Replace, the Python and
  webhook warnings): the file is untrusted input whoever sent it, as above. A declined
  or abandoned file is deleted (`transfer::nearby_file`). The sender sees Sent only
  after Accept.
- **The device key** is `<workspace>/device-key` (hex X25519, owner-only, made on first
  use; never exported or sent). A damaged one is replaced (devices pair again).
- Bounds: probes read ≤ 20/s and replies ≤ 50/s, ≤ 32 devices on a radar, one transfer at
  a time, `HANDSHAKE_LIMIT` until the handshake is done, 2 min to press Trust/Pair, 15
  min to Accept. Fuzzed: both packet parsers.
- Tests: `core` (`nearby::tests`: pairing, paired sends, strangers get no answer and no
  port, a stranger after a paired device's knock, replay, both sides declining, two on
  one computer) and two real apps in `transfer::tests::nearby_*`. **Not yet run between
  two real machines.**
- Stills: `transfer:radar|pair|waiting|declined|visible|devices`, `nearby:trust|receiving|
  review:<file>` (the popup).
