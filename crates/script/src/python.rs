//! The Python host: the SDK is embedded in the app and unpacked to the
//! workspace; each script gets a `python -u _runner.py <script>` process
//! speaking JSON lines.

use crossbeam_channel::{Receiver, Sender, unbounded};
use opentern_core::Bar;
use serde::Deserialize;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const SDK: [(&str, &str); 3] = [
    ("__init__.py", include_str!("../../../python/opentern/__init__.py")),
    ("ta.py", include_str!("../../../python/opentern/ta.py")),
    ("_runner.py", include_str!("../../../python/opentern/_runner.py")),
];

/// Writes the SDK to `<dir>/opentern/` (only files that changed) and
/// returns the runner's path.
pub fn install_sdk(dir: &Path) -> std::io::Result<PathBuf> {
    let pkg = dir.join("opentern");
    std::fs::create_dir_all(&pkg)?;
    for (name, src) in SDK {
        let p = pkg.join(name);
        if std::fs::read_to_string(&p).ok().as_deref() != Some(src) {
            std::fs::write(&p, src)?;
        }
    }
    Ok(pkg.join("_runner.py"))
}

/// The Python to use: `OPENTERN_PYTHON`, else `python3`, else `python`
/// (`python` first on Windows: python.org's installer registers only that
/// name, and a `python3` there is often the Microsoft Store's stand-in,
/// which opens a console and waits).
pub fn interpreter() -> Option<String> {
    if let Ok(p) = std::env::var("OPENTERN_PYTHON") {
        return Some(p);
    }
    let names = if cfg!(windows) {
        ["python", "python3"]
    } else {
        ["python3", "python"]
    };
    names.into_iter().find_map(|c| {
        hidden(Command::new(c))
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()
            .filter(|s| s.success())
            .map(|_| c.to_string())
    })
}

/// A command that opens no console window on Windows (the app has none
/// of its own, so Windows would give each Python process one).
fn hidden(mut cmd: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = &mut cmd;
    cmd
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct InputDesc {
    pub id: String,
    pub title: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub default: serde_json::Value,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Meta {
    pub name: String,
    #[serde(default)]
    pub short: String,
    #[serde(default)]
    pub overlay: bool,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub precision: Option<u8>,
    #[serde(default)]
    pub inputs: Vec<InputDesc>,
    /// Strategy properties (`strategy(...)` arguments).
    #[serde(default)]
    pub props: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PlotOut {
    pub title: String,
    pub values: Vec<Option<f64>>,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub width: u8,
    #[serde(default)]
    pub style: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct HLineOut {
    pub title: String,
    pub value: f64,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub style: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Output {
    #[serde(default)]
    pub plots: Vec<PlotOut>,
    #[serde(default)]
    pub hlines: Vec<HLineOut>,
    /// Strategy orders, one per bar where a `when` was true.
    #[serde(default)]
    pub intents: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Reply {
    ok: bool,
    #[serde(default)]
    meta: Option<Meta>,
    #[serde(default)]
    out: Option<Output>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    log: String,
}

/// The longest one request may take. A script still busy after it is
/// stopped: an endless loop would otherwise keep the worker waiting for a
/// reply forever and the process spinning, even after the app quits.
const PATIENCE: Duration = if cfg!(test) {
    Duration::from_secs(3)
} else {
    // Generous on purpose: a heavy script on a long history, on an old
    // computer, must not be cut off. A stuck one costs these minutes once
    // (an edit or removing it stops it at once). The message says 3 minutes.
    Duration::from_secs(3 * 60)
};

/// How soon a script that didn't load is tried again, at first and at most.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MOST: Duration = Duration::from_secs(30);

struct Process {
    child: Child,
    stdin: ChildStdin,
    /// Reply lines, read on a thread of their own so a wait can give up.
    replies: Receiver<std::io::Result<String>>,
}

/// Why a request got no reply.
enum NoReply {
    Failed(std::io::Error),
    /// Over [`PATIENCE`].
    TooLong,
    /// Asked to stop waiting (the script was edited, or removed).
    Stopped,
}

impl Process {
    fn spawn(python: &str, runner: &Path, script: &Path) -> std::io::Result<Process> {
        let mut child = hidden(Command::new(python))
            .arg("-u")
            .arg(runner)
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("no stdin"))?;
        let stdout = BufReader::new(child.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?);
        let (tx, replies) = unbounded();
        // Ends when the process does (its stdout closes).
        std::thread::Builder::new().name("python-out".into()).spawn(move || {
            for line in stdout.lines() {
                if tx.send(line).is_err() {
                    break;
                }
            }
        })?;
        Ok(Process { child, stdin, replies })
    }

    /// Sends `req` and waits for the reply, checking `stop` a few times a
    /// second.
    fn ask(&mut self, req: &serde_json::Value, mut stop: impl FnMut() -> bool) -> Result<Reply, NoReply> {
        let mut line = req.to_string();
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(NoReply::Failed)?;
        let started = Instant::now();
        loop {
            match self.replies.recv_timeout(Duration::from_millis(200)) {
                Ok(Ok(answer)) => {
                    return serde_json::from_str(&answer).map_err(|e| NoReply::Failed(std::io::Error::other(e)));
                }
                Ok(Err(e)) => return Err(NoReply::Failed(e)),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    return Err(NoReply::Failed(std::io::Error::other("the Python process ended")));
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    if stop() {
                        return Err(NoReply::Stopped);
                    }
                    if started.elapsed() > PATIENCE {
                        return Err(NoReply::TooLong);
                    }
                }
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// What a runner reports back.
#[derive(Clone, Debug)]
pub enum Event {
    /// The script's declarations (after load and every reload).
    Described(Meta),
    /// Results for the run numbered `seq`, computed on `bars` bars.
    Output {
        seq: u64,
        meta: Meta,
        out: Output,
        bars: usize,
    },
    /// Something went wrong; the message is for people.
    Error(String),
    /// What the script printed.
    Log(String),
}

struct Job {
    seq: u64,
    bars: Arc<Vec<Bar>>,
    inputs: serde_json::Value,
    extra: Extra,
}

/// Other indicators' lines a script reads: (the name its `input.source`
/// returned, one value per bar). `bars[name]` gives them in Python.
pub type Extra = Vec<(String, Arc<Vec<f64>>)>;

/// A script's worker: send it bars with [`Runner::run`]; read results with
/// [`Runner::poll`]. Only the newest pending request is run.
pub struct Runner {
    pub path: PathBuf,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    seq: u64,
}

impl Runner {
    /// Starts the worker. `sdk_dir` is where the SDK is unpacked; `wake`
    /// asks the UI to look for results.
    pub fn start(script: PathBuf, sdk_dir: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) -> Runner {
        let (jobs, job_rx) = unbounded();
        let (ev_tx, events) = unbounded();
        let path = script.clone();
        let _ = std::thread::Builder::new()
            .name("python".into())
            .spawn(move || worker(script, sdk_dir, job_rx, ev_tx, wake));
        Runner {
            path,
            jobs,
            events,
            seq: 0,
        }
    }

    /// Asks for a run on these bars; returns its number.
    pub fn run(&mut self, bars: Arc<Vec<Bar>>, inputs: serde_json::Value, extra: Extra) -> u64 {
        self.seq += 1;
        let _ = self.jobs.send(Job {
            seq: self.seq,
            bars,
            inputs,
            extra,
        });
        self.seq
    }

    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }
}

fn bars_json(bars: &[Bar], extra: &Extra) -> serde_json::Value {
    // One value per bar; na (null) where the line has none.
    let lines: serde_json::Map<String, serde_json::Value> = extra
        .iter()
        .map(|(k, v)| {
            let vals: Vec<Option<f64>> = (0..bars.len())
                .map(|i| v.get(i).copied().filter(|x| x.is_finite()))
                .collect();
            (k.clone(), serde_json::json!(vals))
        })
        .collect();
    serde_json::json!({
        "extra": lines,
        "time": bars.iter().map(|b| b.time).collect::<Vec<_>>(),
        "open": bars.iter().map(|b| b.open).collect::<Vec<_>>(),
        "high": bars.iter().map(|b| b.high).collect::<Vec<_>>(),
        "low": bars.iter().map(|b| b.low).collect::<Vec<_>>(),
        "close": bars.iter().map(|b| b.close).collect::<Vec<_>>(),
        "volume": bars.iter().map(|b| b.volume).collect::<Vec<_>>(),
    })
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn worker(
    script: PathBuf,
    sdk_dir: PathBuf,
    jobs: Receiver<Job>,
    out: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let send = |e: Event| {
        if out.send(e).is_ok() {
            wake();
        }
    };
    let Some(python) = interpreter() else {
        send(Event::Error(
            "Python isn't installed (or isn't on the PATH). Install Python 3 to run Python scripts.".into(),
        ));
        return;
    };
    let runner = match install_sdk(&sdk_dir) {
        Ok(r) => r,
        Err(e) => {
            send(Event::Error(format!("Couldn't set up the Python SDK: {e}")));
            return;
        }
    };
    let too_long = || {
        Event::Error("The script ran for over 3 minutes, so it was stopped. Look for a loop that never ends.".into())
    };
    let mut proc: Option<Process> = None;
    let mut stamp = modified(&script);
    let mut last: Option<Job> = None;
    let mut described = false;
    // A job that came in while another ran.
    let mut pending: Option<Job> = None;
    // Ran too long: loading the script, or running it with these inputs.
    // Not tried again until the file changes (or, for a run, the inputs),
    // or every new tick would start another long wait.
    let mut hung_load = false;
    let mut hung_inputs: Option<serde_json::Value> = None;
    // A script that doesn't load is tried again by itself (what it imports
    // may be installed meanwhile), ever less often, and says so only when
    // the reason is a new one.
    let mut broken: Option<(String, Instant, Duration)> = None;
    loop {
        // The newest job wins; check the file every second meanwhile.
        let job = match pending.take() {
            Some(j) => Some(j),
            None => match jobs.recv_timeout(Duration::from_secs(1)) {
                Ok(j) => Some(j),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
            },
        };
        let job = job.map(|mut j| {
            while let Ok(newer) = jobs.try_recv() {
                j = newer;
            }
            j
        });
        let now = modified(&script);
        let reloaded = now != stamp;
        if reloaded {
            stamp = now;
            described = false;
            hung_load = false;
            hung_inputs = None;
            broken = None;
        }
        // While waiting on Python: stop when the script is edited (it's
        // loaded again) or the runner is gone; keep only the newest job.
        let mut gone = false;
        let mut stop = |pending: &mut Option<Job>| {
            loop {
                match jobs.try_recv() {
                    Ok(j) => *pending = Some(j),
                    Err(crossbeam_channel::TryRecvError::Empty) => break,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        gone = true;
                        return true;
                    }
                }
            }
            modified(&script) != stamp
        };
        if hung_load {
            if job.is_some() {
                last = job;
            }
            continue;
        }
        if proc.is_none() {
            match Process::spawn(&python, &runner, &script) {
                Ok(p) => proc = Some(p),
                Err(e) => {
                    send(Event::Error(format!("Couldn't start Python: {e}")));
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            }
        }
        let p = proc.as_mut().expect("started");
        if !described && broken.as_ref().is_none_or(|(_, at, wait)| at.elapsed() >= *wait) {
            match p.ask(&serde_json::json!({"cmd": "describe"}), || stop(&mut pending)) {
                Ok(r) => {
                    let log = |text: String| {
                        if !text.is_empty() {
                            send(Event::Log(text));
                        }
                    };
                    if let (true, Some(m)) = (r.ok, r.meta) {
                        described = true;
                        broken = None;
                        log(r.log);
                        send(Event::Described(m));
                    } else {
                        let why = r.error.unwrap_or_else(|| "The script didn't load.".into());
                        let (told, wait) = match &broken {
                            Some((e, _, w)) => (*e == why, (*w * 2).min(RETRY_MOST)),
                            None => (false, RETRY_FIRST),
                        };
                        if !told {
                            log(r.log);
                            send(Event::Error(why.clone()));
                        }
                        broken = Some((why, Instant::now(), wait));
                    }
                }
                Err(e) => {
                    match e {
                        NoReply::Failed(e) => send(Event::Error(format!("Python stopped: {e}"))),
                        NoReply::TooLong => {
                            send(too_long());
                            hung_load = true;
                        }
                        NoReply::Stopped if gone => return,
                        NoReply::Stopped => {}
                    }
                    proc = None;
                    if job.is_some() {
                        last = job;
                    }
                    continue;
                }
            }
        }
        let job = match (job, reloaded) {
            (Some(j), _) => Some(j),
            // An edit re-runs the last request.
            (None, true) => last.take(),
            _ => None,
        };
        let Some(job) = job else { continue };
        if hung_inputs.as_ref() == Some(&job.inputs) {
            last = Some(job);
            continue;
        }
        let req = serde_json::json!({"cmd": "run", "inputs": job.inputs, "bars": bars_json(&job.bars, &job.extra)});
        match p.ask(&req, || stop(&mut pending)) {
            Ok(r) => {
                if !r.log.is_empty() {
                    send(Event::Log(r.log));
                }
                match (r.ok, r.meta, r.out) {
                    (true, Some(meta), Some(out)) => send(Event::Output {
                        seq: job.seq,
                        meta,
                        out,
                        bars: job.bars.len(),
                    }),
                    _ => send(Event::Error(r.error.unwrap_or_else(|| "The script failed.".into()))),
                }
            }
            Err(e) => {
                match e {
                    NoReply::Failed(e) => send(Event::Error(format!("Python stopped: {e}"))),
                    NoReply::TooLong => {
                        send(too_long());
                        hung_inputs = Some(job.inputs.clone());
                    }
                    NoReply::Stopped if gone => return,
                    // Edited: the next pass loads it again and re-runs this.
                    NoReply::Stopped => {}
                }
                proc = None;
            }
        }
        last = Some(job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(n: usize) -> Arc<Vec<Bar>> {
        Arc::new(
            (0..n)
                .map(|i| {
                    let c = 100.0 + (i as f64 * 0.2).sin() * 5.0;
                    Bar {
                        time: i as i64 * 60_000,
                        open: c,
                        high: c + 1.0,
                        low: c - 1.0,
                        close: c,
                        quote_volume: None,
                        volume: 10.0,
                    }
                })
                .collect(),
        )
    }

    fn wait(r: &Runner, f: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            for e in r.poll() {
                if let Event::Error(m) = &e {
                    panic!("script error: {m}");
                }
                if f(&e) {
                    return e;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out");
    }

    #[test]
    fn runs_an_indicator_and_reloads_on_save() {
        if interpreter().is_none() {
            eprintln!("no Python here; skipping");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("sma.py");
        std::fs::write(
            &script,
            "from opentern import *\nindicator('Two SMAs', overlay=True)\nn = input.int(5, 'Length')\n\
             def compute(bars):\n    print('hi')\n    plot(ta.sma(bars.close, n), 'SMA')\n    hline(100, 'Mid')\n",
        )
        .unwrap();
        let mut r = Runner::start(script.clone(), dir.path().join("sdk"), Arc::new(|| {}));
        let b = bars(50);
        r.run(b.clone(), serde_json::json!({"length": 3}), Vec::new());
        let Event::Output { meta, out, .. } = wait(&r, |e| matches!(e, Event::Output { .. })) else {
            unreachable!()
        };
        assert_eq!(meta.name, "Two SMAs");
        assert!(meta.overlay);
        assert_eq!(meta.inputs[0].id, "length");
        assert_eq!(out.plots[0].values.len(), 50);
        assert!(out.plots[0].values[1].is_none());
        let want = (b[0].close + b[1].close + b[2].close) / 3.0;
        assert!(
            (out.plots[0].values[2].unwrap() - want).abs() < 1e-9,
            "input 3 was used"
        );
        assert_eq!(out.hlines[0].value, 100.0);
        // An edit re-runs the last request on its own.
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(
            &script,
            "from opentern import *\nindicator('Renamed')\ndef compute(bars):\n    plot(bars.close, 'C')\n",
        )
        .unwrap();
        let Event::Output { meta, .. } = wait(
            &r,
            |e| matches!(e, Event::Output { meta, .. } if meta.name == "Renamed"),
        ) else {
            unreachable!()
        };
        assert!(!meta.overlay);
    }

    /// A script that doesn't load says so once, not every second, and
    /// starts by itself once what it needs is there.
    #[test]
    fn a_script_that_doesnt_load_says_so_once() {
        if interpreter().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (script, flag) = (dir.path().join("late.py"), dir.path().join("there"));
        let need = serde_json::to_string(&flag.to_string_lossy()).unwrap();
        std::fs::write(
            &script,
            format!("from opentern import *\nopen({need}).close()\nindicator('Late')\ndef compute(bars):\n    pass\n"),
        )
        .unwrap();
        let r = Runner::start(script, dir.path().join("sdk"), Arc::new(|| {}));
        std::thread::sleep(Duration::from_millis(4500));
        let said = r.poll();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(matches!(&said[0], Event::Error(e) if e.contains("there")), "{said:?}");
        std::fs::write(&flag, "").unwrap();
        wait(&r, |e| matches!(e, Event::Described(m) if m.name == "Late"));
    }

    #[test]
    fn reports_errors_and_strategy_orders() {
        if interpreter().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.py");
        std::fs::write(&bad, "from opentern import *\ndef compute(bars):\n    1/0\n").unwrap();
        let mut r = Runner::start(bad, dir.path().join("sdk"), Arc::new(|| {}));
        r.run(bars(10), serde_json::json!({}), Vec::new());
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut msg = None;
        while Instant::now() < deadline && msg.is_none() {
            for e in r.poll() {
                if let Event::Error(m) = e {
                    msg = Some(m);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(msg.unwrap().contains("ZeroDivisionError"));

        let st = dir.path().join("st.py");
        std::fs::write(
            &st,
            "from opentern import *\nstrategy('X', initial_capital=1000)\n\
             def compute(bars):\n    up = ta.crossover(bars.close, ta.sma(bars.close, 3))\n    strategy.entry('L', strategy.long, when=up)\n",
        )
        .unwrap();
        let mut r = Runner::start(st, dir.path().join("sdk"), Arc::new(|| {}));
        r.run(bars(60), serde_json::json!({}), Vec::new());
        let Event::Output { meta, out, .. } = wait(&r, |e| matches!(e, Event::Output { .. })) else {
            unreachable!()
        };
        assert_eq!(meta.kind, "strategy");
        assert_eq!(meta.props["initial_capital"], 1000.0);
        assert!(!out.intents.is_empty());
        assert_eq!(out.intents[0]["type"], "entry");
    }

    /// Runs a script once on `n` bars.
    fn output(body: &str, n: usize) -> Result<(Meta, Output), String> {
        let dir = tempfile::tempdir().unwrap();
        let st = dir.path().join("s.py");
        std::fs::write(&st, format!("from opentern import *\n{body}")).unwrap();
        let mut r = Runner::start(st, dir.path().join("sdk"), Arc::new(|| {}));
        r.run(bars(n), serde_json::json!({}), Vec::new());
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            for e in r.poll() {
                match e {
                    Event::Output { meta, out, .. } => return Ok((meta, out)),
                    Event::Error(e) => return Err(e),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out");
    }

    #[test]
    fn infinities_and_missing_numbers_are_no_value() {
        if interpreter().is_none() {
            return;
        }
        let (_, o) = output(
            "indicator('T')\ndef compute(bars):\n    n = len(bars)\n    plot([float('inf')] + [1.0] * (n - 1))\n    plot([float('-inf'), None, nan] + [2.0] * (n - 3))\n    hline(float('nan'))\n    hline(5)\n",
            5,
        )
        .expect("runs");
        assert_eq!(o.plots[0].values, [None, Some(1.0), Some(1.0), Some(1.0), Some(1.0)]);
        assert_eq!(o.plots[1].values[..4], [None, None, None, Some(2.0)]);
        assert_eq!(o.hlines.iter().map(|h| h.value).collect::<Vec<_>>(), [5.0]);
    }

    #[test]
    fn orders_take_series_and_refuse_nonsense() {
        if interpreter().is_none() {
            return;
        }
        let (_, o) = output(
            "strategy('T')\ndef compute(bars):\n    n = len(bars)\n    strategy.entry('L', strategy.long, qty=[float(i) for i in range(n)], limit=nan)\n    strategy.entry('S', False, when=[True] * (n + 3), qty=2)\n    strategy.exit('X', 'L', profit=[10.0] * n, loss=nan)\n",
            4,
        )
        .expect("runs");
        let of = |k: &str| o.intents.iter().filter(|i| i["id"] == k).collect::<Vec<_>>();
        assert_eq!(
            of("L").iter().map(|i| i["qty"].as_f64()).collect::<Vec<_>>(),
            [Some(0.0), Some(1.0), Some(2.0), Some(3.0)]
        );
        assert!(of("L")[0]["limit"].is_null());
        assert_eq!(of("S").len(), 4, "no more bars than the chart has");
        assert_eq!(of("S")[0]["long"], false);
        assert_eq!(
            (of("X")[1]["profit"].as_f64(), of("X")[1]["loss"].is_null()),
            (Some(10.0), true)
        );
        let (_, o) = output("strategy('T')\ndef compute(bars):\n    strategy.entry('L', True)\n", 2).expect("runs");
        assert_eq!(o.intents[0]["long"], true);
        let e = output(
            "strategy('T')\ndef compute(bars):\n    strategy.entry('L', 'lnog')\n",
            2,
        )
        .unwrap_err();
        assert!(e.contains("direction"), "{e}");
    }

    #[test]
    fn lengths_must_be_positive() {
        if interpreter().is_none() {
            return;
        }
        for f in [
            "sma(bars.close, 0)",
            "ema(bars.close, 0)",
            "highest(bars.high, -1)",
            "rsi(bars.close, 0)",
            "change(bars.close, 0)",
        ] {
            let e = output(&format!("indicator('T')\ndef compute(bars):\n    plot(ta.{f})\n"), 5);
            assert!(e.as_ref().is_err_and(|e| e.contains("at least 1")), "{f}: {e:?}");
        }
    }

    #[test]
    fn output_from_other_programs_stays_out_of_the_replies() {
        if interpreter().is_none() {
            return;
        }
        let (_, o) = output(
            "import os, subprocess, sys\nindicator('T')\ndef compute(bars):\n    os.write(1, b'noise\\n')\n    subprocess.run([sys.executable, '-c', 'print(1)'])\n    plot(bars.close)\n",
            3,
        )
        .expect("runs");
        assert_eq!(o.plots[0].values.len(), 3);
    }

    /// A program the script starts gets no input, not the app's pipe: it
    /// would wait on it (or take a request), and on Windows even starting
    /// it waited while the runner was reading the pipe.
    #[test]
    fn programs_the_script_starts_get_no_input() {
        if interpreter().is_none() {
            return;
        }
        let (_, o) = output(
            "import subprocess, sys\nindicator('T')\ndef compute(bars):\n    subprocess.run([sys.executable, '-c', 'import sys; sys.stdin.read()'])\n    plot(bars.close)\n",
            3,
        )
        .expect("runs");
        assert_eq!(o.plots[0].values.len(), 3);
    }

    #[test]
    fn bars_without_a_volume() {
        if interpreter().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let st = dir.path().join("s.py");
        std::fs::write(&st, "from opentern import *\nindicator('T')\ndef compute(bars):\n    plot([v * 2 for v in bars.volume])\n    plot(bars.hl2)\n").unwrap();
        let mut r = Runner::start(st, dir.path().join("sdk"), Arc::new(|| {}));
        let mut b = bars(3).to_vec();
        b[1].volume = f64::NAN;
        r.run(Arc::new(b), serde_json::json!({}), Vec::new());
        let Event::Output { out, .. } = wait(&r, |e| matches!(e, Event::Output { .. } | Event::Error(_))) else {
            panic!("an error")
        };
        assert!(out.plots[0].values[1].is_none() && out.plots[0].values[2].is_some());
    }

    /// The first error within `secs`, and how long it took.
    fn error_within(r: &Runner, secs: u64) -> Option<(String, Duration)> {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(secs) {
            for e in r.poll() {
                if let Event::Error(m) = e {
                    return Some((m, t.elapsed()));
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    #[test]
    fn an_endless_loop_is_stopped_and_an_edit_runs_it_again() {
        if interpreter().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("spin.py");
        std::fs::write(
            &script,
            "from opentern import *\nindicator('Spin')\ndef compute(bars):\n    while True:\n        pass\n",
        )
        .unwrap();
        let mut r = Runner::start(script.clone(), dir.path().join("sdk"), Arc::new(|| {}));
        r.run(bars(10), serde_json::json!({}), Vec::new());
        let (m, took) = error_within(&r, 30).expect("stopped");
        assert!(m.contains("never ends"), "{m}");
        assert!(took >= PATIENCE, "{took:?}");
        // The same run again (a new tick) isn't tried until something changes.
        r.run(bars(11), serde_json::json!({}), Vec::new());
        assert!(error_within(&r, 2).is_none());
        std::fs::write(
            &script,
            "from opentern import *\nindicator('Fixed')\ndef compute(bars):\n    plot(bars.close)\n",
        )
        .unwrap();
        let Event::Output { meta, bars: n, .. } = wait(&r, |e| matches!(e, Event::Output { .. })) else {
            unreachable!()
        };
        assert_eq!((meta.name.as_str(), n), ("Fixed", 11));
    }

    #[test]
    fn an_edit_unsticks_a_script_that_never_loads() {
        if interpreter().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("spin.py");
        // Loops when loading, before it's even described.
        std::fs::write(
            &script,
            "from opentern import *\nindicator('Spin')\nwhile True:\n    pass\n",
        )
        .unwrap();
        let mut r = Runner::start(script.clone(), dir.path().join("sdk"), Arc::new(|| {}));
        r.run(bars(10), serde_json::json!({}), Vec::new());
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(
            &script,
            "from opentern import *\nindicator('Fixed')\ndef compute(bars):\n    plot(bars.close)\n",
        )
        .unwrap();
        let t = Instant::now();
        wait(&r, |e| matches!(e, Event::Output { meta, .. } if meta.name == "Fixed"));
        assert!(t.elapsed() < PATIENCE, "{:?}", t.elapsed());
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_script_ends_its_python() {
        if interpreter().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("spin.py");
        let pid = dir.path().join("pid");
        std::fs::write(
            &script,
            format!(
                "import os\nfrom opentern import *\nindicator('Spin')\ndef compute(bars):\n    open({:?}, 'w').write(str(os.getpid()))\n    while True:\n        pass\n",
                pid.display().to_string()
            ),
        )
        .unwrap();
        let mut r = Runner::start(script, dir.path().join("sdk"), Arc::new(|| {}));
        r.run(bars(10), serde_json::json!({}), Vec::new());
        let t = Instant::now();
        let id = loop {
            if let Some(id) = std::fs::read_to_string(&pid).ok().filter(|s| !s.is_empty()) {
                break id;
            }
            assert!(t.elapsed() < Duration::from_secs(20), "never ran");
            std::thread::sleep(Duration::from_millis(20));
        };
        let alive = || {
            Command::new("kill")
                .args(["-0", &id])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        assert!(alive());
        drop(r);
        let t = Instant::now();
        while alive() {
            assert!(t.elapsed() < Duration::from_secs(2), "still running");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn python_quits_when_the_app_goes_away() {
        let Some(python) = interpreter() else { return };
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("spin.py");
        std::fs::write(
            &script,
            "from opentern import *\nindicator('Spin')\ndef compute(bars):\n    while True:\n        pass\n",
        )
        .unwrap();
        let runner = install_sdk(&dir.path().join("sdk")).unwrap();
        // Spawned by hand and never killed: as when the app quits mid-run.
        let mut child = hidden(Command::new(python))
            .arg("-u")
            .arg(runner)
            .arg(&script)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let req = serde_json::json!({"cmd": "run", "inputs": {}, "bars": bars_json(&bars(10), &Vec::new())});
        writeln!(stdin, "{req}").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(child.try_wait().unwrap().is_none(), "running");
        drop(stdin);
        let t = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if t.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                panic!("still running");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
