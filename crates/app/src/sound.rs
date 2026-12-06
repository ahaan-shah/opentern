//! Alert sounds (issue #44): six tones made here, three calm and three
//! plain, played by Opentern itself, so they work whatever the
//! notification setting, with a repeat count ("until I stop it" by default)
//! and a volume.
//!
//! One player per process (the app, or the background helper): a ring is
//! keyed by its alert, plays the newest alert's tone, and stops when the
//! person dismisses or mutes it. Playing: `PlaySoundW` on Windows,
//! `afplay` on macOS, and on Linux whichever of `pw-play`, `paplay` and
//! `aplay` is there (no audio library is linked: Opentern must start on a
//! computer without one). Headless runs play nothing.

use crate::i18n::{nt, tr, trf};
use opentern_engine::alerts::Alert;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

pub const TONE_KEY: &str = "alert_tone";
pub const REPEAT_KEY: &str = "alert_repeat";
pub const VOLUME_KEY: &str = "alert_volume";
const RATE: u32 = 44_100;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Chime,
    Marimba,
    Harp,
    Ping,
    Beep,
    Alarm,
}

impl Tone {
    pub const ALL: [Tone; 6] = [
        Tone::Chime,
        Tone::Marimba,
        Tone::Harp,
        Tone::Ping,
        Tone::Beep,
        Tone::Alarm,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Tone::Chime => "chime",
            Tone::Marimba => "marimba",
            Tone::Harp => "harp",
            Tone::Ping => "ping",
            Tone::Beep => "beep",
            Tone::Alarm => "alarm",
        }
    }

    pub fn from_key(k: &str) -> Option<Tone> {
        Tone::ALL.into_iter().find(|t| t.key() == k)
    }

    /// Its name (English: `tr` it where it's drawn).
    pub fn name(self) -> &'static str {
        match self {
            Tone::Chime => nt!("Chime"),
            Tone::Marimba => nt!("Marimba"),
            Tone::Harp => nt!("Harp"),
            Tone::Ping => nt!("Ping"),
            Tone::Beep => nt!("Beep"),
            Tone::Alarm => nt!("Alarm"),
        }
    }

    /// The pause before it plays again.
    fn gap(self) -> Duration {
        Duration::from_millis(match self {
            Tone::Chime | Tone::Marimba | Tone::Harp => 900,
            Tone::Ping => 700,
            Tone::Beep => 600,
            Tone::Alarm => 300,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Repeat {
    /// Until the person dismisses or mutes it.
    Until,
    Times(u32),
}

impl Repeat {
    pub const ALL: [Repeat; 6] = [
        Repeat::Until,
        Repeat::Times(1),
        Repeat::Times(2),
        Repeat::Times(3),
        Repeat::Times(5),
        Repeat::Times(10),
    ];

    /// As saved: 0 for "until I stop it", else the count.
    pub fn code(self) -> u32 {
        match self {
            Repeat::Until => 0,
            Repeat::Times(n) => n,
        }
    }

    pub fn from_code(n: u32) -> Repeat {
        if n == 0 {
            Repeat::Until
        } else {
            Repeat::Times(n.min(100))
        }
    }

    /// In the interface's language.
    pub fn label(self) -> String {
        match self {
            Repeat::Until => tr("Until I stop it").into(),
            Repeat::Times(1) => tr("Once").into(),
            Repeat::Times(n) => trf!("{n} times"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spec {
    pub tone: Tone,
    pub repeat: Repeat,
    /// 0..1.
    pub volume: f32,
}

/// What Settings → Notifications says.
pub fn defaults(store: &opentern_core::Store) -> Spec {
    Spec {
        tone: store
            .value(TONE_KEY)
            .and_then(|k| Tone::from_key(&k))
            .unwrap_or(Tone::Chime),
        repeat: store
            .value(REPEAT_KEY)
            .and_then(|v| v.parse().ok())
            .map(Repeat::from_code)
            .unwrap_or(Repeat::Until),
        volume: store
            .value(VOLUME_KEY)
            .and_then(|v| v.parse::<f32>().ok())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(0.8),
    }
}

/// An alert's sound: its own tone and repeat where it has them.
pub fn for_alert(store: &opentern_core::Store, a: &Alert) -> Spec {
    let mut s = defaults(store);
    if let Some(t) = a.tone.as_deref().and_then(Tone::from_key) {
        s.tone = t;
    }
    if let Some(r) = a.repeat {
        s.repeat = Repeat::from_code(r);
    }
    s
}

// ------------------------------------------------------------------- making

/// Adds a struck note: a quick attack, then an exponential fade, with
/// overtones `(ratio, level)`.
fn note(buf: &mut [f32], at: f32, freq: f32, len: f32, decay: f32, partials: &[(f32, f32)]) {
    let start = (at * RATE as f32) as usize;
    let n = (len * RATE as f32) as usize;
    for i in 0..n {
        let Some(s) = buf.get_mut(start + i) else { break };
        let t = i as f32 / RATE as f32;
        let attack = (t / 0.006).min(1.0);
        // The last 30 ms fade to nothing, so a cut never clicks.
        let tail = ((len - t) / 0.03).clamp(0.0, 1.0);
        let env = attack * tail * (-decay * t).exp();
        let mut v = 0.0;
        for (k, (ratio, level)) in partials.iter().enumerate() {
            // Higher overtones die away faster, as on a struck bar.
            let fade = (-(decay * k as f32 * 0.8) * t).exp();
            v += level * fade * (std::f32::consts::TAU * freq * ratio * t).sin();
        }
        *s += v * env;
    }
}

/// A plain beep: flat, with soft edges.
fn beep(buf: &mut [f32], at: f32, freq: f32, len: f32) {
    let start = (at * RATE as f32) as usize;
    let n = (len * RATE as f32) as usize;
    for i in 0..n {
        let Some(s) = buf.get_mut(start + i) else { break };
        let t = i as f32 / RATE as f32;
        let edge = (t / 0.008).min((len - t) / 0.008).clamp(0.0, 1.0);
        let w = std::f32::consts::TAU * freq * t;
        *s += edge * (w.sin() + 0.18 * (3.0 * w).sin() + 0.06 * (5.0 * w).sin());
    }
}

/// The tone as samples, at `volume`.
pub fn render(tone: Tone, volume: f32) -> Vec<i16> {
    let len = match tone {
        Tone::Chime => 1.6,
        Tone::Marimba => 1.0,
        Tone::Harp => 1.9,
        Tone::Ping => 0.55,
        Tone::Beep => 0.42,
        Tone::Alarm => 1.3,
    };
    let mut b = vec![0.0f32; (len * RATE as f32) as usize];
    let bell = [(1.0, 1.0), (2.76, 0.22), (5.4, 0.07)];
    let bar = [(1.0, 1.0), (4.0, 0.16), (10.0, 0.03)];
    let string = [(1.0, 1.0), (2.0, 0.38), (3.0, 0.14), (4.0, 0.05)];
    match tone {
        // Two soft bell notes, falling.
        Tone::Chime => {
            note(&mut b, 0.0, 1318.5, 1.25, 2.6, &bell);
            note(&mut b, 0.3, 987.8, 1.3, 2.6, &bell);
        }
        // Three wooden notes, rising.
        Tone::Marimba => {
            for (k, f) in [523.25, 659.25, 783.99].into_iter().enumerate() {
                note(&mut b, k as f32 * 0.16, f, 0.62, 7.0, &bar);
            }
        }
        // A slow plucked arpeggio.
        Tone::Harp => {
            for (k, f) in [392.0, 493.88, 587.33, 783.99].into_iter().enumerate() {
                note(&mut b, k as f32 * 0.13, f, 1.45, 3.0, &string);
            }
        }
        Tone::Ping => note(&mut b, 0.0, 1760.0, 0.55, 8.5, &[(1.0, 1.0), (2.0, 0.08)]),
        Tone::Beep => {
            beep(&mut b, 0.0, 880.0, 0.13);
            beep(&mut b, 0.24, 880.0, 0.13);
        }
        // An alarm clock: two bursts of four.
        Tone::Alarm => {
            for burst in 0..2 {
                for k in 0..4 {
                    beep(&mut b, burst as f32 * 0.68 + k as f32 * 0.14, 1000.0, 0.08);
                }
            }
        }
    }
    let peak = b.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    // Loudness follows the square of the slider, as ears hear it.
    let gain = 0.9 * volume.clamp(0.0, 1.0).powi(2) / peak;
    b.iter().map(|v| (v * gain * i16::MAX as f32).round() as i16).collect()
}

/// 16-bit mono PCM in a WAV file's bytes.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

// ------------------------------------------------------------------ playing

/// A preview's key (Settings' play button): never an alert's.
const PREVIEW: i64 = i64::MIN;

struct Ring {
    key: i64,
    spec: Spec,
    /// Plays left; none: until stopped.
    left: Option<u32>,
}

#[derive(Default)]
struct State {
    rings: Vec<Ring>,
    /// The key playing now.
    current: Option<i64>,
}

struct Player {
    state: Mutex<State>,
    wake: Condvar,
    /// Cuts the tone playing now short.
    cut: AtomicBool,
    /// Read where the system's player needs a file (not Windows).
    #[cfg_attr(windows, allow(dead_code))]
    dir: Mutex<Option<PathBuf>>,
    /// Why the last tone couldn't play, if it couldn't.
    problem: Mutex<Option<String>>,
}

fn player() -> &'static Player {
    static P: OnceLock<&'static Player> = OnceLock::new();
    P.get_or_init(|| {
        let p: &'static Player = Box::leak(Box::new(Player {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            cut: AtomicBool::new(false),
            dir: Mutex::new(None),
            problem: Mutex::new(None),
        }));
        let _ = std::thread::Builder::new()
            .name("alert-sound".into())
            .spawn(move || run(p));
        p
    })
}

/// Where the tones are written for the system's player: the workspace's
/// cache folder.
pub fn init(dir: PathBuf) {
    if let Ok(mut d) = player().dir.lock() {
        *d = Some(dir);
    }
}

/// Starts (or restarts) an alert's ring.
pub fn ring(key: i64, spec: Spec) {
    let p = player();
    if let Ok(mut s) = p.state.lock() {
        s.rings.retain(|r| r.key != key);
        let left = match spec.repeat {
            Repeat::Until => None,
            Repeat::Times(n) => Some(n.max(1)),
        };
        s.rings.push(Ring { key, spec, left });
        // A newer ring takes over from the one playing now.
        if s.current.is_some_and(|c| c != key) {
            p.cut.store(true, Ordering::Relaxed);
            stop_device();
        }
    }
    p.wake.notify_all();
}

/// Plays a tone once, now (Settings' play button).
pub fn preview(spec: Spec) {
    ring(
        PREVIEW,
        Spec {
            repeat: Repeat::Times(1),
            ..spec
        },
    );
}

/// Stops an alert's ring (dismissed or muted).
pub fn stop(key: i64) {
    let p = player();
    if let Ok(mut s) = p.state.lock() {
        s.rings.retain(|r| r.key != key);
        if s.current == Some(key) {
            p.cut.store(true, Ordering::Relaxed);
            stop_device();
        }
    }
    p.wake.notify_all();
}

pub fn stop_all() {
    let p = player();
    if let Ok(mut s) = p.state.lock() {
        s.rings.clear();
        if s.current.is_some() {
            p.cut.store(true, Ordering::Relaxed);
            stop_device();
        }
    }
    p.wake.notify_all();
}

/// Whether an alert is ringing: a stopped one isn't, even while the last
/// moment of its tone is being cut off.
pub fn ringing(key: i64) -> bool {
    player()
        .state
        .lock()
        .is_ok_and(|s| s.rings.iter().any(|r| r.key == key))
}

/// Whether any alert is still ringing (the background helper waits).
pub fn any_ringing() -> bool {
    player()
        .state
        .lock()
        .is_ok_and(|s| s.rings.iter().any(|r| r.key != PREVIEW))
}

/// Why sound can't play here, if it can't.
pub fn problem() -> Option<String> {
    if let Err(e) = backend() {
        return Some(e);
    }
    player().problem.lock().ok().and_then(|p| p.clone())
}

fn run(p: &'static Player) {
    loop {
        // The newest ring.
        let (key, spec) = {
            let Ok(mut s) = p.state.lock() else { return };
            while s.rings.is_empty() {
                s.current = None;
                s = match p.wake.wait(s) {
                    Ok(s) => s,
                    Err(_) => return,
                };
            }
            let r = s.rings.last().map(|r| (r.key, r.spec));
            let Some((key, spec)) = r else { continue };
            s.current = Some(key);
            p.cut.store(false, Ordering::Relaxed);
            (key, spec)
        };
        let result = play(p, spec);
        if let Ok(mut pr) = p.problem.lock() {
            *pr = result.err();
        }
        let Ok(mut s) = p.state.lock() else { return };
        let cut = p.cut.load(Ordering::Relaxed);
        if !cut && let Some(r) = s.rings.iter_mut().find(|r| r.key == key) {
            match &mut r.left {
                Some(n) if *n <= 1 => s.rings.retain(|r| r.key != key),
                Some(n) => *n -= 1,
                None => {}
            }
        }
        s.current = None;
        // The pause before the next play; a new ring or a stop ends it.
        if s.rings.iter().any(|r| r.key == key) && !cut {
            let _ = p.wake.wait_timeout(s, spec.tone.gap());
        }
    }
}

fn play(p: &Player, spec: Spec) -> Result<(), String> {
    let samples = render(spec.tone, spec.volume);
    // Tests and headless runs make no noise.
    if cfg!(test) || crate::app::headless() {
        std::thread::sleep(Duration::from_millis(20));
        return Ok(());
    }
    let bytes = wav(&samples);
    play_device(p, spec, &bytes)
}

#[cfg(windows)]
fn play_device(_p: &Player, _spec: Spec, bytes: &[u8]) -> Result<(), String> {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
    // Plays the bytes and returns when done, or when `stop_device` cuts it.
    let ok = unsafe {
        PlaySoundW(
            bytes.as_ptr() as *const u16,
            std::ptr::null_mut(),
            SND_MEMORY | SND_SYNC | SND_NODEFAULT,
        )
    };
    if ok == 0 {
        return Err(nt!("Couldn't play the sound").into());
    }
    Ok(())
}

#[cfg(windows)]
fn stop_device() {
    use windows_sys::Win32::Media::Audio::PlaySoundW;
    unsafe {
        PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
    }
}

#[cfg(windows)]
fn backend() -> Result<(), String> {
    Ok(())
}

/// The system's player: tried in order, the first that runs is kept.
#[cfg(not(windows))]
const PLAYERS: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
    &[("/usr/bin/afplay", &[])]
} else {
    &[("pw-play", &[]), ("paplay", &[]), ("aplay", &["-q"])]
};

#[cfg(not(windows))]
fn backend() -> Result<(), String> {
    static FOUND: OnceLock<Option<usize>> = OnceLock::new();
    let found = FOUND.get_or_init(|| {
        PLAYERS.iter().position(|(cmd, _)| {
            if cmd.starts_with('/') {
                std::path::Path::new(cmd).exists()
            } else {
                std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(cmd).is_file()))
            }
        })
    });
    match found {
        Some(_) => Ok(()),
        None => Err(nt!("No sound player found").into()),
    }
}

#[cfg(not(windows))]
fn play_device(p: &Player, spec: Spec, bytes: &[u8]) -> Result<(), String> {
    backend()?;
    let Some(dir) = p.dir.lock().ok().and_then(|d| d.clone()) else {
        return Err(nt!("Couldn't play the sound").into());
    };
    let dir = dir.join("sounds");
    std::fs::create_dir_all(&dir).map_err(|e| crate::i18n::msg!("Couldn't play the sound: {e}"))?;
    // One file per tone and volume, made once.
    let file = dir.join(format!(
        "{}-{}.wav",
        spec.tone.key(),
        (spec.volume * 100.0).round() as u32
    ));
    if std::fs::metadata(&file).map(|m| m.len()).ok() != Some(bytes.len() as u64) {
        std::fs::write(&file, bytes).map_err(|e| crate::i18n::msg!("Couldn't play the sound: {e}"))?;
    }
    for (cmd, args) in PLAYERS {
        let child = std::process::Command::new(cmd)
            .args(*args)
            .arg(&file)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(crate::i18n::msg!("Couldn't play the sound: {e}")),
        };
        loop {
            if p.cut.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(());
            }
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                // This one couldn't (no server for it): the next may.
                Ok(Some(_)) => break,
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(crate::i18n::msg!("Couldn't play the sound: {e}")),
            }
        }
    }
    Err(nt!("Couldn't play the sound").into())
}

#[cfg(not(windows))]
fn stop_device() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tone_is_sound_and_follows_the_volume() {
        for tone in Tone::ALL {
            let loud = render(tone, 1.0);
            let quiet = render(tone, 0.5);
            assert!(loud.len() > RATE as usize / 4, "{tone:?}");
            let peak = |s: &[i16]| s.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!(peak(&loud) > 20_000 && peak(&loud) < i16::MAX as u16, "{tone:?}");
            assert!(peak(&quiet) < peak(&loud) / 3, "{tone:?}");
            // Starts and ends quietly: no click.
            assert!(
                loud[0].unsigned_abs() < 500 && loud.last().unwrap().unsigned_abs() < 500,
                "{tone:?}"
            );
            assert_eq!(Tone::from_key(tone.key()), Some(tone));
        }
        assert!(render(Tone::Chime, 0.0).iter().all(|v| *v == 0));
    }

    #[test]
    fn the_wav_header_is_right() {
        let w = wav(&[1, -1, 2]);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 6);
        assert_eq!(w.len(), 44 + 6);
    }

    #[test]
    fn rings_stop_when_told_or_when_their_count_is_done() {
        let spec = |repeat| Spec {
            tone: Tone::Ping,
            repeat,
            volume: 0.5,
        };
        ring(9001, spec(Repeat::Until));
        assert!(ringing(9001) && any_ringing());
        stop(9001);
        assert!(!ringing(9001));
        ring(9002, spec(Repeat::Times(2)));
        let start = std::time::Instant::now();
        while ringing(9002) {
            assert!(start.elapsed() < Duration::from_secs(10), "never stopped");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(Repeat::from_code(Repeat::Until.code()), Repeat::Until);
        assert_eq!(Repeat::from_code(3), Repeat::Times(3));
    }
}
