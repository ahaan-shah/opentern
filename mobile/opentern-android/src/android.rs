//! The Android entry point.
//!
//! `android-activity`'s NativeActivity glue calls this on its own thread.
//! Everything else (workspace, settings, UI) is the desktop app's own code.

use opentern_core::Store;
use std::path::PathBuf;

#[unsafe(no_mangle)]
pub extern "C" fn android_main(app: winit::platform::android::activity::AndroidApp) {
    // The app's private files directory is the one place it may write and
    // the one the system keeps when the app is updated. `OPENTERN_DATA_DIR`
    // is how the shared core finds the workspace (see `data_dir()`).
    let dir: PathBuf = app
        .internal_data_path()
        .map(|p| p.join(opentern_core::app_name()))
        .unwrap_or_else(|| PathBuf::from("/data/local/tmp/opentern"));
    // SAFETY: nothing else has started a thread that reads the environment
    // yet; this runs first, before the store or any worker thread exists.
    unsafe { std::env::set_var("OPENTERN_DATA_DIR", &dir) };

    crate::diag::init(&dir);
    crate::diag::note("ANDROID", &format!("workspace {}", dir.display()));

    let store = match Store::open(&dir) {
        Ok(s) => s,
        Err(e) => {
            crate::diag::note("COULDN'T OPEN THE WORKSPACE", &e.to_string());
            return;
        }
    };

    let demo = std::env::var_os("OPENTERN_DEMO").is_some();
    let options = eframe::NativeOptions {
        android_app: Some(app),
        viewport: egui::ViewportBuilder::default()
            .with_title("Opentern")
            .with_inner_size([1440.0, 900.0]),
        multisampling: 0,
        // The desktop paces its own frames; a vsync'd swap can block.
        glow_options: eframe::egui_glow::GlowConfiguration {
            vsync: false,
            ..Default::default()
        },
        ..Default::default()
    };

    let result = eframe::run_native(
        "opentern",
        options,
        Box::new(move |cc| Ok(Box::new(crate::app::App::new(cc, store, demo)))),
    );
    if let Err(e) = result {
        crate::diag::note("COULDN'T START", &e.to_string());
    }
}
