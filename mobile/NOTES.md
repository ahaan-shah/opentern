# Android port — engineering notes

Why it is built this way, and the traps found on the way. Read this before
changing anything in `mobile/`.

## Reusing the desktop sources

`crates/app` is a binary crate (no `lib.rs`), and the desktop tree must stay
untouched. The mobile crate therefore declares the desktop modules with
`#[path]`:

```rust
#[path = "../../../crates/app/src/chart/mod.rs"]
mod chart;
```

This works because:
- child `mod` declarations resolve next to the file named by `#[path]`;
- `include_str!`/`include_bytes!` resolve relative to the original file, so
  fonts, logos and the i18n catalogs are found unchanged;
- `crate::x` resolves to the module names declared in `lib.rs`, which are the
  same names the desktop `main.rs` uses.

Crate-root items the desktop `main.rs` defines and the modules need:
- `shortcut!` (a `macro_rules!`, must be declared before the `mod`s).
`set_window_movable` is macOS-only, `win`/`drive` are Windows/test-only, so
they are not declared here.

## Dependency shims

`[patch.crates-io]` in `mobile/Cargo.toml` swaps four desktop-only crates.
Feature names requested by other crates must exist even when unused
(`egui-winit` asks `arboard` for `image-data`; `opentern-core` asks `keyring`
for the platform features). Add a feature name to the shim, not to the
desktop crate.

`directories` and `notify` already compile for Android (their Linux paths are
used); `sys-locale` and `fontdb`'s `fontconfig` feature are pure Rust and
fine. The workspace is given `OPENTERN_DATA_DIR` before anything else runs,
so the workspace lands in the app's private files directory regardless of
what `directories` computes.

## rquickjs

`rquickjs-sys` 0.14 ships no `aarch64-linux-android` bindings. The crate is
built with its `bindgen` feature (enabled from the mobile crate's dependency,
which unifies across the graph). bindgen runs host libclang, which needs the
NDK sysroot headers or it finds the host's glibc `stdio.h` and fails:

```
BINDGEN_EXTRA_CLANG_ARGS="--sysroot=<ndk>/toolchains/llvm/prebuilt/linux-x86_64/sysroot \
  -isystem .../sysroot/usr/include/aarch64-linux-android \
  -isystem .../sysroot/usr/include -D__ANDROID_API__=26"
```

`LIBCLANG_PATH` must point at `libclang.so` (`libclang-dev`).

## Packaging traps

- **`libc++_shared.so` must be in the APK.** Luau/QuickJS link against it and
  Android does not provide it to apps. `DT_NEEDED` shows it; without the copy
  the app fails to load the native library.
- **16 KB pages.** `-C link-arg=-Wl,-z,max-page-size=16384` is set for the
  target; check with `llvm-readelf -l` that LOAD align is `0x4000`.
- **No Gradle.** The APK is `NativeActivity` with `android:hasCode="false"`,
  built by `aapt2` + `zip` + `zipalign` + `apksigner`. The activity's
  `android.app.lib_name` is `opentern_android`, matching the cdylib name.
- The debug keystore lives at `mobile/.debug.keystore` (gitignored) so
  reinstalls keep the same signature.

## Touch has no hover

The legend's row buttons (show, settings, source, remove, more) were shown
while the pointer was over the row, which a touch screen never does. The
shared code now lights a row on a tap too: `chart/ui.rs::row_lit` pins it
for five seconds on `Event::Touch` with `TouchPhase::Start` inside the row.
Desktop sends no touch events, so its behaviour is unchanged. Use the same
pattern for any other hover-only control that must work on the phone.

## Dialogs on small screens

`dialogs::frame` clamps every dialog's width to the screen, and
`dialogs::body_height(ctx, reserve)` sizes its scrolling body so the title
and buttons stay on screen. Chart settings switches to a row of tabs when
the dialog is narrow. Never clamp to `ui.available_width()` inside an area:
that is the area's own width from the last frame, so the dialog shrinks
every frame. Use `ui.ctx().content_rect()` instead.

## Long press and back

`mobile/opentern-android/src/touch.rs` (Android only, called from
`App::raw_input_hook` and `App::logic` behind `cfg(target_os = "android")`):

- A double tap (two taps within 0.4 s and 40 points) is sent to egui as a
  right click, so `secondary_clicked()` menus open. The second tap's press
  is released far off screen first, so it doesn't also click what's under
  the finger and the real release can't land on the menu. The menu opens where the finger is now.
- The drawing bar wraps its controls (`horizontal_wrapped`, width capped to
  the screen) and is constrained to the screen, so it stays usable in
  portrait. A text drawing placed there starts in typing mode.
- Symbol search doesn't grab focus on Android: the keyboard opens on a tap
  of the field and closes on a tap elsewhere; the manifest resizes the
  window for the keyboard (`windowSoftInputMode="adjustResize"`).
- Android's back key arrives as `Key::BrowserBack` (winit maps keycode 4);
  winit marks it handled, so the system no longer finishes the activity.
  Back closes a popup, then a dialog (with `cancel`), then Settings, then
  the overview, and otherwise sends `ViewportCommand::Close`.

## Not verified on a device

There is no KVM in the build environment, so no emulator and no device run.
Static checks done: `cargo check`, ELF ABI, exported `android_main` and
`ANativeActivity_onCreate`, `DT_NEEDED`, 16 KB alignment, `zipalign -c`,
`apksigner verify`, manifest attributes. Runtime behaviour on a phone is
still to be tested.

If it crashes at launch, `adb logcat | grep -iE "opentern|rust|AndroidRuntime"`
and the app's `opentern-diagnostics.log` (in the app's private files dir) are
the places to look.
