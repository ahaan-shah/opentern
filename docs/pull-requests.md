# Pull requests

How to open a pull request on Opentern. Most are written by a coding agent, so
this is written for the agent as much as for you. `CONTRIBUTING.md` covers the
rest (scope, checks, privacy).

## Opening one

- **One change per pull request**, branched from `main`.
- **Title:** `Area: what changes`, in plain words, like the commit log:
  "Settings: put up/down colours beside the candle colours". No `feat:`/`fix:`
  prefixes, no issue number in the title.
- **Body:** the template, `.github/pull_request_template.md`, with every heading
  kept and in order. GitHub fills it in only on the website: `gh pr create
  --body` and `--fill` skip it. So an agent copies the template to a file outside
  the repository, fills it in, deletes the HTML comments and opens the pull
  request with it:

  ```bash
  gh pr create --title "Area: what changes" --body-file /tmp/pr-body.md
  ```

- **A pull request that changes anything on screen opens as a draft**
  (`--draft`) and is marked ready (`gh pr ready`) once the screenshots are in.
- Write it in English, short and plain (another language beside it is fine).
  No headings beyond the template's, no emoji, no sales talk.

## The sections

- **What and why:** the problem first, then the fix. Link the issue with
  "Closes #N".
- **What changes:** one bullet per visible change, saying where it is in the app.
  Implementation details only where a reviewer needs them.
- **How I checked it:** the tests you added or ran and what you tried by hand.
  Say plainly what you didn't or couldn't check (another OS, a keyed provider,
  a network that blocks an exchange).
- **Screenshots:** below.
- **For the reviewer:** anything that touches the Privacy & portability rules in
  `AGENTS.md`: new dependencies, new outside connections, file or process access,
  migrations. Also anything you're unsure of. "Nothing" is a fine answer.
- **Checklist:** tick only what you actually did.

## Screenshots

**When:** anything on screen changes (a control, a dialog, a menu, colours,
wording, how the chart draws), and any bug you can see. Engine, data and test
changes with nothing visible need none: write "None: nothing on screen changes."

**What:**

- **On screen:** dark and light theme (Tern Dark and Tern Light), the window at
  its smallest size, 1000×640. Add a larger one if the change is about space.
- **The state that matters:** the menu open, the dialog up, the row hovered, the
  error showing. Not the app at rest.
- **Bug fixes:** before and after, same state, same size. A table keeps them
  side by side:

  ```markdown
  | Before | After |
  |---|---|
  | ![before](…) | ![after](…) |
  ```

- **Movement** (drags, animations, replay): a short GIF or video.
- **Demo data only**, in a throwaway folder: no real accounts, keys, watchlists,
  file paths or user names anywhere in the picture.

**How:** run with demo data and a fresh folder, and open the state with
`OPENTERN_STILL` (the list is under "Dev loop" in `AGENTS.md`; `light` switches
to the light theme). `OPENTERN_STILL_NOINPUT=1` keeps a stray mouse or key out
of the shot.

```bash
OPENTERN_STILL=settings:chart OPENTERN_STILL_NOINPUT=1 \
  cargo run --profile fast -- --demo --data-dir /tmp/opentern-shot-dark
OPENTERN_STILL=settings:chart,light OPENTERN_STILL_NOINPUT=1 \
  cargo run --profile fast -- --demo --data-dir /tmp/opentern-shot-light
```

Then grab the window with the system's screenshot tool (on macOS ⌘⇧4 then
Space, on Windows Win+Shift+S, on Linux your desktop's tool or `grim`). If your
change adds a state that's hard to reach, add a still for it.

**Getting them into the pull request:** GitHub has no API for attaching images
to a pull request, so an agent can't upload them with `gh`. An agent:

1. Saves the PNGs in a folder outside the repository, named for what they show
   (`settings-chart-dark.png`, `settings-chart-light.png`).
2. Opens the pull request as a draft, with the file names in the Screenshots
   section where each picture goes.
3. Tells its human the folder and asks them to drag the pictures into the pull
   request's description (Edit, then drop each one on its name), then mark it
   ready.

If the agent can't run the app (no display), it says so in the Screenshots
section and asks its human to take them. Never commit screenshots to the branch:
`site/media/` is for the website only.
