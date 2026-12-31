//! Linux: the Secret Service (GNOME Keyring, KWallet, KeePassXC) over D-Bus.
//!
//! **Entries** are the ones keyring 3 wrote, so older and newer versions of
//! Opentern find each other's: the attributes `service`, `username` (the
//! key), `target` ("default") and `application` ("rust-keyring"), looked for
//! by the first three in every collection, made in the default one.
//!
//! **Duplicates** (never made here, but another program can): the newest one
//! counts. Saving writes to it and reads it back before the others go, and
//! removing takes all of them. An item is only ever changed or deleted once
//! it is unlocked and its own attributes say it's ours.
//!
//! **A broken or hostile service** can't hang or crash the app: each call has
//! its own connection and thread, and a time limit. What it sends back is
//! never shown: its error texts could hold anything, the secret included.
//!
//! The secret crosses D-Bus encrypted (Diffie-Hellman, AES). A service that
//! can't do that is refused, never talked to in the clear.

use secret_service::{EncryptionType, Item, SecretService};
use std::collections::HashMap;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::mpsc;
use std::task::Poll;
use std::time::Duration;
use zbus::export::futures_core::Stream;

/// The Secret Service's name on the bus, and where all its objects are.
const NAME: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";

/// The longest secret taken from the keychain.
const LONGEST: usize = 64 * 1024;

pub fn get(service: &str, key: &str) -> Result<Option<String>, String> {
    Ok(Keychain::new(service).get(key)?)
}

pub fn peek(service: &str, key: &str) -> Result<Option<String>, String> {
    Ok(Keychain::new(service).peek(key)?)
}

pub fn has(service: &str, key: &str) -> Result<bool, String> {
    Ok(Keychain::new(service).has(key)?)
}

pub fn set(service: &str, key: &str, value: &str) -> Result<(), String> {
    Ok(Keychain::new(service).set(key, value)?)
}

pub fn remove(service: &str, key: &str) -> Result<(), String> {
    Ok(Keychain::new(service).remove(key)?)
}

/// Calls `news` whenever something in the keychain changes (it was unlocked,
/// a key came or went) and when its service comes or goes, until what it
/// gives back is dropped. Nothing is asked of anyone and nothing is polled:
/// D-Bus wakes the thread. `None` when there's no D-Bus to listen on.
pub fn watch(news: impl Fn() + Send + 'static) -> Option<Watch> {
    Keychain::new("").watch(news).ok()
}

/// Listening, until it's dropped. (Dropping it can wait a moment for D-Bus.)
pub struct Watch(zbus::Connection);

impl Drop for Watch {
    fn drop(&mut self) {
        let conn = self.0.clone();
        // Its thread ends with the connection.
        let _ = zbus::block_on(within(Duration::from_secs(1), async { Ok(conn.close().await?) }));
    }
}

/// What went wrong, without anything the service said.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fail {
    /// No D-Bus, no Secret Service on it, or no default collection.
    Missing,
    /// Locked, and it wasn't unlocked.
    Locked,
    /// No answer, or none in time.
    Silent,
    /// Anything else: an error, or an answer that makes no sense.
    Broken,
}

impl From<Fail> for String {
    fn from(f: Fail) -> String {
        match f {
            Fail::Missing => super::MISSING,
            Fail::Locked => super::LOCKED,
            Fail::Silent => super::SILENT,
            Fail::Broken => super::BROKEN,
        }
        .into()
    }
}

impl From<secret_service::Error> for Fail {
    fn from(e: secret_service::Error) -> Fail {
        use secret_service::Error as E;
        match e {
            E::Locked | E::Prompt | E::PromptDisconnected => Fail::Locked,
            E::NoResult | E::Unavailable => Fail::Missing,
            E::Zbus(e) => e.into(),
            E::ZbusFdo(e) => e.into(),
            _ => Fail::Broken,
        }
    }
}

impl From<zbus::Error> for Fail {
    fn from(e: zbus::Error) -> Fail {
        use std::io::ErrorKind as K;
        match e {
            zbus::Error::InputOutput(e) => match e.kind() {
                K::TimedOut => Fail::Silent,
                K::NotFound | K::ConnectionRefused => Fail::Missing,
                _ => Fail::Broken,
            },
            zbus::Error::Address(_) | zbus::Error::Connection(..) => Fail::Missing,
            zbus::Error::FDO(e) => (*e).into(),
            zbus::Error::MethodError(name, ..) if name.as_str() == "org.freedesktop.Secret.Error.IsLocked" => {
                Fail::Locked
            }
            _ => Fail::Broken,
        }
    }
}

impl From<zbus::fdo::Error> for Fail {
    fn from(e: zbus::fdo::Error) -> Fail {
        use zbus::fdo::Error as E;
        match e {
            E::ZBus(e) => e.into(),
            E::ServiceUnknown(_) | E::NameHasNoOwner(_) | E::NoServer(_) => Fail::Missing,
            // It's installed but doesn't start.
            E::SpawnExecFailed(_) | E::SpawnChildExited(_) | E::SpawnChildSignaled(_) | E::SpawnFailed(_) => {
                Fail::Missing
            }
            E::SpawnServiceNotFound(_) => Fail::Missing,
            E::NoReply(_) | E::Timeout(_) | E::TimedOut(_) => Fail::Silent,
            _ => Fail::Broken,
        }
    }
}

type Result<T, E = Fail> = std::result::Result<T, E>;

#[derive(Clone)]
struct Keychain {
    /// Opentern's name in it.
    service: String,
    /// The D-Bus to use: the session's, or a test's own.
    bus: Option<String>,
    /// How long the service has for one answer (what libsecret gives it too).
    answer: Duration,
    /// How long a call takes at most, with time to type an unlock password.
    whole: Duration,
}

enum Job {
    Has,
    Get,
    /// Get, without asking for an unlock.
    Peek,
    Set(String),
    Remove,
}

enum Done {
    Found(bool),
    Value(Option<String>),
    Written,
}

impl Keychain {
    fn new(service: &str) -> Keychain {
        Keychain {
            service: service.into(),
            bus: None,
            answer: Duration::from_secs(25),
            whole: Duration::from_secs(240),
        }
    }

    fn has(&self, key: &str) -> Result<bool> {
        match self.run(key, Job::Has)? {
            Done::Found(b) => Ok(b),
            _ => Err(Fail::Broken),
        }
    }

    fn get(&self, key: &str) -> Result<Option<String>> {
        self.value(key, Job::Get)
    }

    fn peek(&self, key: &str) -> Result<Option<String>> {
        self.value(key, Job::Peek)
    }

    fn value(&self, key: &str, job: Job) -> Result<Option<String>> {
        match self.run(key, job)? {
            Done::Value(v) => Ok(v),
            _ => Err(Fail::Broken),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.run(key, Job::Set(value.into())).map(drop)
    }

    fn remove(&self, key: &str) -> Result<()> {
        self.run(key, Job::Remove).map(drop)
    }

    /// Does the job on a thread of its own: whatever the service makes of it
    /// (a panic in a reply's handling, a reply that takes for ever to read),
    /// the caller gets an answer.
    fn run(&self, key: &str, job: Job) -> Result<Done> {
        let (me, key) = (self.clone(), key.to_string());
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("keychain".into())
            .spawn(move || {
                let _ = tx.send(zbus::block_on(async {
                    within(me.whole, me.connect_and_do(&key, job)).await
                }));
            })
            .map_err(|_| Fail::Broken)?;
        match rx.recv_timeout(self.whole + Duration::from_secs(5)) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(Fail::Silent),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(Fail::Broken),
        }
    }

    async fn connect(&self) -> Result<zbus::Connection> {
        let bus = match &self.bus {
            Some(a) => zbus::connection::Builder::address(a.as_str()),
            None => zbus::connection::Builder::session(),
        };
        // The connection's own limit covers calls, not connecting.
        within(self.answer, async {
            Ok(bus.method_timeout(self.answer).build().await?)
        })
        .await
    }

    /// See the function of this name.
    fn watch(&self, news: impl Fn() + Send + 'static) -> Result<Watch> {
        let me = self.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("keychain-watch".into())
            .spawn(move || {
                zbus::block_on(async {
                    let (conn, signals) = match me.listen().await {
                        Ok(l) => l,
                        Err(e) => return drop(tx.send(Err(e))),
                    };
                    // (Nobody waiting any more: the unsent one closes it.)
                    if tx.send(Ok(Watch(conn))).is_err() {
                        return;
                    }
                    let mut signals = pin!(signals);
                    while let Some(Ok(m)) = poll_fn(|cx| signals.as_mut().poll_next(cx)).await {
                        if tells(&m) {
                            news();
                        }
                    }
                })
            })
            .map_err(|_| Fail::Broken)?;
        rx.recv_timeout(self.answer * 2).unwrap_or(Err(Fail::Silent))
    }

    async fn listen(&self) -> Result<(zbus::Connection, zbus::MessageStream)> {
        let conn = self.connect().await?;
        let signals = zbus::MessageStream::from(&conn);
        let rule = || zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal);
        let bus = zbus::fdo::DBusProxy::new(&conn).await?;
        // By path, which the specification fixes: every service has it.
        bus.add_match_rule(rule().path_namespace(ROOT).build()?).await?;
        let comes = rule()
            .sender("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .arg(0, NAME);
        bus.add_match_rule(comes.build()?).await?;
        Ok((conn, signals))
    }

    async fn connect_and_do(&self, key: &str, job: Job) -> Result<Done> {
        let conn = self.connect().await?;
        let r = async {
            let ss = SecretService::connect_with_existing(EncryptionType::Dh, conn.clone()).await?;
            // A prompt is waited for without a word from the service: stop
            // if it's gone.
            until_gone(&conn, self.answer, self.act(&ss, key, job)).await
        }
        .await;
        let _ = within(Duration::from_secs(1), async { Ok(conn.close().await?) }).await;
        r
    }

    async fn act(&self, ss: &SecretService<'_>, key: &str, job: Job) -> Result<Done> {
        match job {
            Job::Has => {
                let found = ss.search_items(self.wanted(key)).await?;
                let there = !found.locked.is_empty() || !self.ours(found.unlocked, key).await?.is_empty();
                // A locked wallet can hide what's in it.
                if !there && default_locked(ss).await? {
                    return Err(Fail::Locked);
                }
                Ok(Done::Found(there))
            }
            Job::Get => self.read(ss, key, true).await.map(Done::Value),
            Job::Peek => self.read(ss, key, false).await.map(Done::Value),
            Job::Set(value) => self.write(ss, key, &value).await.map(|()| Done::Written),
            Job::Remove => {
                for item in self.all(ss, key).await? {
                    item.delete().await?;
                }
                Ok(Done::Written)
            }
        }
    }

    async fn read(&self, ss: &SecretService<'_>, key: &str, ask: bool) -> Result<Option<String>> {
        let found = ss.search_items(self.wanted(key)).await?;
        let mut ours = self.ours(found.unlocked, key).await?;
        // Asks for an unlock only when there's nothing without it.
        if ours.is_empty() && !found.locked.is_empty() {
            if !ask {
                return Err(Fail::Locked);
            }
            unlock(ss, &found.locked).await?;
            ours = self.ours(found.locked, key).await?;
        }
        match newest(ours).await?.first() {
            Some(item) => text(item).await.map(Some),
            // (A locked wallet can hide what's in it.)
            None if default_locked(ss).await? => Err(Fail::Locked),
            None => Ok(None),
        }
    }

    async fn write(&self, ss: &SecretService<'_>, key: &str, value: &str) -> Result<()> {
        let mut ours = newest(self.all(ss, key).await?).await?.into_iter();
        let Some(item) = ours.next() else {
            let mut attributes = self.wanted(key);
            attributes.insert("application", "rust-keyring");
            let label = format!("{key}@{}", self.service);
            // "Replace" is for a second call making the same one meanwhile.
            ss.get_default_collection()
                .await?
                .create_item(&label, attributes, value.as_bytes(), true, "text/plain")
                .await?;
            return Ok(());
        };
        item.set_secret(value.as_bytes(), "text/plain").await?;
        let rest: Vec<_> = ours.collect();
        // The others go only once the new value is safely in.
        if !rest.is_empty() && text(&item).await? != value {
            return Err(Fail::Broken);
        }
        for other in rest {
            other.delete().await?;
        }
        Ok(())
    }

    /// Every item for the key, unlocked. A locked wallet can hide what's in
    /// it, so "none" is only said of an unlocked one.
    async fn all<'a>(&self, ss: &'a SecretService<'_>, key: &str) -> Result<Vec<Item<'a>>> {
        let mut found = ss.search_items(self.wanted(key)).await?;
        if found.locked.is_empty() && found.unlocked.is_empty() {
            if !default_locked(ss).await? {
                return Ok(Vec::new());
            }
            let default = ss.get_default_collection().await?;
            default.unlock().await?;
            default.ensure_unlocked().await?;
            found = ss.search_items(self.wanted(key)).await?;
        }
        if !found.locked.is_empty() {
            unlock(ss, &found.locked).await?;
        }
        found.unlocked.extend(found.locked);
        self.ours(found.unlocked, key).await
    }

    fn wanted<'a>(&'a self, key: &'a str) -> HashMap<&'a str, &'a str> {
        HashMap::from([
            ("target", "default"),
            ("service", self.service.as_str()),
            ("username", key),
        ])
    }

    /// The unlocked items that really are the key's, whatever the service's
    /// search made of it.
    async fn ours<'a>(&self, items: Vec<Item<'a>>, key: &str) -> Result<Vec<Item<'a>>> {
        let mut out = Vec::new();
        for item in items {
            let has = item.get_attributes().await?;
            if self
                .wanted(key)
                .into_iter()
                .all(|(k, v)| has.get(k).is_some_and(|h| h == v))
            {
                out.push(item);
            }
        }
        Ok(out)
    }
}

/// Whether a message is news of the keychain: a signal of its own, or its
/// service coming or going (not the bus's hello, nor an answer to a call).
fn tells(m: &zbus::Message) -> bool {
    let header = m.header();
    let of_it = header.path().is_some_and(|p| p.as_str().starts_with(ROOT));
    let comes = header.member().is_some_and(|n| n.as_str() == "NameOwnerChanged");
    m.message_type() == zbus::message::Type::Signal && (of_it || comes)
}

/// Whether the default collection is locked (not when there's none).
async fn default_locked(ss: &SecretService<'_>) -> Result<bool> {
    match ss.get_default_collection().await {
        Ok(c) => Ok(c.is_locked().await?),
        Err(secret_service::Error::NoResult) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Asks for the unlock (the desktop's own dialog); an error when it's
/// dismissed, or when the service only says it was done.
async fn unlock(ss: &SecretService<'_>, items: &[Item<'_>]) -> Result<()> {
    ss.unlock_all(&items.iter().collect::<Vec<_>>()).await?;
    for item in items {
        item.ensure_unlocked().await?;
    }
    Ok(())
}

/// The newest first.
async fn newest(items: Vec<Item<'_>>) -> Result<Vec<Item<'_>>> {
    if items.len() < 2 {
        return Ok(items);
    }
    let mut dated = Vec::new();
    for item in items {
        dated.push((item.get_modified().await?, item.get_created().await?, item));
    }
    dated.sort_by(|a, b| (b.0, b.1, b.2.item_path.as_str()).cmp(&(a.0, a.1, a.2.item_path.as_str())));
    Ok(dated.into_iter().map(|d| d.2).collect())
}

async fn text(item: &Item<'_>) -> Result<String> {
    let secret = item.get_secret().await?;
    if secret.len() > LONGEST {
        return Err(Fail::Broken);
    }
    String::from_utf8(secret).map_err(|_| Fail::Broken)
}

/// The work's result, or `Silent` once the time is up (the work is dropped).
async fn within<T>(limit: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    let runtime = zruntime::SharedRuntime::current().map_err(|_| Fail::Broken)?;
    runtime.timeout(limit, work).await.unwrap_or(Err(Fail::Silent))
}

/// The work's result, or `Missing` once the service that was there when it
/// began has left the bus.
async fn until_gone<T>(conn: &zbus::Connection, every: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    let gone = async {
        let bus = zbus::fdo::DBusProxy::new(conn).await?;
        let owner = || bus.get_name_owner(NAME.try_into().expect("a bus name"));
        let first = owner().await?;
        let runtime = zruntime::SharedRuntime::current().map_err(|_| Fail::Broken)?;
        loop {
            runtime.sleep(every.min(Duration::from_secs(2))).await;
            if owner().await? != first {
                return Err(Fail::Missing);
            }
        }
    };
    let (mut work, mut gone) = (pin!(work), pin!(gone));
    poll_fn(|cx| match work.as_mut().poll(cx) {
        Poll::Pending => gone.as_mut().poll(cx),
        done => done,
    })
    .await
}

#[cfg(test)]
#[path = "secret_service_tests.rs"]
mod tests;
