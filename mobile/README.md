# Opentern for Android

## 快速开始（中文）

```bash
# 1. 装工具链（只需一次）
mobile/scripts/install-toolchain.sh

# 2. 构建并打包（在仓库根目录执行）
mobile/scripts/build-apk.sh --release
#    产物：mobile/opentern.apk
```

安装：手机打开“允许安装未知应用”，把 `mobile/opentern.apk` 拷过去点开安装；
或连上电脑执行 `adb install -r mobile/opentern.apk`。首次打开是引导页，选你关注的
市场即可。

这是第一版手机移植，**界面仍按桌面（鼠标、大窗口）设计，建议横屏使用**。Python
脚本、AI 代理面板、文件选择框、系统通知、剪贴板、自更新在手机上暂不可用，详见
下面的 “What does not (yet)”。

如果打不开，用 `adb logcat | grep -iE "opentern|rust|AndroidRuntime"` 看日志。

## How it reuses the desktop code

This folder is the phone build. It is a **separate Cargo workspace**: the
desktop tree (`crates/`, root `Cargo.toml`) is not edited or rebuilt by
anything here, so the desktop app cannot be affected.

## How it reuses the desktop code

The desktop app is a binary crate with no library target, so instead of
editing `crates/app/Cargo.toml` the mobile crate pulls the desktop modules in
with `#[path]`:

```rust
#[path = "../../../crates/app/src/app.rs"]
mod app;
```

The modules compile verbatim. Their `crate::` paths resolve to the same
module names, their `mod` trees resolve next to the original files, and every
`include_str!`/`include_bytes!` still points at the original assets. Only the
entry point is new (`opentern-android/src/android.rs`): Android calls
`android_main` instead of `main`.

Desktop-only crates are replaced for this workspace by small shims in
`vendor/`, wired up with `[patch.crates-io]`:

| Crate | Why | Android shim |
|---|---|---|
| `keyring` | no OS keychain | JSON file in the app's private data dir (mode 0600) |
| `arboard` | no clipboard backend | reports "nothing on the clipboard" |
| `rfd` | no file dialog backend | pickers report "cancelled" |
| `notify-rust` | D-Bus notifications | accepts and reports success (alerts stay in-app) |

`eframe` is built with `android-native-activity`; the APK uses Android's
`NativeActivity` with `android:hasCode="false"`, so no Java or Gradle project
is needed.

## Build

```bash
mobile/scripts/install-toolchain.sh   # once: Rust, Android SDK/NDK, JDK
mobile/scripts/build-apk.sh           # -> mobile/opentern.apk
```

`build-apk.sh check` only type-checks (much faster while iterating), and
`build-apk.sh --release` builds optimized.

The script sets the NDK cross-compiler, `libclang` for `rquickjs`'s generated
bindings, and the Android sysroot headers itself.

## Install

```bash
adb install -r mobile/opentern.apk
```

or copy `opentern.apk` to the phone and open it (allow "install unknown apps"
for the file manager). It is signed with a local debug key; that is fine for
personal use.

## What works

- Charts, watchlists, layouts, drawings, themes, settings, the chart engine.
- Live data: Binance, Yahoo, and the other keyless providers.
- Pine, Luau, JavaScript and TypeScript scripts (all in-process).
- Backtests, Strategy Report, paper trading.
- Alerts are evaluated; they show inside the app.

## What does not (yet)

- **Python scripts**: the desktop host starts a `python3` subprocess; Android
  has no such binary. The editor shows the host's error.
- **Agent panel** (Claude Code, Codex, Antigravity): it launches those CLIs,
  which are not on the phone.
- **File pickers** (Export/Import, attach files): the Storage Access Framework
  is not bridged yet, so the pickers report "cancelled".
- **Text clipboard** copy/paste: needs a Java bridge.
- **System notifications**: alerts do not leave the app.
- **Self-update**, separate chart windows and the tray icon: desktop only.
- **Touch layout**: the UI was designed for a mouse and a 1000×640+ window.
  Taps work as clicks, but hover-only affordances, right-click menus and
  keyboard shortcuts need a touch layer that is not written yet. Landscape
  gives the layout the most room.

## Layout

```
mobile/
  Cargo.toml              separate workspace + [patch.crates-io]
  Cargo.lock              copied from the desktop tree for version parity
  AndroidManifest.xml     NativeActivity, no Java code
  res/                    app name and launcher icon
  opentern-android/       the cdylib crate (android_main + #[path] modules)
  vendor/                 keyring, arboard, rfd, notify-rust shims
  scripts/                toolchain install, icon, build + APK packaging
```
