//! Opentern on Android.
//!
//! The desktop app is a binary crate, so instead of editing it (which the
//! maintainer asked us not to do), this crate pulls its modules in from
//! `crates/app/src` with `#[path]`. The modules are compiled verbatim: their
//! `crate::` paths and their `mod` trees resolve exactly as they do in the
//! desktop binary, and every `include_str!`/`include_bytes!` inside them
//! still points at the original files.
//!
//! What is different is only the entry point: Android has no `main`, so
//! `android_main` below opens the same workspace and hands it to the same
//! `app::App`.

#![allow(clippy::all)]

/// The desktop's `Ctrl`/`Cmd` shortcut label. Android has no command key.
#[allow(unused_macros)]
macro_rules! shortcut {
    ($k:literal) => {
        concat!("Ctrl ", $k)
    };
}

#[path = "../../../crates/app/src/alerts.rs"]
mod alerts;
#[path = "../../../crates/app/src/analysis.rs"]
mod analysis;
#[path = "../../../crates/app/src/app.rs"]
mod app;
#[path = "../../../crates/app/src/backup.rs"]
mod backup;
#[path = "../../../crates/app/src/chart/mod.rs"]
mod chart;
#[path = "../../../crates/app/src/claude/mod.rs"]
mod claude;
#[path = "../../../crates/app/src/complete.rs"]
mod complete;
#[path = "../../../crates/app/src/daemon.rs"]
mod daemon;
#[path = "../../../crates/app/src/debugger.rs"]
mod debugger;
#[path = "../../../crates/app/src/diag.rs"]
mod diag;
#[path = "../../../crates/app/src/dialogs/mod.rs"]
mod dialogs;
#[path = "../../../crates/app/src/dom/mod.rs"]
mod dom;
#[path = "../../../crates/app/src/drawbar.rs"]
mod drawbar;
#[path = "../../../crates/app/src/editor.rs"]
mod editor;
#[path = "../../../crates/app/src/equity.rs"]
mod equity;
#[path = "../../../crates/app/src/favbar.rs"]
mod favbar;
#[path = "../../../crates/app/src/feeds.rs"]
mod feeds;
#[path = "../../../crates/app/src/format.rs"]
mod format;
#[path = "../../../crates/app/src/i18n.rs"]
mod i18n;
#[path = "../../../crates/app/src/icons.rs"]
mod icons;
#[path = "../../../crates/app/src/indices.rs"]
mod indices;
#[path = "../../../crates/app/src/instance.rs"]
mod instance;
#[path = "../../../crates/app/src/keys.rs"]
mod keys;
#[path = "../../../crates/app/src/lab.rs"]
mod lab;
#[path = "../../../crates/app/src/layouts.rs"]
mod layouts;
#[path = "../../../crates/app/src/logos.rs"]
mod logos;
#[path = "../../../crates/app/src/logos_bundled.rs"]
mod logos_bundled;
#[path = "../../../crates/app/src/motion.rs"]
mod motion;
#[path = "../../../crates/app/src/multi.rs"]
mod multi;
#[path = "../../../crates/app/src/nearby.rs"]
mod nearby;
#[path = "../../../crates/app/src/notes.rs"]
mod notes;
#[path = "../../../crates/app/src/notify_page.rs"]
mod notify_page;
#[path = "../../../crates/app/src/objects.rs"]
mod objects;
#[path = "../../../crates/app/src/onboarding.rs"]
mod onboarding;
#[path = "../../../crates/app/src/overview.rs"]
mod overview;
#[path = "../../../crates/app/src/paper.rs"]
mod paper;
#[path = "../../../crates/app/src/pine_host.rs"]
mod pine_host;
#[path = "../../../crates/app/src/popups.rs"]
mod popups;
#[path = "../../../crates/app/src/proxywatch.rs"]
mod proxywatch;
#[path = "../../../crates/app/src/pywatch.rs"]
mod pywatch;
#[path = "../../../crates/app/src/screener.rs"]
mod screener;
#[path = "../../../crates/app/src/scripting.rs"]
mod scripting;
#[path = "../../../crates/app/src/seasonal.rs"]
mod seasonal;
#[path = "../../../crates/app/src/sessions.rs"]
mod sessions;
#[path = "../../../crates/app/src/settings.rs"]
mod settings;
#[path = "../../../crates/app/src/shell.rs"]
mod shell;
#[path = "../../../crates/app/src/side.rs"]
mod side;
#[path = "../../../crates/app/src/snapshot.rs"]
mod snapshot;
#[path = "../../../crates/app/src/sound.rs"]
mod sound;
#[path = "../../../crates/app/src/sources.rs"]
mod sources;
#[path = "../../../crates/app/src/strategy.rs"]
mod strategy;
#[path = "../../../crates/app/src/sysfonts.rs"]
mod sysfonts;
#[path = "../../../crates/app/src/theme.rs"]
mod theme;
#[path = "../../../crates/app/src/timezones.rs"]
mod timezones;
#[path = "../../../crates/app/src/titlebar.rs"]
mod titlebar;
mod touch;
#[path = "../../../crates/app/src/transfer.rs"]
mod transfer;
#[path = "../../../crates/app/src/updater.rs"]
mod updater;
#[path = "../../../crates/app/src/watcher.rs"]
mod watcher;
#[path = "../../../crates/app/src/watchlists.rs"]
mod watchlists;
#[path = "../../../crates/app/src/whatsnew.rs"]
mod whatsnew;
#[path = "../../../crates/app/src/widgets.rs"]
mod widgets;
#[path = "../../../crates/app/src/windows.rs"]
mod windows;
#[path = "../../../crates/app/src/workspaces.rs"]
mod workspaces;

#[cfg(target_os = "android")]
mod android;
