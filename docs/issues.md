# Issues

How to open an issue on Opentern. Most are written by a coding agent, so this is
written for the agent as much as for you.

## Title

`[Kind] Area: what it's about`, in plain words. The kind is one of these three,
spelled exactly so:

| Kind | For | Template (`.github/ISSUE_TEMPLATE/`) | Label |
|---|---|---|---|
| `[Bug]` | Something broken, wrong or crashing | `bug.md` | `bug` |
| `[UI]` | Something on screen that works but could look, read or work better | `ui.md` | `enhancement` |
| `[Feature request]` | Something Opentern can't do yet | `feature.md` | `enhancement` |

- "[Bug] Script Editor: Run reports an update after saving failed"
- "[UI] Chart settings: more room around the up/down colours"
- "[Feature request] Watchlists: import a list from a file"

No version, count or severity in the title. Questions go in
[Q&A](https://github.com/ahaan-shah/opentern/discussions/categories/q-a) and scripts in
[Community scripts](https://github.com/ahaan-shah/opentern/discussions/categories/community-scripts),
not in issues.

## Opening one

- **Search first**, open and closed: `gh issue list --state all --search "…"`. Add to
  the one that's there rather than opening a second.
- **One thing per issue.** An audit that found five bugs is five issues, unless they
  share one cause.
- **Use the template**, every heading kept and in order. GitHub fills it in only on
  the website: `gh issue create --body` skips it. So an agent copies the template to a
  file outside the repository, without the block between the `---` lines, fills it in,
  deletes the HTML comments and opens the issue with it:

  ```bash
  gh issue create --title "[Bug] Area: what goes wrong" --body-file /tmp/issue-body.md
  ```

  Add `--label bug` (or `enhancement`) if your account may set labels; GitHub sets it
  by itself from the website.
- Write it in English, short and plain (another language beside it is fine). No
  headings beyond the template's, no emoji.

## What makes it useful

- **Say how you know.** Ran it, wrote a failing test, or only read the code: each is
  fine, but say which. Check it on the latest `main` or release.
- **Link code at a commit** (press `y` on GitHub), not at `main`, whose lines move.
- **Screenshots** for anything you can see, with demo data
  (`--demo --data-dir <a temporary folder>`). An agent can't attach images with `gh`:
  it says which picture goes where and asks its human to drop them in.
- **Nothing personal:** no API keys, account numbers, home-folder paths, private
  scripts or holdings, in the text, logs or pictures.
