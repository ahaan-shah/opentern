//! The keychain against a stand-in Secret Service, on a D-Bus of the test's
//! own that can start nothing: the keychain of whoever runs this is never
//! touched.

use super::*;
use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use futures_util::StreamExt;
use num_bigint::BigUint;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use zbus::{Message, OwnedObjectPath, OwnedVariant, Variant};

const CANARY: &str = "canary-3f9a-made-up";

/// A D-Bus daemon of the test's own, with no services to start.
struct Bus {
    child: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Option<Bus> {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("bus.conf");
        std::fs::write(
            &config,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:dir={}</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/>
<allow own="*"/></policy></busconfig>"#,
                dir.path().display()
            ),
        )
        .unwrap();
        let child = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                assert!(std::env::var_os("CI").is_none(), "CI needs dbus-daemon: {e}");
                eprintln!("skipped: no dbus-daemon");
                return None;
            }
        };
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_string();
        assert!(address.contains(&*dir.path().to_string_lossy()), "not ours: {address}");
        Some(Bus {
            child,
            address,
            _dir: dir,
        })
    }

    fn keychain(&self) -> Keychain {
        Keychain {
            bus: Some(self.address.clone()),
            ..Keychain::new("opentern")
        }
    }

    /// One that gives up soon.
    fn impatient(&self) -> Keychain {
        Keychain {
            answer: Duration::from_millis(400),
            whole: Duration::from_secs(2),
            ..self.keychain()
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Stored {
    id: usize,
    attributes: HashMap<String, String>,
    secret: Vec<u8>,
    modified: u64,
}

/// What goes wrong, and in answer to which call.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Fault {
    #[default]
    None,
    Silent(&'static str),
    /// An error whose name and text hold the secret.
    Error(&'static str),
    WrongType(&'static str),
    /// Its connection ends instead of an answer.
    Cut(&'static str),
    /// 100,000 items, or a 20 MB secret.
    Huge(&'static str),
    BadIv,
    BadCipher,
    NotText,
    /// The new value isn't kept, though it says so.
    Forgets,
    /// Every item, whatever was searched for.
    AnyItem,
    /// Can't encrypt.
    NoDh,
}

/// How the unlock dialog goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Person {
    #[default]
    Unlocks,
    Dismisses,
    Leaves,
    /// The service says it's unlocked, and it isn't.
    Lied,
}

#[derive(Default)]
struct State {
    items: Vec<Stored>,
    next: usize,
    clock: u64,
    locked: bool,
    /// A locked one finds nothing (KWallet).
    hides: bool,
    fault: Fault,
    person: Person,
    calls: Vec<String>,
    /// The secrets as they came over the bus.
    wire: Vec<Vec<u8>>,
    /// Each connection's key.
    keys: HashMap<String, [u8; 16]>,
}

struct Service {
    state: Arc<Mutex<State>>,
    conn: zbus::Connection,
}

impl Service {
    fn start(bus: &Bus, state: Arc<Mutex<State>>) -> Service {
        let address = bus.address.clone();
        let (tx, rx) = mpsc::channel();
        let shared = state.clone();
        std::thread::spawn(move || {
            zbus::block_on(async {
                let conn = zbus::connection::Builder::address(address.as_str())
                    .build()
                    .await
                    .unwrap();
                let mut messages = zbus::MessageStream::from(&conn);
                conn.request_name(NAME).await.unwrap();
                tx.send(conn.clone()).unwrap();
                while let Some(Ok(m)) = messages.next().await {
                    if m.message_type() == zbus::message::Type::MethodCall && !answer(&conn, &shared, &m).await {
                        break;
                    }
                }
                let _ = conn.close().await;
            })
        });
        Service {
            state,
            conn: rx.recv_timeout(Duration::from_secs(20)).expect("the stand-in"),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    /// An item as keyring 3.6.3 wrote it.
    fn old(&self, service: &str, key: &str, secret: &str) -> usize {
        self.with(|s| {
            let of = [
                ("service", service),
                ("username", key),
                ("target", "default"),
                ("application", "rust-keyring"),
            ];
            s.add(
                of.map(|(k, v)| (k.to_string(), v.to_string())).into(),
                secret.as_bytes().to_vec(),
            )
        })
    }

    fn secrets(&self) -> Vec<String> {
        self.with(|s| {
            s.items
                .iter()
                .map(|i| String::from_utf8_lossy(&i.secret).into_owned())
                .collect()
        })
    }

    /// Unlocks it from outside and says so, as gnome-keyring does.
    fn unlocked(&self) {
        self.with(|s| s.locked = false);
        let (interface, member) = ("org.freedesktop.Secret.Service", "CollectionChanged");
        let conn = self.conn.clone();
        std::thread::spawn(move || {
            zbus::block_on(async {
                let of = path(format!("{ROOT}/collection/test"));
                conn.emit_signal(None::<&str>, ROOT, interface, member, &of)
                    .await
                    .unwrap();
            })
        })
        .join()
        .unwrap();
    }

    fn called(&self, member: &str) -> usize {
        self.with(|s| s.calls.iter().filter(|c| *c == member).count())
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let conn = self.conn.clone();
        let _ = std::thread::spawn(move || zbus::block_on(conn.close())).join();
    }
}

impl State {
    fn add(&mut self, attributes: HashMap<String, String>, secret: Vec<u8>) -> usize {
        self.next += 1;
        self.clock += 1;
        self.items.push(Stored {
            id: self.next,
            attributes,
            secret,
            modified: self.clock,
        });
        self.next
    }
}

fn path(s: impl Into<String>) -> OwnedObjectPath {
    OwnedObjectPath::try_from(s.into()).unwrap()
}

fn item_path(id: usize) -> OwnedObjectPath {
    path(format!("{ROOT}/collection/test/{id}"))
}

/// The service's end of the key exchange (RFC 2409's second group).
fn exchange(theirs: &[u8]) -> (Vec<u8>, [u8; 16]) {
    let prime = BigUint::parse_bytes(
        b"FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DD\
          EF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
          EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381FFFFFFFFFFFFFFFF",
        16,
    )
    .unwrap();
    let mut private = [0; 128];
    getrandom::fill(&mut private).unwrap();
    let private = BigUint::from_bytes_be(&private);
    let public = BigUint::from(2u32).modpow(&private, &prime).to_bytes_be();
    let common = BigUint::from_bytes_be(theirs).modpow(&private, &prime).to_bytes_be();
    let mut padded = vec![0; 128 - common.len()];
    padded.extend(common);
    let mut key = [0; 16];
    hkdf::Hkdf::<sha2::Sha256>::new(None, &padded)
        .expand(&[], &mut key)
        .unwrap();
    (public, key)
}

fn decrypt(key: &[u8; 16], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let iv: [u8; 16] = iv.try_into().unwrap();
    cbc::Decryptor::<aes::Aes128>::new(key.into(), &iv.into())
        .decrypt_padded_vec::<Pkcs7>(data)
        .unwrap()
}

type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// Answers one call; false ends the service.
async fn answer(conn: &zbus::Connection, state: &Mutex<State>, m: &Message) -> bool {
    let header = m.header();
    let from = header.sender().unwrap().to_string();
    let member = header.member().unwrap().to_string();
    let object = header.path().unwrap().to_string();
    let id = object.rsplit('/').next().and_then(|n| n.parse::<usize>().ok());
    let body = m.body();
    let property = match member.as_str() {
        "Get" => body.deserialize::<(String, String)>().unwrap().1,
        _ => String::new(),
    };
    // A property is named by itself, a call by its member.
    let what = if property.is_empty() {
        member.clone()
    } else {
        property.clone()
    };
    let fault = {
        let mut s = state.lock().unwrap();
        s.calls.push(what.clone());
        s.fault
    };
    let hit = |f: fn(&'static str) -> Fault| {
        [
            "OpenSession",
            "SearchItems",
            "GetSecret",
            "SetSecret",
            "CreateItem",
            "Delete",
            "Attributes",
            "ReadAlias",
        ]
        .into_iter()
        .any(|n| n == what && f(n) == fault)
    };
    if hit(Fault::Silent) {
        return true;
    }
    if hit(Fault::Cut) {
        return false;
    }
    if hit(Fault::Error) {
        let name = "org.example.canary_3f9a_made_up.Error";
        conn.reply_error(&header, name, &format!("no: {CANARY}")).await.unwrap();
        return true;
    }
    if hit(Fault::WrongType) {
        conn.reply(&header, &(7u32, CANARY)).await.unwrap();
        return true;
    }
    let none = path("/");
    match what.as_str() {
        "OpenSession" => {
            let (algorithm, input) = body.deserialize::<(String, OwnedVariant)>().unwrap();
            assert_eq!(algorithm, "dh-ietf1024-sha256-aes128-cbc-pkcs7", "never in the clear");
            if fault == Fault::NoDh {
                let name = "org.freedesktop.DBus.Error.NotSupported";
                conn.reply_error(&header, name, &"no such algorithm").await.unwrap();
                return true;
            }
            let theirs: Vec<u8> = input.try_into().unwrap();
            let (public, key) = exchange(&theirs);
            state.lock().unwrap().keys.insert(from, key);
            let reply = (Variant::from(public), path(format!("{ROOT}/session/1")));
            conn.reply(&header, &reply).await.unwrap();
        }
        "SearchItems" => {
            let wanted = body.deserialize::<HashMap<String, String>>().unwrap();
            let (found, locked) = {
                let s = state.lock().unwrap();
                let any = s.fault == Fault::AnyItem;
                let found: Vec<_> = s
                    .items
                    .iter()
                    .filter(|_| !(s.locked && s.hides))
                    .filter(|i| any || wanted.iter().all(|(k, v)| i.attributes.get(k) == Some(v)))
                    .map(|i| item_path(i.id))
                    .collect();
                (found, s.locked)
            };
            let found = match hit(Fault::Huge) {
                true => (1..100_000).map(|n| item_path(10_000 + n)).collect(),
                false => found,
            };
            let reply = if locked { (vec![], found) } else { (found, vec![]) };
            conn.reply(&header, &reply).await.unwrap();
        }
        "ReadAlias" => conn
            .reply(&header, &path(format!("{ROOT}/collection/test")))
            .await
            .unwrap(),
        "Unlock" => {
            let objects = body.deserialize::<Vec<OwnedObjectPath>>().unwrap();
            let lied = state.lock().unwrap().person == Person::Lied;
            let reply = if lied {
                (objects, none)
            } else {
                (vec![], path(format!("{ROOT}/prompt/1")))
            };
            conn.reply(&header, &reply).await.unwrap();
        }
        "Prompt" => {
            conn.reply(&header, &()).await.unwrap();
            let person = state.lock().unwrap().person;
            if person == Person::Leaves {
                return true;
            }
            if person == Person::Unlocks {
                state.lock().unwrap().locked = false;
            }
            let result = (person == Person::Dismisses, Variant::from(""));
            let to = header.sender().map(|s| s.to_owned());
            let interface = "org.freedesktop.Secret.Prompt";
            conn.emit_signal(to, object.as_str(), interface, "Completed", &result)
                .await
                .unwrap();
        }
        "CreateItem" => {
            let (mut properties, secret, _) = body
                .deserialize::<(HashMap<String, OwnedVariant>, Secret, bool)>()
                .unwrap();
            let attributes = properties.remove("org.freedesktop.Secret.Item.Attributes").unwrap();
            let id = {
                let mut s = state.lock().unwrap();
                assert!(!s.locked);
                s.wire.push(secret.2.clone());
                let plain = decrypt(&s.keys[&from], &secret.1, &secret.2);
                s.add(attributes.try_into().unwrap(), plain)
            };
            conn.reply(&header, &(item_path(id), none)).await.unwrap();
        }
        "GetSecret" => {
            let (key, mut plain, locked) = {
                let s = state.lock().unwrap();
                let item = s.items.iter().find(|i| Some(i.id) == id).unwrap();
                (s.keys[&from], item.secret.clone(), s.locked)
            };
            if locked {
                let name = "org.freedesktop.Secret.Error.IsLocked";
                conn.reply_error(&header, name, &"").await.unwrap();
                return true;
            }
            if hit(Fault::Huge) {
                plain = vec![b'a'; 20 << 20];
            }
            if fault == Fault::NotText {
                plain = [&[0xff, 0xfe], CANARY.as_bytes()].concat();
            }
            let iv = [7u8; 16];
            let mut data =
                cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into()).encrypt_padded_vec::<Pkcs7>(&plain);
            if fault == Fault::BadCipher {
                data.truncate(5);
            }
            let iv = if fault == Fault::BadIv {
                vec![1, 2, 3]
            } else {
                iv.to_vec()
            };
            let secret: Secret = (path(format!("{ROOT}/session/1")), iv, data, "text/plain".into());
            conn.reply(&header, &(secret,)).await.unwrap();
        }
        "SetSecret" => {
            let (secret,) = body.deserialize::<(Secret,)>().unwrap();
            {
                let mut s = state.lock().unwrap();
                assert!(!s.locked);
                s.wire.push(secret.2.clone());
                let plain = decrypt(&s.keys[&from], &secret.1, &secret.2);
                s.clock += 1;
                let now = s.clock;
                let item = s.items.iter_mut().find(|i| Some(i.id) == id).unwrap();
                if fault != Fault::Forgets {
                    (item.secret, item.modified) = (plain, now);
                }
            }
            conn.reply(&header, &()).await.unwrap();
        }
        "Delete" => {
            state.lock().unwrap().items.retain(|i| Some(i.id) != id);
            conn.reply(&header, &none).await.unwrap();
        }
        "Locked" => {
            let locked = state.lock().unwrap().locked;
            conn.reply(&header, &Variant::from(locked)).await.unwrap();
        }
        "Attributes" | "Modified" | "Created" => {
            let item = state.lock().unwrap().items.iter().find(|i| Some(i.id) == id).cloned();
            let Some(item) = item else {
                let name = "org.freedesktop.DBus.Error.UnknownObject";
                conn.reply_error(&header, name, &"").await.unwrap();
                return true;
            };
            let value = match what.as_str() {
                "Attributes" => Variant::from(item.attributes),
                "Modified" => Variant::from(item.modified),
                _ => Variant::from(1u64),
            };
            conn.reply(&header, &value).await.unwrap();
        }
        _ => {
            let name = "org.freedesktop.DBus.Error.UnknownMethod";
            conn.reply_error(&header, name, &"").await.unwrap();
        }
    }
    true
}

fn both() -> Option<(Bus, Service)> {
    let bus = Bus::start()?;
    let service = Service::start(&bus, Default::default());
    Some((bus, service))
}

/// Holds until the bus has seen the service come or go.
fn eventually(what: &str, ok: impl Fn() -> bool) {
    let from = Instant::now();
    while !ok() {
        assert!(from.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_key_from_an_older_version_is_read_replaced_and_removed() {
    let Some((bus, s)) = both() else { return };
    let k = bus.keychain();
    s.old("opentern", "upstox_token", "made-up-old");
    s.old("opentern", "oanda_token", "made-up-other-key");
    s.old("opentern-dev", "upstox_token", "made-up-dev");
    s.old("somebody-else", "upstox_token", "made-up-theirs");
    let before = s.with(|s| s.items.clone());
    assert_eq!(k.get("upstox_token"), Ok(Some("made-up-old".into())));
    assert_eq!(k.has("upstox_token"), Ok(true));
    assert_eq!(k.get("alpaca_key"), Ok(None));
    assert_eq!(k.has("alpaca_key"), Ok(false));
    k.set("upstox_token", "made-up-new ✓").unwrap();
    assert_eq!(k.get("upstox_token"), Ok(Some("made-up-new ✓".into())));
    // The same item, with the attributes the older version looks for.
    let after = s.with(|s| s.items.clone());
    assert_eq!(after.len(), 4);
    assert_eq!(after[0].attributes, before[0].attributes);
    assert_eq!(after[1..], before[1..]);
    k.remove("upstox_token").unwrap();
    assert_eq!(k.get("upstox_token"), Ok(None));
    assert_eq!(s.with(|s| s.items.clone()), before[1..]);
    k.remove("upstox_token").unwrap();
}

#[test]
fn a_new_key_is_one_an_older_version_finds() {
    let Some((bus, s)) = both() else { return };
    bus.keychain().set("alpaca_key", "made-up").unwrap();
    bus.keychain().set("alpaca_key", "made-up-2").unwrap();
    let new = s.with(|s| s.items.clone());
    s.old("opentern", "alpaca_key", "");
    let old = s.with(|s| s.items.pop().unwrap());
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].attributes, old.attributes);
}

#[test]
fn the_newest_of_two_counts_and_saving_leaves_one() {
    let Some((bus, s)) = both() else { return };
    let k = bus.keychain();
    s.old("opentern", "alpaca_key", "made-up-1");
    let newest = s.old("opentern", "alpaca_key", "made-up-2");
    s.old("opentern", "alpaca_key", "made-up-0");
    s.with(|s| s.items[2].modified = 0);
    assert_eq!(k.get("alpaca_key"), Ok(Some("made-up-2".into())));
    // A value that wasn't kept: nothing goes.
    s.with(|s| s.fault = Fault::Forgets);
    assert_eq!(k.set("alpaca_key", CANARY), Err(Fail::Broken));
    assert_eq!(s.secrets(), ["made-up-1", "made-up-2", "made-up-0"]);
    // Nor when saving it fails.
    s.with(|s| s.fault = Fault::Error("SetSecret"));
    assert_eq!(k.set("alpaca_key", CANARY), Err(Fail::Broken));
    assert_eq!(s.secrets().len(), 3);
    s.with(|s| s.fault = Fault::None);
    k.set("alpaca_key", "made-up-3").unwrap();
    assert_eq!(s.secrets(), ["made-up-3"]);
    assert_eq!(s.with(|s| s.items[0].id), newest);
    // Removing takes every one, or an older value would come back.
    s.old("opentern", "alpaca_key", "made-up-4");
    k.remove("alpaca_key").unwrap();
    assert_eq!(k.get("alpaca_key"), Ok(None));
    assert!(s.secrets().is_empty());
}

#[test]
fn what_isnt_ours_is_never_touched() {
    let Some((bus, s)) = both() else { return };
    let k = bus.keychain();
    s.old("somebody-else", "alpaca_key", "made-up-theirs");
    s.old("opentern", "alpaca_secret", "made-up-other-key");
    // A service whose search finds what wasn't asked for.
    s.with(|s| s.fault = Fault::AnyItem);
    assert_eq!(k.get("alpaca_key"), Ok(None));
    assert_eq!(k.has("alpaca_key"), Ok(false));
    k.remove("alpaca_key").unwrap();
    k.set("alpaca_key", "made-up").unwrap();
    assert_eq!(s.secrets(), ["made-up-theirs", "made-up-other-key", "made-up"]);
}

#[test]
fn a_locked_keychain_is_never_taken_for_an_empty_one() {
    let Some((bus, s)) = both() else { return };
    let k = bus.keychain();
    s.old("opentern", "alpaca_key", "made-up-old");
    for hides in [false, true] {
        for person in [Person::Dismisses, Person::Lied] {
            s.with(|s| (s.locked, s.hides, s.person) = (true, hides, person));
            assert_eq!(
                k.set("alpaca_key", "made-up-new"),
                Err(Fail::Locked),
                "{hides} {person:?}"
            );
            assert_eq!(k.remove("alpaca_key"), Err(Fail::Locked), "{hides} {person:?}");
            assert_eq!(s.secrets(), ["made-up-old"], "{hides} {person:?}");
        }
    }
    s.with(|s| s.hides = false);
    // Looking whether there's a key asks for nothing.
    let asked = s.called("Unlock");
    assert_eq!(k.has("alpaca_key"), Ok(true));
    assert_eq!(k.peek("alpaca_key"), Err(Fail::Locked));
    // No such key: nothing to unlock for, but it could be hidden.
    assert_eq!(k.get("alpaca_secret"), Err(Fail::Locked));
    s.with(|s| s.hides = true);
    assert_eq!(k.has("alpaca_key"), Err(Fail::Locked), "it can't say");
    s.with(|s| s.hides = false);
    assert_eq!(s.called("Unlock"), asked);
    s.with(|s| s.person = Person::Dismisses);
    assert_eq!(k.get("alpaca_key"), Err(Fail::Locked));
    // Unlocked, each works, whether or not the locked one hid its items.
    for hides in [false, true] {
        s.with(|s| (s.locked, s.hides, s.person) = (true, hides, Person::Unlocks));
        k.set("alpaca_key", "made-up-new").unwrap();
        assert_eq!(s.secrets(), ["made-up-new"]);
    }
    assert_eq!(k.peek("alpaca_key"), Ok(Some("made-up-new".into())), "unlocked");
    assert_eq!(k.get("alpaca_secret"), Ok(None));
    s.with(|s| (s.locked, s.hides) = (true, false));
    assert_eq!(k.get("alpaca_key"), Ok(Some("made-up-new".into())));
    s.with(|s| (s.locked, s.hides) = (true, true));
    k.remove("alpaca_key").unwrap();
    assert!(s.secrets().is_empty());
}

#[test]
fn a_broken_service_gives_an_error_in_time_and_the_next_call_works() {
    let Some((bus, mut s)) = both() else { return };
    let everywhere = [
        Fault::Silent("OpenSession"),
        Fault::Silent("SearchItems"),
        Fault::Error("OpenSession"),
        Fault::Error("SearchItems"),
        Fault::WrongType("OpenSession"),
        Fault::WrongType("SearchItems"),
        Fault::WrongType("Attributes"),
        Fault::Cut("OpenSession"),
        Fault::Cut("SearchItems"),
        Fault::Cut("Attributes"),
        Fault::Huge("SearchItems"),
        Fault::NoDh,
    ];
    let reading = [
        Fault::Silent("GetSecret"),
        Fault::Error("GetSecret"),
        Fault::WrongType("GetSecret"),
        Fault::Cut("GetSecret"),
        Fault::Huge("GetSecret"),
        Fault::BadIv,
        Fault::BadCipher,
        Fault::NotText,
    ];
    let writing = [
        Fault::Silent("SetSecret"),
        Fault::Error("SetSecret"),
        Fault::WrongType("SetSecret"),
        Fault::Cut("SetSecret"),
    ];
    let removing = [Fault::Silent("Delete"), Fault::Error("Delete"), Fault::Cut("Delete")];
    let k = bus.impatient();
    let get = |k: &Keychain| k.get("alpaca_key").map(drop);
    let has = |k: &Keychain| k.has("alpaca_key").map(drop);
    let set = |k: &Keychain| k.set("alpaca_key", CANARY);
    let remove = |k: &Keychain| k.remove("alpaca_key");
    type Call<'a> = &'a dyn Fn(&Keychain) -> Result<()>;
    let mut cases: Vec<(Fault, &str, Call)> = Vec::new();
    for f in everywhere {
        cases.extend([(f, "get", &get as Call), (f, "set", &set), (f, "remove", &remove)]);
        // (Items it can't look into are all it needs to know of.)
        cases.push((f, "has", &has));
    }
    cases.extend(reading.map(|f| (f, "get", &get as Call)));
    cases.extend(writing.map(|f| (f, "set", &set as Call)));
    cases.extend(removing.map(|f| (f, "remove", &remove as Call)));
    for (fault, name, call) in cases {
        s.with(|s| {
            s.items.clear();
            s.fault = fault;
        });
        s.old("opentern", "alpaca_key", CANARY);
        let from = Instant::now();
        let r = call(&k);
        let took = from.elapsed();
        assert!(took < Duration::from_secs(9), "{name}, {fault:?}: {took:?}");
        let e = r.expect_err(&format!("{name}, {fault:?}"));
        let said = format!("{e:?} {}", String::from(e));
        assert!(!said.contains("canary") && !said.contains("3f9a"), "{said}");
        // A cut one has left the bus: it comes back, as a restarted one does.
        if matches!(fault, Fault::Cut(_)) {
            let state = s.state.clone();
            drop(s);
            s = Service::start(&bus, state);
        }
        s.with(|s| s.fault = Fault::None);
        if name != "set" {
            assert_eq!(
                bus.keychain().get("alpaca_key"),
                Ok(Some(CANARY.into())),
                "after {fault:?}"
            );
        }
        bus.keychain().set("alpaca_key", "made-up-next").unwrap();
        assert_eq!(s.secrets(), ["made-up-next"], "after {name}, {fault:?}");
    }
}

/// Only an absurdly long secret is refused.
#[test]
fn a_secret_too_long_to_be_one_is_refused() {
    let Some((bus, s)) = both() else { return };
    let k = bus.keychain();
    s.old("opentern", "alpaca_key", &"x".repeat(super::LONGEST));
    assert_eq!(k.get("alpaca_key").unwrap().unwrap().len(), super::LONGEST);
    s.with(|s| s.items.clear());
    s.old("opentern", "alpaca_key", &"x".repeat(super::LONGEST + 1));
    assert_eq!(k.get("alpaca_key"), Err(Fail::Broken));
}

/// Nobody answers the unlock dialog, or the service goes while it's open.
#[test]
fn an_unlock_that_never_ends_does() {
    let Some((bus, s)) = both() else { return };
    s.old("opentern", "alpaca_key", "made-up");
    s.with(|s| (s.locked, s.person) = (true, Person::Leaves));
    let from = Instant::now();
    assert_eq!(bus.impatient().get("alpaca_key"), Err(Fail::Silent));
    assert!(from.elapsed() < Duration::from_secs(9));
    // Longer than a call may take: somebody is typing a password.
    assert!(from.elapsed() > Duration::from_secs(1));
    let patient = bus.keychain();
    let waiting = std::thread::spawn(move || patient.get("alpaca_key"));
    let asked = s.called("Prompt");
    eventually("the dialog", || s.called("Prompt") > asked);
    let from = Instant::now();
    drop(s);
    assert!(waiting.join().unwrap().is_err());
    assert!(from.elapsed() < Duration::from_secs(15));
}

#[test]
fn a_secret_never_crosses_in_the_clear() {
    let Some((bus, s)) = both() else { return };
    let k = bus.keychain();
    k.set("alpaca_key", CANARY).unwrap();
    k.set("alpaca_key", CANARY).unwrap();
    let wire = s.with(|s| s.wire.clone());
    assert_eq!(wire.len(), 2);
    for w in &wire {
        assert!(!w.windows(6).any(|w| w == b"canary"));
    }
    assert_ne!(wire[0], wire[1], "a key of its own each time");
    // One that can't encrypt is sent nothing at all.
    s.with(|s| s.fault = Fault::NoDh);
    assert!(k.set("alpaca_key", "made-up").is_err());
    assert_eq!(s.with(|s| s.wire.len()), 2);
    assert_eq!(s.called("SetSecret") + s.called("CreateItem"), 2);
}

#[test]
fn no_keychain_is_an_error_at_once() {
    let Some(bus) = Bus::start() else { return };
    let mut k = bus.keychain();
    let from = Instant::now();
    // D-Bus but no Secret Service.
    assert_eq!(k.get("alpaca_key"), Err(Fail::Missing));
    assert_eq!(k.set("alpaca_key", CANARY), Err(Fail::Missing));
    // No D-Bus, and an address that isn't one.
    for address in ["unix:path=/nonexistent/bus", "nonsense"] {
        k.bus = Some(address.into());
        assert_eq!(k.get("alpaca_key"), Err(Fail::Missing), "{address}");
        assert_eq!(k.set("alpaca_key", CANARY), Err(Fail::Missing), "{address}");
    }
    assert!(from.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_bus_that_accepts_and_says_nothing_is_given_up_on() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("bus");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let k = Keychain {
        bus: Some(format!("unix:path={}", socket.display())),
        answer: Duration::from_millis(400),
        whole: Duration::from_secs(2),
        ..Keychain::new("opentern")
    };
    let from = Instant::now();
    assert_eq!(k.get("alpaca_key"), Err(Fail::Silent));
    assert!(from.elapsed() < Duration::from_secs(9));
    drop(listener);
}

#[test]
fn the_bus_going_away_mid_call_is_an_error() {
    let Some((bus, s)) = both() else { return };
    s.old("opentern", "alpaca_key", "made-up");
    s.with(|s| s.fault = Fault::Silent("GetSecret"));
    let k = bus.keychain();
    let waiting = std::thread::spawn(move || k.get("alpaca_key"));
    eventually("the call", || s.called("GetSecret") == 1);
    let from = Instant::now();
    drop(bus);
    assert!(waiting.join().unwrap().is_err());
    assert!(from.elapsed() < Duration::from_secs(9));
}

#[test]
fn many_threads_at_once_and_nothing_stays_open() {
    let Some((bus, s)) = both() else { return };
    s.old("opentern", "key-0", "made-up-0");
    std::thread::scope(|scope| {
        for n in 0..8 {
            let k = bus.keychain();
            scope.spawn(move || {
                for round in 0..4 {
                    let (key, value) = (format!("key-{n}"), format!("made-up-{n}-{round}"));
                    k.set(&key, &value).unwrap();
                    assert_eq!(k.get(&key), Ok(Some(value)));
                }
            });
        }
    });
    assert_eq!(s.secrets().len(), 8);
    // Every call's connection has left the bus: the service's is the last.
    eventually("connections left open", || {
        let address = bus.address.clone();
        let names = zbus::block_on(async {
            let conn = zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .unwrap();
            let bus = zbus::fdo::DBusProxy::new(&conn).await.unwrap();
            bus.list_names().await.unwrap()
        });
        // The service's and the one asking.
        names.iter().filter(|n| n.as_str().starts_with(':')).count() == 2
    });
}

/// The keychain's own word that it was unlocked, or that its service came,
/// arrives without asking it anything; dropped, nothing is left listening.
#[test]
fn an_unlock_is_heard_without_asking() {
    let Some(bus) = Bus::start() else { return };
    let heard = Arc::new(Mutex::new(0));
    let count = || *heard.lock().unwrap();
    let news = heard.clone();
    let watch = bus.keychain().watch(move || *news.lock().unwrap() += 1).unwrap();
    // The bus greets every connection: that's no news.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(count(), 0);
    let s = Service::start(&bus, Default::default());
    eventually("the service came", || count() == 1);
    s.old("opentern", "alpaca_key", "made-up");
    s.with(|s| s.locked = true);
    // A look that asks nothing isn't news either, or one would lead to the next.
    assert_eq!(bus.keychain().peek("alpaca_key"), Err(Fail::Locked));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((count(), s.called("Unlock")), (1, 0));
    // Unlocked by another program, as gnome-keyring says it.
    s.unlocked();
    eventually("the unlock", || count() == 2);
    assert_eq!(bus.keychain().peek("alpaca_key"), Ok(Some("made-up".into())));
    drop(watch);
    s.unlocked();
    drop(s);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(count(), 2);
    // Its thread is gone, and with it the last hold on what it called.
    eventually("still listening", || Arc::strong_count(&heard) == 1);
    let nowhere = Keychain {
        bus: Some("unix:path=/nonexistent/bus".into()),
        ..bus.keychain()
    };
    assert!(nowhere.watch(|| ()).is_err());
}

/// A call from inside zbus's own runtime (which can't be entered twice).
#[test]
fn a_call_from_a_runtime_works() {
    let Some((bus, s)) = both() else { return };
    s.old("opentern", "alpaca_key", "made-up");
    let k = bus.keychain();
    assert_eq!(
        zbus::block_on(async { k.get("alpaca_key") }),
        Ok(Some("made-up".into()))
    );
}

/// What people read, for each thing that can go wrong.
#[test]
fn every_error_is_a_plain_sentence() {
    for f in [Fail::Missing, Fail::Locked, Fail::Silent, Fail::Broken] {
        let s = String::from(f);
        assert!(s.ends_with('.') && s.contains("keychain"), "{s}");
    }
}
