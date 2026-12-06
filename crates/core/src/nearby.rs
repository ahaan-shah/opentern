//! Sending to a nearby device without a code, AirDrop style, built so that a
//! stranger on the network learns nothing and reaches nothing.
//!
//! **Paired devices.** Two devices pair once (below) and keep each other's
//! public key ([`Peer`]). From then on:
//! - The sender's radar broadcasts a probe: a random nonce and, for each
//!   paired device, a tag only that device can check (an HMAC under the
//!   pair's key, from their X25519 keys' shared secret, over the nonce and
//!   the device's own key). To anyone else it's random bytes: no name, no
//!   key, nothing that links one probe to the next.
//! - A device answers only a probe tagged for it, with its name and port
//!   sealed under the pair's key, and only then opens its TCP port, for
//!   [`KNOCK`], to that address alone. Otherwise no port is open, and with
//!   nothing paired no socket is open at all.
//! - The connection is Noise IK with both keys pinned: the sender proves its
//!   key in the first message, and a device that isn't paired gets no
//!   answer at all.
//!
//! **Pairing a new device** happens only while the receiving device's
//! Receive page is open (at most [`PAIR_WINDOW`]), as AirDrop's "Everyone
//! for 10 minutes". Then it answers probes that ask for new devices with its
//! name, and takes Noise XX connections. After the handshake both sides show
//! a four-digit code made from the handshake and two nonces; the receiver
//! commits to its nonce before it sees the sender's, so a device in the
//! middle can't steer the two codes to match. The receiver presses Trust and
//! the sender presses Pair, and nothing is sent until both have.
//!
//! **Every transfer** then sends the export file encrypted. The receiver
//! checks it and shows what's in it, and nothing is imported until the
//! person presses Accept. The file is untrusted input whoever sent it
//! (`transfer`'s rules apply as for any file).
//!
//! Wire: frames of a big-endian `u32` length and a payload (as `handoff`).
//!   S→R `MAGIC` + mode (`K`: paired, `P`: pairing)
//!   Noise handshake (IK: 2 messages, XX: 3); the sender's name rides in
//!   its last handshake message, encrypted
//!   pairing only: R→S commit, S→R nonce, R→S nonce; both → verdict
//!   S→R `Meta`, then the file in chunks; R→S "got"; R→S the decision

use crate::handoff::{self, CONNECT, HANDSHAKE_IDLE, IDLE, Job, MAX_FILE, Wire, WireError, is_local};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use x25519_dalek::{PublicKey, StaticSecret};

/// The port nearby devices listen on (UDP always, TCP while knocked).
pub const PORT: u16 = 47812;
/// Ports from [`PORT`] on: each Opentern on a computer takes the first free
/// one for itself (a port shared between programs would hand its packets to
/// only one of them, and let another program listen in), and the radar asks
/// them all.
pub const PORTS: u16 = 4;
/// How long a device stays open to new devices once its Receive page shows.
pub const PAIR_WINDOW: Duration = Duration::from_secs(10 * 60);
/// How long the TCP port stays open after a paired device's probe.
pub const KNOCK: Duration = Duration::from_secs(60);
/// Paired devices one probe can look for (a tag each).
pub const MAX_PAIRED: usize = 16;
/// Requests a pairing window takes declined before it closes.
const MAX_DECLINED: u32 = 3;
/// How long each side has to press Trust or Pair.
const PAIR_DECIDE: Duration = Duration::from_secs(2 * 60);
/// How long the sender waits for Accept.
const DECIDE: Duration = Duration::from_secs(15 * 60);
/// Probes a device looks at per second; the rest are dropped unread.
const PROBES_PER_SEC: u32 = 20;
/// The radar's beat, and how long a device may stay quiet before it goes.
const BEAT: Duration = Duration::from_millis(900);
const GONE: Duration = Duration::from_secs(4);
/// Devices one radar lists, and replies it reads per second: anyone on the
/// network can answer, so neither may grow without end.
const MAX_SEEN: usize = 32;
const REPLIES_PER_SEC: u32 = 50;

const KEY_FILE: &str = "device-key";
const MAGIC: &[u8] = b"OPENTERN-NEARBY/1";
const PROBE: &[u8] = b"OTN-NEAR?1";
const REPLY: &[u8] = b"OTN-NEAR!1";
const NONCE: usize = 16;
const TAG: usize = 16;
/// Plaintext per chunk: a Noise message is at most 65,535 bytes.
const CHUNK: usize = 60_000;
const NOISE_MAX: usize = 65_535;
const PAIRED_NOISE: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const PAIRING_NOISE: &str = "Noise_XX_25519_ChaChaPoly_SHA256";

// -------------------------------------------------------------- the identity

/// This device's long-term X25519 key: made once per workspace and kept in
/// `device-key` (owner-only), never sent anywhere. Paired devices know it by
/// its public half.
pub struct Identity {
    secret: StaticSecret,
    public: [u8; 32],
}

impl Identity {
    /// The workspace's key, made on first use.
    pub fn load_or_create(dir: &Path) -> Result<Identity, String> {
        let path = dir.join(KEY_FILE);
        for _ in 0..2 {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    if let Some(bytes) = unhex32(text.trim()) {
                        return Ok(Identity::from_secret(bytes));
                    }
                    // Damaged: a new key (paired devices pair again).
                    let _ = std::fs::remove_file(&path);
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
            let _ = std::fs::create_dir_all(dir);
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&path) {
                Ok(mut f) => {
                    f.write_all(handoff::hex(&bytes).as_bytes())
                        .map_err(|e| e.to_string())?;
                    f.sync_all().ok();
                    return Ok(Identity::from_secret(bytes));
                }
                // Another start made it first: read theirs.
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Couldn't make this device's key.".into())
    }

    /// A key that lives only in memory (tests).
    pub fn ephemeral() -> Identity {
        let mut bytes = [0u8; 32];
        let _ = getrandom::fill(&mut bytes);
        Identity::from_secret(bytes)
    }

    fn from_secret(bytes: [u8; 32]) -> Identity {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret).to_bytes();
        Identity { secret, public }
    }

    pub fn public(&self) -> [u8; 32] {
        self.public
    }

    /// The key two devices share, or none for a key that isn't a real one.
    fn pair_key(&self, them: &[u8; 32]) -> Option<[u8; 32]> {
        let shared = self.secret.diffie_hellman(&PublicKey::from(*them));
        if !shared.was_contributory() {
            return None;
        }
        Some(sha256(&[b"opentern-nearby pair", shared.as_bytes()]))
    }
}

/// A paired device, as the workspace keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub name: String,
    /// Its public key, hex.
    pub key: String,
    /// When it was paired, ms.
    #[serde(default)]
    pub added: i64,
}

impl Peer {
    pub fn new(name: &str, key: [u8; 32]) -> Peer {
        Peer {
            name: handoff::clean_name(name),
            key: handoff::hex(&key),
            added: jiff::Timestamp::now().as_millisecond(),
        }
    }

    pub fn public(&self) -> Option<[u8; 32]> {
        unhex32(&self.key)
    }
}

/// The paired devices kept under a settings key (bad entries dropped).
pub fn parse_peers(json: &str) -> Vec<Peer> {
    let mut out: Vec<Peer> = serde_json::from_str::<Vec<Peer>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.public().is_some())
        .collect();
    out.truncate(MAX_PAIRED);
    out
}

fn unhex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

// -------------------------------------------------------------------- crypto

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&h.finalize());
    out
}

/// HMAC-SHA256 (RFC 2104) with a 32-byte key.
fn hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut k = [0u8; 64];
    k[..32].copy_from_slice(key);
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    for p in parts {
        inner.update(p);
    }
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

/// Compares without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).ok()?;
    Some(b)
}

/// The tag that tells `target` a probe is for it.
fn probe_tag(pair: &[u8; 32], nonce: &[u8], target: &[u8; 32]) -> [u8; TAG] {
    let full = hmac(pair, &[b"probe", nonce, target]);
    let mut tag = [0u8; TAG];
    tag.copy_from_slice(&full[..TAG]);
    tag
}

fn reply_cipher(pair: &[u8; 32], responder: &[u8; 32]) -> ChaCha20Poly1305 {
    let k = hmac(pair, &[b"reply", responder]);
    ChaCha20Poly1305::new(Key::from_slice(&k))
}

/// The four digits both screens show while pairing.
fn short_code(hash: &[u8], theirs: &[u8; 32], mine: &[u8; 32]) -> String {
    let d = sha256(&[b"opentern-nearby code", hash, theirs, mine]);
    let n = u64::from_be_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]) % 10_000;
    format!("{n:04}")
}

fn commitment(hash: &[u8], nonce: &[u8; 32]) -> [u8; 32] {
    sha256(&[b"opentern-nearby commit", hash, nonce])
}

// ------------------------------------------------------------------ discovery

/// What a probe says, read from its bytes.
struct Probe<'a> {
    new_welcome: bool,
    nonce: &'a [u8],
    tags: Vec<&'a [u8]>,
}

fn make_probe(me: &Identity, paired: &[[u8; 32]], new_welcome: bool, nonce: &[u8; NONCE]) -> Vec<u8> {
    let mut out = PROBE.to_vec();
    out.push(u8::from(new_welcome));
    out.extend_from_slice(nonce);
    let tags: Vec<[u8; TAG]> = paired
        .iter()
        .take(MAX_PAIRED)
        .filter_map(|p| me.pair_key(p).map(|k| probe_tag(&k, nonce, p)))
        .collect();
    out.push(tags.len() as u8);
    for t in &tags {
        out.extend_from_slice(t);
    }
    out
}

fn read_probe(bytes: &[u8]) -> Option<Probe<'_>> {
    let rest = bytes.strip_prefix(PROBE)?;
    let (&flags, rest) = rest.split_first()?;
    if rest.len() < NONCE + 1 {
        return None;
    }
    let (nonce, rest) = rest.split_at(NONCE);
    let (&n, rest) = rest.split_first()?;
    let n = n as usize;
    if n > MAX_PAIRED || rest.len() != n * TAG {
        return None;
    }
    Some(Probe {
        new_welcome: flags & 1 == 1,
        nonce,
        tags: rest.chunks(TAG).collect(),
    })
}

#[derive(Serialize, Deserialize)]
struct Hello {
    name: String,
    port: u16,
    /// Per run, so a device answering on two networks shows once.
    session: String,
}

/// A device the radar sees.
#[derive(Clone, Debug, PartialEq)]
pub struct Nearby {
    pub name: String,
    pub addr: SocketAddr,
    /// Its key when it's paired with this one.
    pub paired: Option<[u8; 32]>,
    pub session: String,
}

/// Looks for nearby devices until dropped: paired ones always, new ones
/// that are ready to pair as well when `new_welcome`. Each event is the
/// whole list, sorted by name.
pub fn radar(
    me: Arc<Identity>,
    paired: Vec<[u8; 32]>,
    new_welcome: bool,
    port: u16,
    wake: impl Fn() + Send + 'static,
) -> Job<Vec<Nearby>> {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let _ = std::thread::Builder::new().name("nearby-radar".into()).spawn(move || {
        radar_loop(&me, &paired, new_welcome, port, &c, &|list| {
            let _ = tx.send(list);
            wake();
        });
    });
    Job::new(rx, cancel)
}

fn radar_loop(
    me: &Identity,
    paired: &[[u8; 32]],
    new_welcome: bool,
    port: u16,
    cancel: &AtomicBool,
    tell: &impl Fn(Vec<Nearby>),
) {
    let Ok(udp) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else {
        return;
    };
    let _ = udp.set_broadcast(true);
    let _ = udp.set_read_timeout(Some(Duration::from_millis(100)));
    // Each pair's key, worked out once.
    let keys: Vec<([u8; 32], [u8; 32])> = paired
        .iter()
        .take(MAX_PAIRED)
        .filter_map(|p| me.pair_key(p).map(|k| (*p, k)))
        .collect();
    let paired_keys: Vec<[u8; 32]> = keys.iter().map(|(p, _)| *p).collect();
    let targets: Vec<SocketAddr> = (port..port.saturating_add(PORTS))
        .flat_map(handoff::broadcast_targets)
        .collect();
    // The last few probes' nonces: a reply answers one of them.
    let mut nonces: VecDeque<[u8; NONCE]> = VecDeque::new();
    let mut seen: HashMap<String, (Nearby, Instant)> = HashMap::new();
    let mut shown: Vec<Nearby> = Vec::new();
    let mut last_probe: Option<Instant> = None;
    let mut buf = [0u8; 1024];
    let (mut budget, mut budget_at) = (REPLIES_PER_SEC, Instant::now());
    while !cancel.load(Ordering::Relaxed) {
        if budget_at.elapsed() >= Duration::from_secs(1) {
            budget = REPLIES_PER_SEC;
            budget_at = Instant::now();
        }
        if last_probe.is_none_or(|t| t.elapsed() > BEAT) {
            if let Some(nonce) = random::<NONCE>() {
                let probe = make_probe(me, &paired_keys, new_welcome, &nonce);
                for t in &targets {
                    let _ = udp.send_to(&probe, t);
                }
                nonces.push_back(nonce);
                if nonces.len() > 4 {
                    nonces.pop_front();
                }
            }
            last_probe = Some(Instant::now());
        }
        if budget == 0 {
            std::thread::sleep(Duration::from_millis(50));
        } else if let Ok((n, from)) = udp.recv_from(&mut buf) {
            budget -= 1;
            if is_local(from.ip())
                && let Some(found) = read_reply(&buf[..n], from, &keys, &nonces, new_welcome)
                && (seen.contains_key(&found.session) || seen.len() < MAX_SEEN)
            {
                seen.insert(found.session.clone(), (found, Instant::now()));
            }
        }
        seen.retain(|_, (_, at)| at.elapsed() < GONE);
        let mut list: Vec<Nearby> = seen.values().map(|(d, _)| d.clone()).collect();
        list.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.session.cmp(&b.session))
        });
        if list != shown {
            shown = list.clone();
            tell(list);
        }
    }
}

fn read_reply(
    bytes: &[u8],
    from: SocketAddr,
    keys: &[([u8; 32], [u8; 32])],
    nonces: &VecDeque<[u8; NONCE]>,
    new_welcome: bool,
) -> Option<Nearby> {
    let rest = bytes.strip_prefix(REPLY)?;
    let (&kind, rest) = rest.split_first()?;
    let (hello, paired) = match kind {
        1 => {
            if rest.len() < 12 + 16 {
                return None;
            }
            let (nonce, sealed) = rest.split_at(12);
            // Whichever pair's key opens it is who it is.
            let mut found = None;
            'pairs: for (public, pair) in keys {
                let cipher = reply_cipher(pair, public);
                for probe in nonces {
                    let payload = Payload {
                        msg: sealed,
                        aad: probe,
                    };
                    if let Ok(plain) = cipher.decrypt(Nonce::from_slice(nonce), payload) {
                        found = Some((plain, *public));
                        break 'pairs;
                    }
                }
            }
            let (plain, public) = found?;
            (serde_json::from_slice::<Hello>(&plain).ok()?, Some(public))
        }
        2 if new_welcome => (serde_json::from_slice::<Hello>(rest).ok()?, None),
        _ => return None,
    };
    if hello.port == 0 || hello.session.is_empty() || hello.session.len() > 32 {
        return None;
    }
    Some(Nearby {
        name: handoff::clean_name(&hello.name),
        addr: SocketAddr::new(from.ip(), hello.port),
        paired,
        session: hello.session,
    })
}

// ------------------------------------------------------------------ channels

/// An established Noise session over a frame stream.
struct Chan {
    w: Wire,
    noise: snow::TransportState,
    buf: Vec<u8>,
}

enum ChanError {
    Cancelled,
    Closed,
    Broken,
}

impl From<WireError> for ChanError {
    fn from(e: WireError) -> ChanError {
        match e {
            WireError::Cancelled => ChanError::Cancelled,
            WireError::Closed => ChanError::Closed,
            WireError::Io => ChanError::Broken,
        }
    }
}

impl Chan {
    fn send(&mut self, plain: &[u8]) -> Result<(), ChanError> {
        let n = self
            .noise
            .write_message(plain, &mut self.buf)
            .map_err(|_| ChanError::Broken)?;
        self.w.write_frame(&self.buf[..n])?;
        Ok(())
    }

    fn recv(&mut self) -> Result<Vec<u8>, ChanError> {
        let frame = self.w.read_frame(NOISE_MAX)?;
        let n = self
            .noise
            .read_message(&frame, &mut self.buf)
            .map_err(|_| ChanError::Broken)?;
        Ok(self.buf[..n].to_vec())
    }

    /// Whether the other side has hung up (without reading anything).
    fn hung_up(&self) -> bool {
        let mut b = [0u8; 1];
        let _ = self.w.stream.set_nonblocking(true);
        let gone = matches!(self.w.stream.peek(&mut b), Ok(0))
            || matches!(self.w.stream.peek(&mut b), Err(e) if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted));
        let _ = self.w.stream.set_nonblocking(false);
        gone
    }
}

/// Runs `f` with a Noise builder set up for this device.
fn builder<R>(
    params: &str,
    mode: u8,
    me: &Identity,
    remote: Option<&[u8; 32]>,
    f: impl FnOnce(snow::Builder<'_>) -> Result<R, snow::Error>,
) -> Option<R> {
    let params: snow::params::NoiseParams = params.parse().ok()?;
    let secret = me.secret.to_bytes();
    let prologue = [MAGIC, &[mode]].concat();
    let b = snow::Builder::new(params)
        .local_private_key(&secret)
        .ok()?
        .prologue(&prologue)
        .ok()?;
    let b = match remote {
        Some(r) => b.remote_public_key(r).ok()?,
        None => b,
    };
    f(b).ok()
}

// --------------------------------------------------------------------- sender

#[derive(Clone, Debug, PartialEq)]
pub enum SendEvent {
    /// Pairing: the code both screens show. Waits for [`Outgoing::pair`].
    Code(String),
    /// Both sides said yes: keep this device.
    Paired(Peer),
    Progress(f32),
    /// The file is there; the other side is looking at it.
    Delivered,
    Accepted,
    Declined,
    Failed(SendError),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SendError {
    /// It didn't answer (gone, or not paired with this device any more).
    Unreachable,
    /// The other side said no to pairing.
    NotTrusted,
    Dropped,
    Other(String),
}

/// A send under way. Dropping it cancels.
pub struct Outgoing {
    pub job: Job<SendEvent>,
    pair: Sender<bool>,
}

impl Outgoing {
    /// The person's answer to the code.
    pub fn pair(&self, yes: bool) {
        let _ = self.pair.send(yes);
    }
}

/// Sends `file` to `to`: a paired device straight away, a new one after
/// both sides have checked the code.
pub fn send(me: Arc<Identity>, name: String, to: Nearby, file: PathBuf, wake: impl Fn() + Send + 'static) -> Outgoing {
    let (tx, rx) = channel();
    let (pair_tx, pair_rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let spare = tx.clone();
    let spawned = std::thread::Builder::new().name("nearby-send".into()).spawn(move || {
        let tell = move |e: SendEvent| {
            let _ = tx.send(e);
            wake();
        };
        if let Err(e) = send_to(&me, &name, &to, &file, &pair_rx, &c, &tell) {
            tell(SendEvent::Failed(e));
        }
    });
    if spawned.is_err() {
        let _ = spare.send(SendEvent::Failed(SendError::Other(
            "Couldn't start the transfer.".into(),
        )));
    }
    Outgoing {
        job: Job::new(rx, cancel),
        pair: pair_tx,
    }
}

fn send_to(
    me: &Identity,
    name: &str,
    to: &Nearby,
    file: &Path,
    pair: &Receiver<bool>,
    cancel: &Arc<AtomicBool>,
    tell: &impl Fn(SendEvent),
) -> Result<(), SendError> {
    if !is_local(to.addr.ip()) {
        return Err(SendError::Other("That device isn't on your local network.".into()));
    }
    let stream = TcpStream::connect_timeout(&to.addr, CONNECT).map_err(|_| SendError::Unreachable)?;
    let mut w = Wire::new(stream, cancel.clone(), HANDSHAKE_IDLE).map_err(|_| SendError::Unreachable)?;
    let mode = if to.paired.is_some() { b'K' } else { b'P' };
    let gone = |e: WireError| match e {
        WireError::Cancelled => SendError::Other(String::new()),
        _ => SendError::Unreachable,
    };
    w.write_frame(&[MAGIC, &[mode]].concat()).map_err(gone)?;
    let mut buf = vec![0u8; NOISE_MAX];
    let hello = handoff::clean_name(name);
    let (noise, hash) = if let Some(remote) = &to.paired {
        let mut hs =
            builder(PAIRED_NOISE, mode, me, Some(remote), |b| b.build_initiator()).ok_or(SendError::Dropped)?;
        let n = hs
            .write_message(hello.as_bytes(), &mut buf)
            .map_err(|_| SendError::Dropped)?;
        w.write_frame(&buf[..n]).map_err(gone)?;
        // A device that doesn't know this one hangs up here.
        let m = w.read_frame(NOISE_MAX).map_err(gone)?;
        hs.read_message(&m, &mut buf).map_err(|_| SendError::Unreachable)?;
        if hs.get_remote_static().is_none_or(|k| !same(k, remote)) {
            return Err(SendError::Unreachable);
        }
        (hs.into_transport_mode().map_err(|_| SendError::Dropped)?, None)
    } else {
        let mut hs = builder(PAIRING_NOISE, mode, me, None, |b| b.build_initiator()).ok_or(SendError::Dropped)?;
        let n = hs.write_message(&[], &mut buf).map_err(|_| SendError::Dropped)?;
        w.write_frame(&buf[..n]).map_err(gone)?;
        let m = w.read_frame(NOISE_MAX).map_err(gone)?;
        hs.read_message(&m, &mut buf).map_err(|_| SendError::Dropped)?;
        let n = hs
            .write_message(hello.as_bytes(), &mut buf)
            .map_err(|_| SendError::Dropped)?;
        w.write_frame(&buf[..n]).map_err(gone)?;
        let remote: [u8; 32] = hs
            .get_remote_static()
            .and_then(|k| k.try_into().ok())
            .ok_or(SendError::Dropped)?;
        let hash = hs.get_handshake_hash().to_vec();
        (
            hs.into_transport_mode().map_err(|_| SendError::Dropped)?,
            Some((hash, remote)),
        )
    };
    w.limit = None;
    let mut ch = Chan { w, noise, buf };
    let lost = |e: ChanError| match e {
        ChanError::Cancelled => SendError::Other(String::new()),
        _ => SendError::Dropped,
    };

    if let Some((hash, remote)) = hash {
        // Their commitment first, then our nonce, then theirs.
        ch.w.idle = HANDSHAKE_IDLE;
        let commit = ch.recv().map_err(lost)?;
        let mine = random::<32>().ok_or(SendError::Dropped)?;
        ch.send(&mine).map_err(lost)?;
        let theirs: [u8; 32] = ch.recv().map_err(lost)?.try_into().map_err(|_| SendError::Dropped)?;
        if !same(&commit, &commitment(&hash, &theirs)) {
            return Err(SendError::Dropped);
        }
        tell(SendEvent::Code(short_code(&hash, &mine, &theirs)));
        // The person's answer, then theirs.
        let yes = wait_answer(pair, cancel, PAIR_DECIDE, &ch).ok_or(SendError::Other(String::new()))?;
        ch.send(if yes { b"yes" } else { b"no" }).map_err(lost)?;
        if !yes {
            return Err(SendError::Other(String::new()));
        }
        ch.w.idle = PAIR_DECIDE + Duration::from_secs(5);
        let verdict = ch.recv().map_err(|e| match e {
            ChanError::Cancelled => SendError::Other(String::new()),
            _ => SendError::NotTrusted,
        })?;
        if verdict != b"yes" {
            return Err(SendError::NotTrusted);
        }
        tell(SendEvent::Paired(Peer::new(&to.name, remote)));
    }

    // The file.
    ch.w.idle = IDLE;
    let (size, sha256) = handoff::file_digest(file).map_err(|e| SendError::Other(e.to_string()))?;
    let meta = serde_json::to_vec(&Meta { size, sha256 }).map_err(|_| SendError::Dropped)?;
    ch.send(&meta).map_err(lost)?;
    let mut f = std::fs::File::open(file).map_err(|e| SendError::Other(e.to_string()))?;
    let mut chunk = vec![0u8; CHUNK];
    let mut sent = 0u64;
    let mut last_tell = Instant::now();
    while sent < size {
        let n = f.read(&mut chunk).map_err(|e| SendError::Other(e.to_string()))?;
        if n == 0 {
            return Err(SendError::Dropped);
        }
        ch.send(&chunk[..n]).map_err(lost)?;
        sent += n as u64;
        if last_tell.elapsed() > Duration::from_millis(50) || sent == size {
            tell(SendEvent::Progress(sent as f32 / size.max(1) as f32));
            last_tell = Instant::now();
        }
    }
    if ch.recv().map_err(lost)? != b"got" {
        return Err(SendError::Dropped);
    }
    tell(SendEvent::Delivered);
    ch.w.idle = DECIDE;
    match ch.recv().map_err(lost)?.as_slice() {
        b"accept" => tell(SendEvent::Accepted),
        _ => tell(SendEvent::Declined),
    }
    Ok(())
}

/// The person's yes or no, unless the time runs out, it's cancelled, or
/// the other side hangs up first.
fn wait_answer(rx: &Receiver<bool>, cancel: &AtomicBool, limit: Duration, ch: &Chan) -> Option<bool> {
    let until = Instant::now() + limit;
    while Instant::now() < until {
        if cancel.load(Ordering::Relaxed) || ch.hung_up() {
            return None;
        }
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(yes) => return Some(yes),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
    None
}

#[derive(Serialize, Deserialize)]
struct Meta {
    size: u64,
    sha256: String,
}

// ------------------------------------------------------------------- receiver

/// What the receiving side hears about.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// A device wants to send. `code` is set when it's new: show it, and
    /// answer Trust or Decline. A paired one is already on its way.
    Request {
        id: u64,
        peer: String,
        key: [u8; 32],
        code: Option<String>,
    },
    /// Both sides said yes: keep this device.
    Paired {
        id: u64,
        peer: Peer,
    },
    Progress {
        id: u64,
        progress: f32,
    },
    /// The file is here and checks out: show it, then Accept or Decline.
    Arrived {
        id: u64,
        path: PathBuf,
    },
    /// It's over (the other side stopped, said no, or it dropped).
    Ended {
        id: u64,
    },
    /// The pairing window closed by itself (time, or too many declined).
    PairingClosed,
    /// The network can't be used for this.
    Problem(String),
}

/// Where the person's answers go: the request they're for, and its channel.
type Answers = Arc<Mutex<Option<(u64, Sender<bool>)>>>;

struct Paired {
    public: [u8; 32],
    pair: [u8; 32],
}

struct Config {
    paired: Vec<Paired>,
    findable: bool,
    pairing_until: Option<Instant>,
    declined: u32,
}

/// The receiving side: answers paired devices' probes (while findable) and
/// new devices' while pairing, and takes one transfer at a time. Dropping
/// it stops everything and closes every socket.
pub struct Service {
    me: Arc<Identity>,
    config: Arc<Mutex<Config>>,
    rx: Receiver<Incoming>,
    answer: Answers,
    cancel: Arc<AtomicBool>,
}

impl Drop for Service {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Service {
    pub fn start(
        me: Arc<Identity>,
        name: String,
        incoming: PathBuf,
        port: u16,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Service {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let config = Arc::new(Mutex::new(Config {
            paired: Vec::new(),
            findable: false,
            pairing_until: None,
            declined: 0,
        }));
        let answer = Arc::new(Mutex::new(None));
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let ctx = Ctx {
            me: me.clone(),
            name: handoff::clean_name(&name),
            incoming,
            config: config.clone(),
            answer: answer.clone(),
            cancel: cancel.clone(),
            tx,
            wake,
            busy: Arc::new(AtomicBool::new(false)),
            next_id: Arc::new(AtomicU64::new(1)),
        };
        let _ = std::thread::Builder::new()
            .name("nearby".into())
            .spawn(move || serve(&ctx, port));
        Service {
            me,
            config,
            rx,
            answer,
            cancel,
        }
    }

    /// The devices it answers while findable.
    pub fn set_paired(&self, peers: &[Peer]) {
        let paired = peers
            .iter()
            .filter_map(|p| p.public())
            .filter_map(|public| self.me.pair_key(&public).map(|pair| Paired { public, pair }))
            .take(MAX_PAIRED)
            .collect();
        if let Ok(mut c) = self.config.lock() {
            c.paired = paired;
        }
    }

    pub fn set_findable(&self, on: bool) {
        if let Ok(mut c) = self.config.lock() {
            c.findable = on;
        }
    }

    /// Opens (for [`PAIR_WINDOW`]) or closes the window for new devices.
    pub fn set_pairing(&self, on: bool) {
        if let Ok(mut c) = self.config.lock() {
            c.pairing_until = on.then(|| Instant::now() + PAIR_WINDOW);
            c.declined = 0;
        }
    }

    pub fn pairing(&self) -> bool {
        self.config
            .lock()
            .ok()
            .and_then(|c| c.pairing_until)
            .is_some_and(|u| Instant::now() < u)
    }

    /// Whether it needs to run at all: something to answer.
    pub fn wanted(&self) -> bool {
        self.config
            .lock()
            .is_ok_and(|c| (c.findable && !c.paired.is_empty()) || c.pairing_until.is_some())
    }

    pub fn poll(&self) -> Vec<Incoming> {
        self.rx.try_iter().collect()
    }

    /// The person's answer to the current request: Trust (or Decline), then
    /// Accept (or Decline).
    pub fn answer(&self, id: u64, yes: bool) {
        if let Ok(a) = self.answer.lock()
            && let Some((current, tx)) = a.as_ref()
            && *current == id
        {
            let _ = tx.send(yes);
        }
    }
}

#[derive(Clone)]
struct Ctx {
    me: Arc<Identity>,
    name: String,
    incoming: PathBuf,
    config: Arc<Mutex<Config>>,
    answer: Answers,
    cancel: Arc<AtomicBool>,
    tx: Sender<Incoming>,
    wake: Arc<dyn Fn() + Send + Sync>,
    busy: Arc<AtomicBool>,
    next_id: Arc<AtomicU64>,
}

impl Ctx {
    fn tell(&self, e: Incoming) {
        let _ = self.tx.send(e);
        (self.wake)();
    }
}

/// The discovery socket: the first free port from `port`, held alone.
fn discovery_socket(port: u16) -> std::io::Result<(UdpSocket, u16)> {
    let mut last = None;
    for p in port..port.saturating_add(PORTS) {
        match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, p)) {
            Ok(u) => {
                u.set_broadcast(true)?;
                u.set_nonblocking(true)?;
                return Ok((u, p));
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no port")))
}

fn serve(ctx: &Ctx, port: u16) {
    let (udp, port) = loop {
        if ctx.cancel.load(Ordering::Relaxed) {
            return;
        }
        match discovery_socket(port) {
            Ok(u) => break u,
            Err(e) => {
                ctx.tell(Incoming::Problem(format!("Couldn't use the local network: {e}")));
                // Perhaps for now (the port's in use): look again later.
                for _ in 0..50 {
                    if ctx.cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };
    let mut session = [0u8; 8];
    let _ = getrandom::fill(&mut session);
    let session = handoff::hex(&session);
    let mut listener: Option<(TcpListener, u16)> = None;
    // Addresses a paired device knocked from, and until when.
    let mut knocked: HashMap<IpAddr, Instant> = HashMap::new();
    let mut recent: VecDeque<([u8; NONCE], Instant)> = VecDeque::new();
    let (mut budget, mut budget_at) = (PROBES_PER_SEC, Instant::now());
    let mut buf = [0u8; 1024];
    let mut was_pairing = false;
    while !ctx.cancel.load(Ordering::Relaxed) {
        let (pairing, findable) = {
            let Ok(mut c) = ctx.config.lock() else { return };
            let open = c.pairing_until.is_some_and(|u| Instant::now() < u);
            if !open && c.pairing_until.is_some() {
                c.pairing_until = None;
            }
            (open, c.findable && !c.paired.is_empty())
        };
        if was_pairing && !pairing {
            ctx.tell(Incoming::PairingClosed);
        }
        was_pairing = pairing;
        knocked.retain(|_, until| Instant::now() < *until);
        recent.retain(|(_, at)| at.elapsed() < Duration::from_secs(120));
        if budget_at.elapsed() >= Duration::from_secs(1) {
            budget = PROBES_PER_SEC;
            budget_at = Instant::now();
        }

        // Probes.
        let mut quiet = true;
        while budget > 0 {
            let Ok((n, from)) = udp.recv_from(&mut buf) else { break };
            quiet = false;
            budget -= 1;
            if !is_local(from.ip()) {
                continue;
            }
            let Some(probe) = read_probe(&buf[..n]) else { continue };
            let mut nonce = [0u8; NONCE];
            nonce.copy_from_slice(probe.nonce);
            if recent.iter().any(|(r, _)| *r == nonce) {
                continue;
            }
            let mine = if findable && !probe.tags.is_empty() {
                let Ok(c) = ctx.config.lock() else { return };
                let me = ctx.me.public();
                c.paired.iter().find_map(|p| {
                    let want = probe_tag(&p.pair, probe.nonce, &me);
                    probe.tags.iter().any(|t| same(t, &want)).then_some((p.pair, p.public))
                })
            } else {
                None
            };
            if mine.is_none() && !(pairing && probe.new_welcome) {
                continue;
            }
            recent.push_back((nonce, Instant::now()));
            if recent.len() > 256 {
                recent.pop_front();
            }
            let Some(tcp_port) = open_listener(&mut listener, port) else {
                continue;
            };
            let hello = Hello {
                name: ctx.name.clone(),
                port: tcp_port,
                session: session.clone(),
            };
            let Ok(hello) = serde_json::to_vec(&hello) else {
                continue;
            };
            let mut reply = REPLY.to_vec();
            match mine {
                Some((pair, _)) => {
                    let Some(n12) = random::<12>() else { continue };
                    let cipher = reply_cipher(&pair, &ctx.me.public());
                    let payload = Payload {
                        msg: &hello,
                        aad: &nonce,
                    };
                    let Ok(sealed) = cipher.encrypt(Nonce::from_slice(&n12), payload) else {
                        continue;
                    };
                    reply.push(1);
                    reply.extend_from_slice(&n12);
                    reply.extend_from_slice(&sealed);
                    knocked.insert(from.ip(), Instant::now() + KNOCK);
                }
                None => {
                    reply.push(2);
                    reply.extend_from_slice(&hello);
                }
            }
            let _ = udp.send_to(&reply, from);
        }

        // The TCP port: open only while someone may come in.
        if !pairing && knocked.is_empty() {
            listener = None;
        }
        if let Some((l, _)) = &listener {
            match l.accept() {
                Ok((stream, peer)) => {
                    quiet = false;
                    let allowed = is_local(peer.ip()) && (pairing || knocked.contains_key(&peer.ip()));
                    // One at a time; anyone else is closed unanswered.
                    if allowed && !ctx.busy.swap(true, Ordering::AcqRel) {
                        let c = ctx.clone();
                        let spawned = std::thread::Builder::new().name("nearby-in".into()).spawn(move || {
                            take(&c, stream);
                            c.busy.store(false, Ordering::Release);
                        });
                        if spawned.is_err() {
                            ctx.busy.store(false, Ordering::Release);
                        }
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(_) => listener = None,
            }
        }
        if quiet {
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}

/// The listener's port, opening it if needed: the fixed port if free.
fn open_listener(listener: &mut Option<(TcpListener, u16)>, port: u16) -> Option<u16> {
    if let Some((_, p)) = listener {
        return Some(*p);
    }
    let l = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))
        .ok()?;
    l.set_nonblocking(true).ok()?;
    let p = l.local_addr().ok()?.port();
    *listener = Some((l, p));
    Some(p)
}

/// One incoming connection, start to end.
fn take(ctx: &Ctx, stream: TcpStream) {
    let Ok(mut w) = Wire::new(stream, ctx.cancel.clone(), HANDSHAKE_IDLE) else {
        return;
    };
    let Ok(first) = w.read_frame(64) else { return };
    let Some(&mode) = first.strip_prefix(MAGIC).and_then(|m| m.first()) else {
        return;
    };
    if first.len() != MAGIC.len() + 1 {
        return;
    }
    let (pairing, findable) = match ctx.config.lock() {
        Ok(c) => (
            c.pairing_until.is_some_and(|u| Instant::now() < u),
            c.findable && !c.paired.is_empty(),
        ),
        Err(_) => return,
    };
    let mut buf = vec![0u8; NOISE_MAX];
    let mut name = vec![0u8; NOISE_MAX];
    let (noise, peer, key, sas) = match mode {
        b'K' if findable => {
            let Some(mut hs) = builder(PAIRED_NOISE, mode, &ctx.me, None, |b| b.build_responder()) else {
                return;
            };
            let Ok(m) = w.read_frame(NOISE_MAX) else { return };
            let Ok(n) = hs.read_message(&m, &mut name) else { return };
            let Some(key) = hs.get_remote_static().and_then(|k| <[u8; 32]>::try_from(k).ok()) else {
                return;
            };
            // Not paired: closed with no answer, so it learns nothing.
            let known = ctx
                .config
                .lock()
                .is_ok_and(|c| c.findable && c.paired.iter().any(|p| same(&p.public, &key)));
            if !known {
                return;
            }
            let Ok(n2) = hs.write_message(&[], &mut buf) else {
                return;
            };
            if w.write_frame(&buf[..n2]).is_err() {
                return;
            }
            let Ok(t) = hs.into_transport_mode() else { return };
            (t, String::from_utf8_lossy(&name[..n]).into_owned(), key, None)
        }
        b'P' if pairing => {
            let Some(mut hs) = builder(PAIRING_NOISE, mode, &ctx.me, None, |b| b.build_responder()) else {
                return;
            };
            let Ok(m) = w.read_frame(NOISE_MAX) else { return };
            if hs.read_message(&m, &mut buf).is_err() {
                return;
            }
            let Ok(n) = hs.write_message(&[], &mut buf) else { return };
            if w.write_frame(&buf[..n]).is_err() {
                return;
            }
            let Ok(m) = w.read_frame(NOISE_MAX) else { return };
            let Ok(n) = hs.read_message(&m, &mut name) else { return };
            let Some(key) = hs.get_remote_static().and_then(|k| <[u8; 32]>::try_from(k).ok()) else {
                return;
            };
            let hash = hs.get_handshake_hash().to_vec();
            let Ok(t) = hs.into_transport_mode() else { return };
            (t, String::from_utf8_lossy(&name[..n]).into_owned(), key, Some(hash))
        }
        _ => return,
    };
    w.limit = None;
    let peer = handoff::clean_name(&peer);
    let mut ch = Chan { w, noise, buf };
    let id = ctx.next_id.fetch_add(1, Ordering::Relaxed);
    let (answer_tx, answer_rx) = channel();
    if let Ok(mut a) = ctx.answer.lock() {
        *a = Some((id, answer_tx));
    }
    receive(ctx, &mut ch, id, &peer, key, sas, &answer_rx);
    if let Ok(mut a) = ctx.answer.lock()
        && a.as_ref().is_some_and(|(i, _)| *i == id)
    {
        *a = None;
    }
    // Always, accepted too: the app restarts as soon as the sender has heard.
    ctx.tell(Incoming::Ended { id });
}

/// The transfer after the handshake, to its end however it ends.
fn receive(
    ctx: &Ctx,
    ch: &mut Chan,
    id: u64,
    peer: &str,
    key: [u8; 32],
    sas: Option<Vec<u8>>,
    answers: &Receiver<bool>,
) {
    if let Some(hash) = &sas {
        // Commit to our nonce before seeing theirs.
        let Some(mine) = random::<32>() else { return };
        if ch.send(&commitment(hash, &mine)).is_err() {
            return;
        }
        let Ok(theirs) = ch.recv() else { return };
        let Ok(theirs) = <[u8; 32]>::try_from(theirs.as_slice()) else {
            return;
        };
        if ch.send(&mine).is_err() {
            return;
        }
        ctx.tell(Incoming::Request {
            id,
            peer: peer.to_string(),
            key,
            code: Some(short_code(hash, &theirs, &mine)),
        });
        let yes = wait_answer(answers, &ctx.cancel, PAIR_DECIDE, ch).unwrap_or(false);
        let _ = ch.send(if yes { b"yes" } else { b"no" });
        if !yes {
            if let Ok(mut c) = ctx.config.lock() {
                c.declined += 1;
                if c.declined >= MAX_DECLINED {
                    c.pairing_until = None;
                }
            }
            return;
        }
        ch.w.idle = PAIR_DECIDE + Duration::from_secs(5);
        match ch.recv() {
            Ok(v) if v == b"yes" => {}
            _ => return,
        }
        ctx.tell(Incoming::Paired {
            id,
            peer: Peer::new(peer, key),
        });
    }

    // The file. Its first message is also the proof that the other side
    // holds its key now: a recording of an old handshake gets this far, but
    // no further, and nobody is shown anything for it.
    ch.w.idle = IDLE;
    let Some(meta) = ch.recv().ok().and_then(|m| serde_json::from_slice::<Meta>(&m).ok()) else {
        return;
    };
    if meta.size > MAX_FILE || meta.sha256.len() != 64 {
        return;
    }
    if sas.is_none() {
        ctx.tell(Incoming::Request {
            id,
            peer: peer.to_string(),
            key,
            code: None,
        });
    }
    let part = ctx.incoming.with_extension("part");
    if !body(ctx, ch, id, &part, &meta) {
        let _ = std::fs::remove_file(&part);
        return;
    }
    if std::fs::rename(&part, &ctx.incoming).is_err() {
        let _ = std::fs::remove_file(&part);
        return;
    }
    if ch.send(b"got").is_err() {
        let _ = std::fs::remove_file(&ctx.incoming);
        return;
    }
    ctx.tell(Incoming::Arrived {
        id,
        path: ctx.incoming.clone(),
    });
    let yes = wait_answer(answers, &ctx.cancel, DECIDE, ch);
    let _ = ch.send(if yes == Some(true) { b"accept" } else { b"decline" });
    // A file nobody accepted doesn't stay.
    if yes != Some(true) {
        let _ = std::fs::remove_file(&ctx.incoming);
    }
}

fn body(ctx: &Ctx, ch: &mut Chan, id: u64, part: &Path, meta: &Meta) -> bool {
    if let Some(parent) = part.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(mut f) = std::fs::File::create(part) else {
        return false;
    };
    let mut h = Sha256::new();
    let mut got = 0u64;
    let mut last_tell = Instant::now();
    while got < meta.size {
        let Ok(plain) = ch.recv() else { return false };
        if plain.is_empty() || got + plain.len() as u64 > meta.size {
            return false;
        }
        if f.write_all(&plain).is_err() {
            return false;
        }
        h.update(&plain);
        got += plain.len() as u64;
        if last_tell.elapsed() > Duration::from_millis(50) || got == meta.size {
            ctx.tell(Incoming::Progress {
                id,
                progress: got as f32 / meta.size.max(1) as f32,
            });
            last_tell = Instant::now();
        }
    }
    f.sync_all().ok();
    handoff::hex(&h.finalize()) == meta.sha256
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU16;

    static NEXT_PORT: AtomicU16 = AtomicU16::new(48300);

    /// Each test's own ports: a device may take any of `PORTS` from it.
    fn port() -> u16 {
        NEXT_PORT.fetch_add(PORTS, Ordering::Relaxed)
    }

    fn wait<E: Clone + std::fmt::Debug>(poll: impl Fn() -> Vec<E>, mut f: impl FnMut(&E) -> bool) -> Vec<E> {
        let start = Instant::now();
        let mut all = Vec::new();
        loop {
            for e in poll() {
                let hit = f(&e);
                all.push(e);
                if hit {
                    return all;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(30), "timed out: {all:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn find(radar: &Job<Vec<Nearby>>, name: &str) -> Nearby {
        let mut found = None;
        wait(
            || radar.poll(),
            |list| {
                found = list.iter().find(|d| d.name == name).cloned();
                found.is_some()
            },
        );
        found.unwrap()
    }

    struct Pair {
        dir: tempfile::TempDir,
        laptop: Arc<Identity>,
        desktop: Arc<Identity>,
        service: Service,
        port: u16,
    }

    /// A receiver ("laptop") and a sender ("desktop") that aren't paired.
    fn devices() -> Pair {
        let dir = tempfile::tempdir().unwrap();
        let laptop = Arc::new(Identity::ephemeral());
        let desktop = Arc::new(Identity::ephemeral());
        let port = port();
        let service = Service::start(
            laptop.clone(),
            "laptop".into(),
            dir.path().join("in.opentern"),
            port,
            || {},
        );
        Pair {
            dir,
            laptop,
            desktop,
            service,
            port,
        }
    }

    fn file(dir: &Path, bytes: &[u8]) -> PathBuf {
        let f = dir.join("out.opentern");
        std::fs::write(&f, bytes).unwrap();
        f
    }

    /// Pairs the two through the whole flow and returns their records.
    fn pair_up(p: &Pair, bytes: &[u8]) -> (Peer, Peer) {
        p.service.set_pairing(true);
        let radar = radar(p.desktop.clone(), Vec::new(), true, p.port, || {});
        let laptop = find(&radar, "laptop");
        assert_eq!(laptop.paired, None);
        let out = send(
            p.desktop.clone(),
            "desktop".into(),
            laptop,
            file(p.dir.path(), bytes),
            || {},
        );
        let ev = wait(|| out.job.poll(), |e| matches!(e, SendEvent::Code(_)));
        let SendEvent::Code(sender_code) = ev.last().unwrap().clone() else {
            panic!()
        };
        let ev = wait(|| p.service.poll(), |e| matches!(e, Incoming::Request { .. }));
        let Incoming::Request { id, peer, code, key } = ev.last().unwrap().clone() else {
            panic!()
        };
        assert_eq!(peer, "desktop");
        assert_eq!(key, p.desktop.public());
        assert_eq!(
            code.as_deref(),
            Some(sender_code.as_str()),
            "both screens show the same code"
        );
        p.service.answer(id, true);
        out.pair(true);
        let ev = wait(|| p.service.poll(), |e| matches!(e, Incoming::Arrived { .. }));
        let receiver_kept = ev
            .iter()
            .find_map(|e| match e {
                Incoming::Paired { peer, .. } => Some(peer.clone()),
                _ => None,
            })
            .expect("paired");
        assert_eq!(std::fs::read(p.dir.path().join("in.opentern")).unwrap(), bytes);
        p.service.answer(id, true);
        let ev = wait(
            || out.job.poll(),
            |e| matches!(e, SendEvent::Accepted | SendEvent::Failed(_)),
        );
        assert_eq!(ev.last(), Some(&SendEvent::Accepted), "{ev:?}");
        let sender_kept = ev
            .iter()
            .find_map(|e| match e {
                SendEvent::Paired(peer) => Some(peer.clone()),
                _ => None,
            })
            .expect("paired");
        (receiver_kept, sender_kept)
    }

    #[test]
    fn pairing_then_sending_straight_away() {
        let p = devices();
        let bytes: Vec<u8> = (0..CHUNK * 3 + 99).map(|i| (i * 7 % 253) as u8).collect();
        let (on_laptop, on_desktop) = pair_up(&p, &bytes);
        assert_eq!(on_laptop.public(), Some(p.desktop.public()));
        assert_eq!(on_desktop.public(), Some(p.laptop.public()));
        assert_eq!(on_desktop.name, "laptop");

        // Paired now: no pairing window, no code.
        p.service.set_pairing(false);
        p.service.set_paired(&[on_laptop]);
        p.service.set_findable(true);
        let _ = std::fs::remove_file(p.dir.path().join("in.opentern"));
        let radar = radar(p.desktop.clone(), vec![p.laptop.public()], false, p.port, || {});
        let laptop = find(&radar, "laptop");
        assert_eq!(laptop.paired, Some(p.laptop.public()));
        let out = send(
            p.desktop.clone(),
            "desktop".into(),
            laptop,
            file(p.dir.path(), b"again"),
            || {},
        );
        let ev = wait(|| p.service.poll(), |e| matches!(e, Incoming::Arrived { .. }));
        assert!(
            ev.iter()
                .any(|e| matches!(e, Incoming::Request { code: None, peer, .. } if peer == "desktop")),
            "{ev:?}"
        );
        let id = match ev.last() {
            Some(Incoming::Arrived { id, .. }) => *id,
            _ => panic!(),
        };
        p.service.answer(id, false);
        let ev = wait(
            || out.job.poll(),
            |e| matches!(e, SendEvent::Declined | SendEvent::Failed(_)),
        );
        assert_eq!(ev.last(), Some(&SendEvent::Declined));
        assert!(!ev.iter().any(|e| matches!(e, SendEvent::Code(_))));
        assert!(
            !p.dir.path().join("in.opentern").exists(),
            "a declined file doesn't stay"
        );
    }

    #[test]
    fn a_stranger_gets_no_answer_and_finds_no_port() {
        let p = devices();
        p.service.set_paired(&[Peer::new("desktop", p.desktop.public())]);
        p.service.set_findable(true);
        // A device that isn't paired: its probes go unanswered, even ones
        // asking for new devices (no pairing window is open).
        let stranger = Arc::new(Identity::ephemeral());
        let radar = radar(stranger, vec![p.laptop.public()], true, p.port, || {});
        std::thread::sleep(Duration::from_secs(3));
        assert!(radar.poll().iter().all(|l| l.is_empty()));
        assert!(
            TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], p.port)), CONNECT).is_err(),
            "the port stays shut"
        );
    }

    /// A recorded first message from a paired device, played back: the
    /// handshake answers it, but nothing reaches the person and no file is
    /// asked for, since the replayer can't send anything sealed.
    #[test]
    fn a_replayed_handshake_shows_nothing() {
        let p = devices();
        p.service.set_paired(&[Peer::new("desktop", p.desktop.public())]);
        p.service.set_findable(true);
        let radar = radar(p.desktop.clone(), vec![p.laptop.public()], false, p.port, || {});
        let laptop = find(&radar, "laptop");
        let stream = TcpStream::connect(laptop.addr).unwrap();
        let mut w = Wire::new(stream, Arc::new(AtomicBool::new(false)), Duration::from_secs(5)).unwrap();
        w.write_frame(&[MAGIC, b"K"].concat()).ok().unwrap();
        let mut hs = builder(PAIRED_NOISE, b'K', &p.desktop, Some(&p.laptop.public()), |b| {
            b.build_initiator()
        })
        .unwrap();
        let mut buf = vec![0u8; NOISE_MAX];
        let n = hs.write_message(b"desktop", &mut buf).unwrap();
        w.write_frame(&buf[..n]).ok().unwrap();
        // The answer comes; then the "replayer" goes quiet and hangs up.
        assert!(w.read_frame(NOISE_MAX).is_ok());
        std::thread::sleep(Duration::from_millis(500));
        drop(w);
        std::thread::sleep(Duration::from_millis(500));
        let ev = p.service.poll();
        assert!(
            !ev.iter()
                .any(|e| matches!(e, Incoming::Request { .. } | Incoming::Arrived { .. })),
            "{ev:?}"
        );
    }

    #[test]
    fn packets_from_the_network_never_panic() {
        let me = Identity::ephemeral();
        let friend = Identity::ephemeral();
        let probe = make_probe(&me, &[friend.public()], true, &[3; NONCE]);
        crate::fuzzing::bytes_target("nearby probe", &probe, |b| {
            let _ = read_probe(b);
        });
        let pair = me.pair_key(&friend.public()).unwrap();
        let keys = [(friend.public(), pair)];
        let nonces: VecDeque<[u8; NONCE]> = [[3; NONCE]].into();
        let hello = serde_json::to_vec(&Hello {
            name: "x".into(),
            port: 1,
            session: "s".into(),
        })
        .unwrap();
        let mut plain = REPLY.to_vec();
        plain.push(2);
        plain.extend_from_slice(&hello);
        let from = SocketAddr::from(([192, 168, 1, 9], 9));
        crate::fuzzing::bytes_target("nearby reply", &plain, |b| {
            let _ = read_reply(b, from, &keys, &nonces, true);
        });
    }

    #[test]
    fn a_knock_from_a_paired_device_doesnt_let_a_stranger_in() {
        let p = devices();
        p.service.set_paired(&[Peer::new("desktop", p.desktop.public())]);
        p.service.set_findable(true);
        // The paired device knocks; a stranger on the same address tries
        // the paired handshake with its own key and is cut off unanswered.
        let radar = radar(p.desktop.clone(), vec![p.laptop.public()], false, p.port, || {});
        let mut laptop = find(&radar, "laptop");
        let stranger = Arc::new(Identity::ephemeral());
        laptop.paired = Some(p.laptop.public());
        let out = send(stranger, "evil".into(), laptop, file(p.dir.path(), b"x"), || {});
        let ev = wait(|| out.job.poll(), |e| matches!(e, SendEvent::Failed(_)));
        assert_eq!(ev.last(), Some(&SendEvent::Failed(SendError::Unreachable)));
        assert!(p.service.poll().is_empty(), "nothing reached the person");
    }

    #[test]
    fn declining_to_trust_sends_nothing() {
        let p = devices();
        p.service.set_pairing(true);
        let radar = radar(p.desktop.clone(), Vec::new(), true, p.port, || {});
        let laptop = find(&radar, "laptop");
        let out = send(
            p.desktop.clone(),
            "desktop".into(),
            laptop,
            file(p.dir.path(), b"secret"),
            || {},
        );
        let ev = wait(|| p.service.poll(), |e| matches!(e, Incoming::Request { .. }));
        let Some(Incoming::Request { id, .. }) = ev.last() else {
            panic!()
        };
        // The sender has said yes; the receiver says no.
        out.pair(true);
        p.service.answer(*id, false);
        let ev = wait(|| out.job.poll(), |e| matches!(e, SendEvent::Failed(_)));
        assert_eq!(ev.last(), Some(&SendEvent::Failed(SendError::NotTrusted)));
        assert!(!ev.iter().any(|e| matches!(e, SendEvent::Progress(_))));
        assert!(!p.dir.path().join("in.opentern").exists());
        assert!(!p.dir.path().join("in.part").exists());
    }

    #[test]
    fn the_sender_saying_no_sends_nothing() {
        let p = devices();
        p.service.set_pairing(true);
        let radar = radar(p.desktop.clone(), Vec::new(), true, p.port, || {});
        let laptop = find(&radar, "laptop");
        let out = send(
            p.desktop.clone(),
            "desktop".into(),
            laptop,
            file(p.dir.path(), b"secret"),
            || {},
        );
        let ev = wait(|| p.service.poll(), |e| matches!(e, Incoming::Request { .. }));
        let Some(Incoming::Request { id, .. }) = ev.last() else {
            panic!()
        };
        p.service.answer(*id, true);
        out.pair(false);
        let ev = wait(|| p.service.poll(), |e| matches!(e, Incoming::Ended { .. }));
        assert!(
            !ev.iter()
                .any(|e| matches!(e, Incoming::Paired { .. } | Incoming::Arrived { .. }))
        );
        assert!(!p.dir.path().join("in.opentern").exists());
    }

    #[test]
    fn probes_say_nothing_to_anyone_else() {
        let me = Identity::ephemeral();
        let friend = Identity::ephemeral();
        let a = make_probe(&me, &[friend.public()], false, &[1; NONCE]);
        let b = make_probe(&me, &[friend.public()], false, &[2; NONCE]);
        // Neither key, nor anything repeated between probes.
        for k in [me.public(), friend.public()] {
            assert!(!a.windows(8).any(|w| k.windows(8).any(|x| x == w)));
        }
        let (pa, pb) = (read_probe(&a).unwrap(), read_probe(&b).unwrap());
        assert_ne!(pa.tags[0], pb.tags[0]);
        // Only the friend's key checks the tag, and not for the sender itself.
        let pair = friend.pair_key(&me.public()).unwrap();
        assert!(same(pa.tags[0], &probe_tag(&pair, pa.nonce, &friend.public())));
        assert!(!same(pa.tags[0], &probe_tag(&pair, pa.nonce, &me.public())));
    }

    #[test]
    fn bad_probes_are_ignored() {
        assert!(read_probe(b"").is_none());
        assert!(read_probe(PROBE).is_none());
        let mut too_many = PROBE.to_vec();
        too_many.push(0);
        too_many.extend_from_slice(&[0; NONCE]);
        too_many.push(200);
        too_many.extend(std::iter::repeat_n(0, 200 * TAG));
        assert!(read_probe(&too_many).is_none());
        let mut short = PROBE.to_vec();
        short.push(0);
        short.extend_from_slice(&[0; NONCE]);
        short.push(1);
        short.extend_from_slice(&[0; TAG - 1]);
        assert!(read_probe(&short).is_none());
    }

    #[test]
    fn a_device_key_is_made_once_and_kept_private() {
        let d = tempfile::tempdir().unwrap();
        let a = Identity::load_or_create(d.path()).unwrap();
        let b = Identity::load_or_create(d.path()).unwrap();
        assert_eq!(a.public(), b.public());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d.path().join(KEY_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only the owner can read it");
        }
        std::fs::write(d.path().join(KEY_FILE), "garbage").unwrap();
        let c = Identity::load_or_create(d.path()).unwrap();
        assert_ne!(c.public(), a.public());
    }

    #[test]
    fn the_code_needs_both_nonces() {
        let h = [5u8; 32];
        let a = short_code(&h, &[1; 32], &[2; 32]);
        assert_eq!(a.len(), 4);
        assert_ne!(a, short_code(&h, &[1; 32], &[3; 32]));
        assert_ne!(commitment(&h, &[1; 32]), commitment(&h, &[2; 32]));
    }

    #[test]
    fn hmac_matches_the_standard() {
        // RFC 4231 test case 2 has a short key; this is a 32-byte one checked
        // against Python's hmac module.
        let key = [0x0b; 32];
        let got = hmac(&key, &[b"Hi There"]);
        assert_eq!(
            handoff::hex(&got),
            "198a607eb44bfbc69903a0f1cf2bbdc5ba0aa3f3d9ae3c1c7a3b1696a0b68cf7"
        );
    }

    #[test]
    fn peers_round_trip_and_bad_ones_drop() {
        let k = Identity::ephemeral().public();
        let list = vec![Peer::new("Laptop\u{202E}", k)];
        let json = serde_json::to_string(&list).unwrap();
        let back = parse_peers(&json);
        assert_eq!(back, list);
        assert_eq!(back[0].name, "Laptop");
        assert!(parse_peers(r#"[{"name":"x","key":"nothex"}]"#).is_empty());
        assert!(parse_peers("garbage").is_empty());
    }
}
#[cfg(test)]
mod one_computer {
    use super::*;

    /// Two windows (two workspaces) on one computer: each answers its own
    /// paired devices, the other's being there doesn't hide it.
    #[test]
    fn two_on_one_computer_both_answer() {
        let d = tempfile::tempdir().unwrap();
        let port = 48290;
        let a = Arc::new(Identity::ephemeral());
        let b = Arc::new(Identity::ephemeral());
        let sb = Service::start(b.clone(), "b".into(), d.path().join("b"), port, || {});
        sb.set_paired(&[Peer::new("a", a.public())]);
        sb.set_findable(true);
        std::thread::sleep(Duration::from_millis(300));
        let sa = Service::start(a.clone(), "a".into(), d.path().join("a"), port, || {});
        sa.set_paired(&[Peer::new("b", b.public())]);
        sa.set_findable(true);
        std::thread::sleep(Duration::from_millis(300));
        for (me, them, name) in [(&a, &b, "b"), (&b, &a, "a")] {
            let r = radar(me.clone(), vec![them.public()], false, port, || {});
            let start = Instant::now();
            loop {
                if r.poll()
                    .iter()
                    .any(|l| l.iter().any(|x| x.name == name && x.paired.is_some()))
                {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(10), "{name} not found");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        drop((sa, sb));
    }
}
