<!-- Keep every heading. Coding agents: follow docs/pull-requests.md. Delete these comments once filled in. -->

## What and why

<!-- The problem in a sentence or two, then what this does about it. "Closes #N" if there's an issue. -->

## What changes

<!-- One bullet per thing a user or a reviewer would notice. Name where it is in the app (e.g. Settings → Chart). -->

-

## How I checked it

<!-- Tests added or run, and what you tried by hand with demo data. Say what you couldn't check. -->

## Screenshots

<!--
Needed for anything on screen and for any bug you can see. See docs/pull-requests.md → Screenshots.
- On screen: dark and light theme, window at 1000×640, the state the change is about (menu open, dialog up).
- Bug fix: before and after, same state and size.
- Movement (drags, animation): a short GIF or video.
Nothing visible? Write "None: nothing on screen changes."
-->

## For the reviewer

<!-- New dependencies, new network connections, file or process access, database migrations, anything you're unsure of. "Nothing" is fine. -->

## Checklist

- [ ] `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all` and `scripts/check-leaks.sh` pass
- [ ] Screenshots are in, or nothing on screen changes
- [ ] Anything on screen follows [`docs/ui-guide.md`](https://github.com/ahaan-shah/opentern/blob/main/docs/ui-guide.md) (our widgets, colours, icons and wording)
- [ ] New text is translated (`tr`/`trf!`, catalogs updated)
- [ ] Nothing personal or private in the branch or the screenshots (keys, accounts, paths, private scripts, planning notes)
- [ ] `CHANGELOG.md` has a line under `## Unreleased` for anything users will notice
