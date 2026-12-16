# Contributing to Opentern

Thanks for helping. Bug reports, fixes and new features are all welcome.

Questions go in [Q&A](https://github.com/ahaan-shah/opentern/discussions/categories/q-a),
and scripts you'd like to share in
[Community scripts](https://github.com/ahaan-shah/opentern/discussions/categories/community-scripts)
(say which licence it's under). Bugs, UI changes and feature requests go in Issues.
Everyone here follows the [code of conduct](CODE_OF_CONDUCT.md).

## Opening an issue

Pick a template and start the title with its kind: `[Bug]`, `[UI]` or
`[Feature request]`, like "[Bug] Script Editor: Run reports an update after saving
failed". [`docs/issues.md`](docs/issues.md) has the rest. Coding agents open issues
with `gh`, which skips the templates, so point yours at that file.

## Before you start

- **Something big?** Open an issue first and say what you'd like to do, so we can
  agree on the scope before you write it.
- **One change per pull request.** Smaller pull requests get reviewed and merged sooner.
- **Read the briefing.** `AGENTS.md` has the project's decisions and rules, and
  points to the notes for each part of the app. If you use a coding agent (Claude
  Code, Codex and the like), it reads `AGENTS.md` by itself.

## Anything on screen

Read [`docs/ui-guide.md`](docs/ui-guide.md) first: our widgets, colours, icons and
wording. Pull requests that bring their own look get a commit on top to match it,
so following the guide gets your work in as you wrote it.

Every text the user sees is translated: wrap it in `tr(..)` or `trf!(..)` and update
the catalogs (`docs/notes/i18n.md`).

## Checks

Run these before you push; CI runs them too:

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test --all
scripts/check-leaks.sh
```

## Keep it public and generic

Anyone can download Opentern and use it as their own, so a pull request must not
carry anything personal: no API keys, account details, home-folder paths, private
scripts or your own notes and planning files. Keep those outside the repository
(or in a git-ignored file), not in the branch you open the pull request from. See
"Privacy & portability" in `AGENTS.md`.

## In the pull request

Follow [`docs/pull-requests.md`](docs/pull-requests.md): fill in every section of
the template, and add screenshots for anything on screen or any bug you can see
(dark and light theme, at the window's smallest size, 1000×640; before and after
for a fix). Coding agents open pull requests with `gh`, which skips the template,
so point yours at that file.
