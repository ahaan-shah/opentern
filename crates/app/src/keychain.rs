//! The keychain, never waited for on the UI thread: it can be slow, stuck,
//! or asking for its password. Work runs on a thread of its own, and what
//! comes of it is handled in `run_logic` (`App::poll_keychain`).

use crate::app::App;
use opentern_core::secrets;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Where secrets are. The app has one, the system's keychain; a stand-in
/// exists in tests only.
pub(crate) trait Store: Send + Sync {
    /// The secret; an error when the keychain can't say.
    fn read(&self, key: &str) -> Result<Option<String>, String>;
    /// `read` without asking for an unlock password.
    fn peek(&self, key: &str) -> Result<Option<String>, String>;
    fn get(&self, key: &str) -> Option<String> {
        self.read(key).ok().flatten()
    }
    fn has(&self, key: &str) -> Option<bool>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    /// It never waits (headless runs have no keychain).
    fn instant(&self) -> bool {
        false
    }
}

pub(crate) struct System;

impl Store for System {
    fn read(&self, key: &str) -> Result<Option<String>, String> {
        secrets::read(key)
    }
    fn peek(&self, key: &str) -> Result<Option<String>, String> {
        secrets::peek(key)
    }
    fn has(&self, key: &str) -> Option<bool> {
        secrets::has(key)
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        secrets::set(key, value)
    }
    fn instant(&self) -> bool {
        crate::app::headless()
    }
}

/// Work under way.
struct Waiting {
    /// It saves something: closing the app gives it a moment.
    saves: bool,
    /// Handles what came of it; false while there's nothing yet.
    poll: Box<dyn FnMut(&mut App) -> bool>,
}

pub(crate) struct Keychain {
    pub(crate) store: Arc<dyn Store>,
    waiting: Vec<Waiting>,
    /// Which keys are saved, as last seen (`None`: it couldn't say).
    saved: HashMap<&'static str, Option<bool>>,
    asking: HashSet<&'static str>,
    /// Saves begun and finished: a look that overlaps one is taken again.
    writes: u64,
    /// Goes up whenever `saved` changes, for forms to look again.
    pub(crate) news: u64,
    /// The latest read of the providers' keys; an older one's is dropped.
    pub(crate) reads: u64,
    /// Proxies saved: a password read before the last one is dropped.
    pub(crate) proxies: u64,
}

impl Default for Keychain {
    fn default() -> Keychain {
        Keychain {
            store: Arc::new(System),
            waiting: Vec::new(),
            saved: HashMap::new(),
            asking: HashSet::new(),
            writes: 0,
            news: 0,
            reads: 0,
            proxies: 0,
        }
    }
}

/// A form's save under way.
pub(crate) struct Saving {
    done: mpsc::Receiver<Result<(), String>>,
    since: Instant,
}

impl Saving {
    /// What came of it, once it's done (`saving` is empty then).
    pub(crate) fn finished(saving: &mut Option<Saving>) -> Option<Result<(), String>> {
        match saving.as_ref()?.done.try_recv() {
            Err(mpsc::TryRecvError::Empty) => None,
            r => {
                *saving = None;
                Some(r.unwrap_or_else(|_| Err(secrets::BROKEN.into())))
            }
        }
    }

    /// Keeps a form as it is while it's being saved. It only looks that way
    /// when that takes a while, so a quick save doesn't flicker.
    pub(crate) fn hold(saving: &Option<Saving>, ui: &mut egui::Ui) {
        const QUICK: Duration = Duration::from_millis(400);
        let Some(s) = saving else { return };
        if let Some(left) = QUICK.checked_sub(s.since.elapsed()) {
            ui.visuals_mut().disabled_alpha = 1.0;
            ui.ctx().request_repaint_after(left);
        }
        ui.disable();
    }
}

/// Wakes the window, whatever became of the work.
struct Wake(egui::Context);
impl Drop for Wake {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

impl App {
    /// Runs `work` on its own thread, then `done` here with what it made
    /// (nothing if it failed).
    pub(crate) fn with_keychain<T: Send + 'static>(
        &mut self,
        saves: bool,
        work: impl FnOnce(&dyn Store) -> T + Send + 'static,
        done: impl FnOnce(&mut App, Option<T>) + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let (store, ctx) = (self.keychain.store.clone(), self.egui_ctx.clone());
        let _ = std::thread::Builder::new().name("keychain-app".into()).spawn(move || {
            // Dropped last, once the result is in (or lost to a panic).
            let _wake = Wake(ctx);
            let tx = tx;
            let _ = tx.send(work(&*store));
        });
        let mut done = Some(done);
        self.keychain.waiting.push(Waiting {
            saves,
            poll: Box::new(move |app| {
                let got = match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => return false,
                    r => r.ok(),
                };
                if let Some(done) = done.take() {
                    done(app, got);
                }
                true
            }),
        });
    }

    /// Handles what's come of the work so far.
    pub(crate) fn poll_keychain(&mut self) {
        let mut waiting = std::mem::take(&mut self.keychain.waiting);
        waiting.retain_mut(|w| !(w.poll)(self));
        // (Handling one can start another.)
        waiting.append(&mut self.keychain.waiting);
        self.keychain.waiting = waiting;
    }

    /// Closing the app: a save just begun gets a moment to finish.
    pub(crate) fn finish_keychain(&mut self, limit: Duration) {
        let end = Instant::now() + limit;
        self.poll_keychain();
        while self.keychain.waiting.iter().any(|w| w.saves) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
            self.poll_keychain();
        }
    }

    /// Whether a key is saved, as last seen: `None` before the first look,
    /// and when the keychain couldn't say.
    pub(crate) fn key_saved(&self, key: &str) -> Option<bool> {
        self.keychain.saved.get(key).copied().flatten()
    }

    /// Whether it's been looked for, whatever the keychain said.
    pub(crate) fn key_looked(&self, key: &str) -> bool {
        self.keychain.saved.contains_key(key)
    }

    /// Looks which keys are saved; `keychain.news` goes up when it's known.
    pub(crate) fn look_for_keys(&mut self, keys: &[&'static str]) {
        if self.keychain.store.instant() {
            for k in keys {
                self.keychain.saved.insert(k, Some(false));
            }
            return;
        }
        let keys: Vec<_> = keys
            .iter()
            .copied()
            .filter(|k| self.keychain.asking.insert(k))
            .collect();
        if keys.is_empty() {
            return;
        }
        let writes = self.keychain.writes;
        let ask = keys.clone();
        self.with_keychain(
            false,
            move |store| ask.iter().map(|k| store.has(k)).collect::<Vec<_>>(),
            move |app, found| {
                for k in &keys {
                    app.keychain.asking.remove(k);
                }
                if app.keychain.writes != writes {
                    return app.look_for_keys(&keys);
                }
                let found = found.unwrap_or_else(|| vec![None; keys.len()]);
                app.keychain.saved.extend(keys.into_iter().zip(found));
                app.keychain.news += 1;
            },
        );
    }

    /// Writes the keys (an empty one is removed), in order and up to the
    /// first that fails, then does the rest of the save with `then`. It goes
    /// through even if the form is closed meanwhile. `failed` words the
    /// keychain's error.
    pub(crate) fn save_keys(
        &mut self,
        keys: Vec<(&'static str, String)>,
        failed: fn(String) -> String,
        then: impl FnOnce(&mut App) -> Result<(), String> + 'static,
    ) -> Saving {
        let (tx, done) = mpsc::channel();
        let since = Instant::now();
        if keys.is_empty() {
            let _ = tx.send(then(self));
            return Saving { done, since };
        }
        self.keychain.writes += 1;
        self.with_keychain(
            true,
            move |store| {
                let mut written = Vec::new();
                for (k, v) in keys {
                    if let Err(e) = store.set(k, &v) {
                        return (written, Err(e));
                    }
                    written.push((k, Some(!v.is_empty())));
                }
                (written, Ok(()))
            },
            move |app, r| {
                let (written, r) = r.unwrap_or_else(|| (Vec::new(), Err(secrets::BROKEN.into())));
                app.keychain.writes += 1;
                app.keychain.saved.extend(written);
                app.keychain.news += 1;
                let _ = tx.send(r.map_err(failed).and_then(|()| then(app)));
            },
        );
        Saving { done, since }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::alerts::{EMAIL_PASSWORD, TELEGRAM_CHAT, TELEGRAM_TOKEN};
    use crate::drive::Driver;
    use crate::settings::Cat;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A keychain that can be stuck, and refuse.
    #[derive(Default)]
    pub(crate) struct StandIn {
        pub(crate) keys: Mutex<HashMap<String, String>>,
        /// Held by a test: every call waits.
        pub(crate) stuck: Mutex<()>,
        /// Held by a test: looking for the email password waits.
        slow: Mutex<()>,
        looked: AtomicUsize,
        pub(crate) refuses: Mutex<Option<&'static str>>,
    }

    impl StandIn {
        fn wait(&self) {
            drop(self.stuck.lock().unwrap_or_else(|e| e.into_inner()));
        }
        pub(crate) fn saved(&self, key: &str) -> Option<String> {
            self.keys.lock().unwrap().get(key).cloned()
        }
    }

    impl Store for StandIn {
        fn read(&self, key: &str) -> Result<Option<String>, String> {
            self.wait();
            Ok(self.saved(key))
        }
        fn peek(&self, key: &str) -> Result<Option<String>, String> {
            self.read(key)
        }
        fn has(&self, key: &str) -> Option<bool> {
            self.wait();
            if key == EMAIL_PASSWORD {
                drop(self.slow.lock().unwrap_or_else(|e| e.into_inner()));
            }
            self.looked.fetch_add(1, Ordering::SeqCst);
            Some(self.saved(key).is_some())
        }
        fn set(&self, key: &str, value: &str) -> Result<(), String> {
            self.wait();
            match *self.refuses.lock().unwrap() {
                Some("panic") => panic!("a made-up panic"),
                Some(e) => return Err(e.into()),
                None => {}
            }
            let mut keys = self.keys.lock().unwrap();
            match value {
                "" => keys.remove(key),
                v => keys.insert(key.into(), v.into()),
            };
            Ok(())
        }
    }

    pub(crate) fn stand_in(d: &mut Driver) -> Arc<StandIn> {
        let k = Arc::new(StandIn::default());
        d.app.keychain.store = k.clone();
        k
    }

    fn dots(d: &mut Driver) -> usize {
        d.texts().iter().filter(|s| s.contains("••••")).count()
    }

    /// The window keeps drawing while the keychain is stuck; the saved key
    /// shows once it answers.
    #[test]
    fn a_stuck_keychain_never_stops_the_window() {
        let mut d = Driver::new("keychain-stuck");
        let k = stand_in(&mut d);
        k.keys.lock().unwrap().insert(TELEGRAM_TOKEN.into(), "made-up".into());
        {
            let _stuck = k.stuck.lock().unwrap();
            d.app.open_settings(Cat::Notifications);
            for _ in 0..5 {
                d.frame(vec![]);
            }
            assert_eq!(dots(&mut d), 0);
            assert_eq!(d.app.key_saved(TELEGRAM_TOKEN), None);
            // Nor does the alert dialog.
            d.app.store.set_value(TELEGRAM_CHAT, "1").unwrap();
            d.app.open_alert_dialog(None);
            d.frame(vec![]);
            d.app.modal = None;
        }
        d.wait(|a| a.key_saved(TELEGRAM_TOKEN).is_some());
        assert_eq!(dots(&mut d), 1, "{:?}", d.texts());
    }

    /// A look that began before a save and ends after it doesn't bring back
    /// what was there before.
    #[test]
    fn an_old_look_is_taken_again() {
        let mut d = Driver::new("keychain-old-look");
        let k = stand_in(&mut d);
        {
            let _slow = k.slow.lock().unwrap();
            d.app.look_for_keys(&[TELEGRAM_TOKEN, EMAIL_PASSWORD]);
            d.wait(|_| k.looked.load(Ordering::SeqCst) == 1);
            let keys = vec![(TELEGRAM_TOKEN, "made-up".to_string())];
            let _s = d.app.save_keys(keys, |e| e, |_| Ok(()));
            d.wait(|a| a.key_saved(TELEGRAM_TOKEN) == Some(true));
        }
        d.wait(|a| a.keychain.waiting.is_empty());
        assert_eq!(d.app.key_saved(TELEGRAM_TOKEN), Some(true));
        assert_eq!(d.app.key_saved(EMAIL_PASSWORD), Some(false));
    }

    /// A save goes through with its form gone, the key before the rest.
    #[test]
    fn a_save_outlives_its_form() {
        let mut d = Driver::new("keychain-outlives");
        let k = stand_in(&mut d);
        {
            let _stuck = k.stuck.lock().unwrap();
            d.app.look_for_keys(&[TELEGRAM_TOKEN]);
            let keys = vec![(TELEGRAM_TOKEN, "made-up".to_string())];
            drop(d.app.save_keys(
                keys,
                |e| e,
                |a| a.store.set_value(TELEGRAM_CHAT, "7").map_err(|e| e.to_string()),
            ));
            d.frame(vec![]);
            assert_eq!(d.app.store.value(TELEGRAM_CHAT), None, "the key goes first");
        }
        d.wait(|a| a.key_saved(TELEGRAM_TOKEN) == Some(true) && a.keychain.waiting.is_empty());
        assert_eq!(d.app.store.value(TELEGRAM_CHAT).as_deref(), Some("7"));
        assert_eq!(k.saved(TELEGRAM_TOKEN).as_deref(), Some("made-up"));
    }

    /// A refused key: nothing after it is written, and the form gets the
    /// error. A panic on the thread is one too.
    #[test]
    fn a_refused_key_stops_the_save() {
        let mut d = Driver::new("keychain-refused");
        let k = stand_in(&mut d);
        for (why, want) in [("No.", "no: No."), ("panic", "no: The keychain returned an error.")] {
            *k.refuses.lock().unwrap() = Some(why);
            let keys = vec![(TELEGRAM_TOKEN, "made-up".to_string())];
            let mut s = Some(
                d.app
                    .save_keys(keys, |e| format!("no: {e}"), |_| panic!("not after a refusal")),
            );
            d.wait(|a| a.keychain.waiting.is_empty());
            assert_eq!(Saving::finished(&mut s), Some(Err(want.into())));
            assert!(s.is_none());
            assert_eq!(d.app.key_saved(TELEGRAM_TOKEN), None);
        }
    }

    /// Closing the app right after Save doesn't lose the key, and a stuck
    /// keychain doesn't keep it open.
    #[test]
    fn closing_waits_a_moment_for_a_save() {
        let mut d = Driver::new("keychain-closing");
        let k = stand_in(&mut d);
        let keys = || vec![(TELEGRAM_TOKEN, "made-up".to_string())];
        let _s = d.app.save_keys(
            keys(),
            |e| e,
            |a| a.store.set_value(TELEGRAM_CHAT, "7").map_err(|e| e.to_string()),
        );
        d.app.finish_keychain(Duration::from_secs(60));
        assert_eq!(k.saved(TELEGRAM_TOKEN).as_deref(), Some("made-up"));
        assert_eq!(d.app.store.value(TELEGRAM_CHAT).as_deref(), Some("7"));
        let _stuck = k.stuck.lock().unwrap();
        let _s = d.app.save_keys(keys(), |e| e, |_| Ok(()));
        d.app.finish_keychain(Duration::from_millis(50));
        assert!(!d.app.keychain.waiting.is_empty());
    }
}
