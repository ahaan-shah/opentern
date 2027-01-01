//! The keychain, never waited for on the UI thread: it can be slow, stuck,
//! or asking for its password. Work runs on a thread of its own, and what
//! comes of it is handled in `run_logic` (`App::poll_keychain`).
//!
//! **Keys it couldn't give** (locked, slow or not there yet) are waited for
//! by [`wait_for`], on a thread that sleeps until the keychain says it
//! changed (Linux) or the window is returned to. It only ever looks without
//! asking, so a dismissed unlock dialog doesn't come back.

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
    /// Calls `news` when it may have changed, until what this gives back is
    /// dropped. `None` where nothing tells.
    fn watch(&self, _news: Box<dyn Fn() + Send>) -> Option<Box<dyn Send>> {
        None
    }
}

/// Never asks to unlock.
pub(crate) struct Quiet<'a>(pub(crate) &'a dyn Store);

impl Store for Quiet<'_> {
    fn read(&self, key: &str) -> Result<Option<String>, String> {
        self.0.peek(key)
    }
    fn peek(&self, key: &str) -> Result<Option<String>, String> {
        self.0.peek(key)
    }
    fn has(&self, key: &str) -> Option<bool> {
        self.0.peek(key).ok().map(|s| s.is_some())
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0.set(key, value)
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
    fn watch(&self, news: Box<dyn Fn() + Send>) -> Option<Box<dyn Send>> {
        secrets::watch(news).map(|w| Box::new(w) as Box<dyn Send>)
    }
}

/// What [`wait_for`] is told.
pub(crate) enum Word {
    /// Keys that couldn't be read.
    Keys(Vec<&'static str>),
    /// The keychain says something changed.
    Changed,
    /// Somebody is back at the window: a good moment to look.
    Back,
    Stop,
}

/// How long after a look in vain the next one is at the earliest, doubling up
/// to `LONGEST`: a keychain that has news all the time is no reason to look
/// all the time.
const REST: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1_000 });
const LONGEST: Duration = Duration::from_secs(60);

/// Looks for the keys it's told of until each can be read, and says which
/// can (`heard`; false ends it). It never asks for an unlock and does nothing
/// at all between words, but with `every` it also looks now and then, less
/// often each time (the background alerts: nobody comes back to a window).
/// Runs on a thread of its own, for good.
pub(crate) fn wait_for(
    store: &dyn Store,
    tell: &mpsc::Sender<Word>,
    words: &mpsc::Receiver<Word>,
    every: Option<Duration>,
    mut heard: impl FnMut(Vec<&'static str>) -> bool,
) {
    let mut missing: Vec<&'static str> = Vec::new();
    let mut watch = None;
    let (mut rest, mut pause) = (REST, every);
    // A look is due, but not before this.
    let (mut due, mut not_before) = (false, Instant::now());
    loop {
        let wait = match (due, pause) {
            (true, _) => Some(not_before.saturating_duration_since(Instant::now())),
            (false, Some(p)) if !missing.is_empty() => Some(p),
            _ => None,
        };
        let word = match wait {
            Some(w) => words.recv_timeout(w),
            None => words.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match word {
            Ok(Word::Keys(keys)) => {
                for k in keys {
                    if !missing.contains(&k) {
                        missing.push(k);
                    }
                }
                (rest, pause, due, not_before) = (REST, every, true, Instant::now());
            }
            Ok(Word::Back) => (rest, due, not_before) = (REST, true, Instant::now()),
            Ok(Word::Changed) => due = true,
            Ok(Word::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // (Not due: `every` came round.)
                pause = pause.map(|p| if due { p } else { (p * 2).min(every.unwrap_or(p) * 10) });
                due = true;
                not_before = not_before.min(Instant::now());
            }
        }
        if missing.is_empty() {
            due = false;
            continue;
        }
        if !due || Instant::now() < not_before {
            continue;
        }
        due = false;
        // Listening first: an unlock from here on isn't missed.
        if watch.is_none() {
            let tell = tell.clone();
            watch = store.watch(Box::new(move || {
                let _ = tell.send(Word::Changed);
            }));
        }
        let mut found = Vec::new();
        for k in &missing {
            match store.peek(k) {
                Ok(_) => found.push(*k),
                // Others may be in another, unlocked one.
                Err(e) if e == secrets::LOCKED => {}
                // No keychain, or no answer: the same for each.
                Err(_) => break,
            }
        }
        if found.is_empty() {
            not_before = Instant::now() + rest;
            rest = (rest * 2).min(LONGEST);
            continue;
        }
        missing.retain(|k| !found.contains(k));
        if missing.is_empty() {
            watch = None;
        }
        (rest, pause) = (REST, every);
        if !heard(found) {
            return;
        }
    }
}

/// The app's end of a [`wait_for`].
struct Waiter {
    tell: mpsc::Sender<Word>,
    heard: mpsc::Receiver<Vec<&'static str>>,
}

impl Drop for Waiter {
    fn drop(&mut self) {
        let _ = self.tell.send(Word::Stop);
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
    /// Waits for the keys it couldn't give, once there were any.
    waiter: Option<Waiter>,
    /// How often some of those came after all.
    pub(crate) unlocked: u64,
    /// The window had the keyboard, last time round.
    focused: bool,
    /// What the hub was last given.
    #[cfg(test)]
    pub(crate) given: Option<opentern_data::Credentials>,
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
            waiter: None,
            unlocked: 0,
            focused: false,
            #[cfg(test)]
            given: None,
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
        while let Some(keys) = self.keychain.waiter.as_ref().and_then(|w| w.heard.try_recv().ok()) {
            self.keys_readable(&keys);
        }
    }

    /// Keys the keychain couldn't give: looked for again by itself, without
    /// asking, once it may have them.
    pub(crate) fn wait_for_keys(&mut self, keys: Vec<&'static str>) {
        if keys.is_empty() || self.keychain.store.instant() {
            return;
        }
        if self.keychain.waiter.is_none() {
            let (tell, words) = mpsc::channel();
            let (tx, heard) = mpsc::channel();
            let (store, ctx, own) = (self.keychain.store.clone(), self.egui_ctx.clone(), tell.clone());
            let _ = std::thread::Builder::new().name("keychain-wait".into()).spawn(move || {
                wait_for(&*store, &own, &words, None, |keys| {
                    let there = tx.send(keys).is_ok();
                    ctx.request_repaint();
                    there
                });
            });
            self.keychain.waiter = Some(Waiter { tell, heard });
        }
        if let Some(w) = &self.keychain.waiter {
            let _ = w.tell.send(Word::Keys(keys));
        }
    }

    /// The window was returned to, perhaps from unlocking the keychain:
    /// where nothing says so (macOS, Windows, some wallets), that's when to
    /// look.
    pub(crate) fn mind_keychain(&mut self, focused: bool) {
        if focused && !self.keychain.focused {
            self.look_again();
        }
        self.keychain.focused = focused;
    }

    fn look_again(&self) {
        if let Some(w) = &self.keychain.waiter {
            let _ = w.tell.send(Word::Back);
        }
    }

    /// Keys that couldn't be read now can be: what they're for starts
    /// working, as if they'd been there at the start.
    fn keys_readable(&mut self, keys: &[&'static str]) {
        use opentern_data::creds::keys as of;
        crate::diag::crumb("the keychain can be read now");
        self.keychain.unlocked += 1;
        self.keychain.news += 1;
        let mine = [
            of::ALPACA_KEY,
            of::ALPACA_SECRET,
            of::OANDA_TOKEN,
            of::UPSTOX_TOKEN,
            of::PROXY_PASSWORD,
        ];
        if keys.iter().any(|k| mine.contains(k)) {
            // The charts connect again once the proxy lets them in. (New
            // keys restart what they serve by themselves.)
            self.send_credentials_quietly(keys.contains(&of::PROXY_PASSWORD));
        }
        // (Alerts read Telegram's and email's themselves: forms ask.)
        let unknown: Vec<_> = self
            .keychain
            .saved
            .iter()
            .filter(|s| s.1.is_none())
            .map(|s| *s.0)
            .collect();
        self.look_for_keys(&unknown);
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
                let unread = keys
                    .iter()
                    .zip(&found)
                    .filter(|f| f.1.is_none())
                    .map(|f| *f.0)
                    .collect();
                app.wait_for_keys(unread);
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
                if !written.is_empty() {
                    // It's unlocked, then.
                    app.look_again();
                }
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
        /// It gives nothing, for this reason.
        shut: Mutex<Option<&'static str>>,
        /// Reads that would have shown an unlock dialog, and looks that
        /// wouldn't.
        dialogs: AtomicUsize,
        peeks: AtomicUsize,
        /// Called when it changes, if it tells (`mute`: it doesn't).
        bell: Listener,
        mute: AtomicBool,
    }

    /// Who's told when it changes.
    type Listener = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

    /// Takes the bell down.
    struct Bell(Listener);
    impl Drop for Bell {
        fn drop(&mut self) {
            *self.0.lock().unwrap() = None;
        }
    }

    impl StandIn {
        fn wait(&self) {
            drop(self.stuck.lock().unwrap_or_else(|e| e.into_inner()));
        }
        pub(crate) fn saved(&self, key: &str) -> Option<String> {
            self.keys.lock().unwrap().get(key).cloned()
        }
        fn shut(&self, why: Option<&'static str>) {
            *self.shut.lock().unwrap() = why;
        }
        /// Says something changed, if anybody listens.
        fn ring(&self) -> bool {
            let bell = self.bell.lock().unwrap();
            bell.iter().for_each(|b| b());
            bell.is_some()
        }
        fn counts(&self) -> (usize, usize) {
            (self.dialogs.load(Ordering::SeqCst), self.peeks.load(Ordering::SeqCst))
        }
        fn answer(&self, key: &str) -> Result<Option<String>, String> {
            match *self.shut.lock().unwrap() {
                Some(why) => Err(why.into()),
                None => Ok(self.saved(key)),
            }
        }
    }

    impl Store for StandIn {
        fn read(&self, key: &str) -> Result<Option<String>, String> {
            self.wait();
            let r = self.answer(key);
            self.dialogs.fetch_add(usize::from(r.is_err()), Ordering::SeqCst);
            r
        }
        fn peek(&self, key: &str) -> Result<Option<String>, String> {
            self.wait();
            self.peeks.fetch_add(1, Ordering::SeqCst);
            self.answer(key)
        }
        fn watch(&self, news: Box<dyn Fn() + Send>) -> Option<Box<dyn Send>> {
            if self.mute.load(Ordering::SeqCst) {
                return None;
            }
            *self.bell.lock().unwrap() = Some(news);
            Some(Box::new(Bell(self.bell.clone())))
        }
        fn has(&self, key: &str) -> Option<bool> {
            self.wait();
            if key == EMAIL_PASSWORD {
                drop(self.slow.lock().unwrap_or_else(|e| e.into_inner()));
            }
            self.looked.fetch_add(1, Ordering::SeqCst);
            self.answer(key).ok().map(|s| s.is_some())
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

    /// Longer than looks in vain rest at first in tests.
    fn a_while() {
        std::thread::sleep(Duration::from_millis(250));
    }

    /// Locked as the app starts, the dialog dismissed: nothing asks again
    /// and nothing looks while it's quiet. Unlocked, the keys reach the
    /// providers, the forms know what's saved, and it's quiet again.
    #[test]
    fn a_keychain_unlocked_later_is_read_by_itself() {
        use opentern_data::creds::keys;
        for (n, tells) in [("tells", true), ("mute", false)] {
            let mut d = Driver::new(&format!("keychain-later-{n}"));
            let k = stand_in(&mut d);
            k.mute.store(!tells, Ordering::SeqCst);
            k.shut(Some(secrets::LOCKED));
            for key in [keys::ALPACA_KEY, keys::ALPACA_SECRET, TELEGRAM_TOKEN] {
                k.keys.lock().unwrap().insert(key.into(), "made-up".into());
            }
            d.app.send_credentials(false);
            d.app.look_for_keys(&[TELEGRAM_TOKEN, EMAIL_PASSWORD]);
            d.wait(|a| a.keychain.waiting.is_empty());
            let given = d.app.keychain.given.clone().expect("the rest of the settings");
            assert!(given.alpaca.is_none());
            // (Unknown isn't "none saved".)
            assert!(d.app.key_looked(TELEGRAM_TOKEN) && d.app.key_saved(TELEGRAM_TOKEN).is_none());
            let dialogs = k.counts().0;
            a_while();
            let (_, looks) = k.counts();
            assert!((4..=20).contains(&looks), "{looks}");
            a_while();
            assert_eq!(k.counts(), (dialogs, looks), "idle is idle");
            // Returned to, still locked: a look, no dialog.
            d.app.mind_keychain(false);
            d.app.mind_keychain(true);
            a_while();
            assert!(k.counts().1 > looks);
            assert_eq!((k.counts().0, d.app.keychain.unlocked), (dialogs, 0));

            k.shut(None);
            assert_eq!(k.ring(), tells);
            if !tells {
                a_while();
                assert_eq!(d.app.keychain.unlocked, 0);
                d.app.mind_keychain(true);
                a_while();
                d.frame(vec![]);
                assert_eq!(d.app.keychain.unlocked, 0, "it never left");
                d.app.mind_keychain(false);
                d.app.mind_keychain(true);
            }
            d.wait(|a| a.key_saved(TELEGRAM_TOKEN) == Some(true));
            d.wait(|a| a.key_saved(EMAIL_PASSWORD) == Some(false));
            d.wait(|a| a.keychain.given.as_ref().is_some_and(|c| c.alpaca.is_some()));
            d.wait(|a| a.keychain.waiting.is_empty());
            a_while();
            d.frame(vec![]);
            let (after, looks) = k.counts();
            assert_eq!(after, dialogs, "nobody was asked again");
            // Nothing to wait for: it listens no longer.
            assert!(!k.ring());
            d.app.mind_keychain(false);
            d.app.mind_keychain(true);
            a_while();
            assert_eq!(k.counts(), (after, looks));
        }
    }

    /// News all the time, none of it an unlock, isn't a look each time; a
    /// keychain that isn't there yet is looked at once, not for every key.
    #[test]
    fn a_chatty_keychain_is_looked_at_now_and_then() {
        let k = Arc::new(StandIn::default());
        k.shut(Some("There's no keychain to use."));
        let (tell, words) = mpsc::channel();
        let (tx, heard) = mpsc::channel();
        let (store, own) = (k.clone(), tell.clone());
        let waiting = std::thread::spawn(move || wait_for(&*store, &own, &words, None, |f| tx.send(f).is_ok()));
        tell.send(Word::Keys(vec![TELEGRAM_TOKEN, EMAIL_PASSWORD])).unwrap();
        let from = Instant::now();
        for _ in 0..300 {
            k.ring();
            std::thread::sleep(Duration::from_millis(1));
        }
        // 20 ms, then 40, 80, 160... (A busy computer sleeps for longer.)
        let looks = k.counts().1;
        let rests = (from.elapsed().as_secs_f64() / REST.as_secs_f64() + 1.0).log2();
        assert!(looks >= 2 && looks as f64 <= rests + 2.0, "{looks} in {rests} rests");
        // Somebody is back: it doesn't wait out its rest.
        k.shut(None);
        tell.send(Word::Back).unwrap();
        let found = heard.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(found, [TELEGRAM_TOKEN, EMAIL_PASSWORD]);
        tell.send(Word::Stop).unwrap();
        waiting.join().unwrap();
        assert_eq!(k.counts().0, 0);
    }
}
