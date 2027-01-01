//! Past versions of the files in the Editor's folder: what each file held
//! before it was replaced, whoever replaced it. Beside them it keeps a copy
//! of every file as it is *now*, since a program that writes a file (an
//! agent's shell command) doesn't say so first: when the file is seen to have
//! changed, that copy becomes the past version.
//!
//! In a database of its own (`versions.db` in the workspace), so the files
//! folder stays as it is and exports, which read the workspace's database,
//! don't carry it. A file is its folder and its exact name in it.

use crate::{Error, Result};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;

/// The database's name in the workspace.
pub const FILE: &str = "versions.db";
/// The newest layout of it this Opentern knows.
const SCHEMA: i64 = 1;

const MINUTE: i64 = 60_000;
/// Autosaves are one version until none came for this long...
const PAUSE: i64 = 5 * MINUTE;
/// ...and so is what another program writes over and over...
const PAUSE_OTHER: i64 = MINUTE;
/// ...but never for longer than this.
const LONGEST: i64 = 30 * MINUTE;
/// How long a deleted file's versions stay.
const GONE: i64 = 30 * 24 * 60 * MINUTE;

/// How much is kept, in bytes as stored but for `raw`.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Past versions of a file.
    pub count: i64,
    /// A file longer than this isn't kept at all.
    pub raw: u64,
    /// A file's past versions together (the newest one stays anyway).
    pub file: i64,
    /// All past versions together: the oldest go first.
    pub past: i64,
    /// The copies of the files as they are now: the biggest go first.
    pub now: i64,
}

impl Default for Limits {
    fn default() -> Limits {
        const MB: i64 = 1 << 20;
        Limits {
            count: 10,
            raw: 64 << 20,
            file: 32 * MB,
            past: 128 * MB,
            now: 128 * MB,
        }
    }
}

/// Who replaced a file's contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// Another program, or an agent's command: nobody said.
    Other,
    /// The user's save.
    User,
    /// The file saved itself.
    Auto,
    /// An agent, for certain.
    Agent,
}

impl By {
    fn code(self) -> i64 {
        match self {
            By::Other => 0,
            By::User => 1,
            By::Auto => 2,
            By::Agent => 3,
        }
    }
}

/// When a file was written (nanoseconds since 1970) and how long it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub at: i64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub id: i64,
    /// When these contents were written (ms).
    pub at: i64,
    /// An agent replaced them.
    pub agent: bool,
}

pub struct Versions {
    conn: Connection,
    pub limits: Limits,
}

/// A file's row.
struct Row {
    id: i64,
    /// The stretch of writing it's in: who writes, since when, last when.
    kind: i64,
    began: i64,
    went: i64,
}

fn pack(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(bytes)?;
    Ok(z.finish()?)
}

impl Versions {
    /// Opens (or makes) the workspace's. A damaged one is put aside.
    pub fn open(dir: &Path) -> Result<Versions> {
        let path = dir.join(FILE);
        match Self::connect(&path) {
            Err(Error::Db(rusqlite::Error::SqliteFailure(e, _)))
                if matches!(
                    e.code,
                    rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
                ) =>
            {
                std::fs::rename(&path, dir.join("versions.damaged.db"))?;
                for tail in ["-wal", "-shm"] {
                    let _ = std::fs::remove_file(dir.join(format!("{FILE}{tail}")));
                }
                Self::connect(&path)
            }
            r => r,
        }
    }

    fn connect(path: &Path) -> Result<Versions> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // (Before the first table: freed pages can then be given back.)
        conn.execute_batch(
            "PRAGMA auto_vacuum = INCREMENTAL; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;
             PRAGMA journal_size_limit = 4194304;",
        )?;
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v > SCHEMA {
            return Err(Error::Msg("versions.db was made by a newer Opentern".into()));
        }
        conn.execute_batch(&format!(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS files (
                 id INTEGER PRIMARY KEY,
                 folder TEXT NOT NULL,
                 name TEXT NOT NULL,
                 at INTEGER NOT NULL DEFAULT 0,
                 size INTEGER NOT NULL DEFAULT -1,
                 gone INTEGER,
                 kind INTEGER NOT NULL DEFAULT 0,
                 began INTEGER NOT NULL DEFAULT 0,
                 went INTEGER NOT NULL DEFAULT 0,
                 UNIQUE (folder, name)
             );
             CREATE TABLE IF NOT EXISTS versions (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 file INTEGER NOT NULL,
                 now INTEGER NOT NULL,
                 at INTEGER NOT NULL,
                 until INTEGER NOT NULL DEFAULT 0,
                 by INTEGER NOT NULL DEFAULT 0,
                 stored INTEGER NOT NULL,
                 empty INTEGER NOT NULL,
                 hash BLOB NOT NULL,
                 data BLOB NOT NULL
             );
             CREATE INDEX IF NOT EXISTS versions_file ON versions (file, now, id);
             CREATE INDEX IF NOT EXISTS versions_size ON versions (now, until, stored);
             PRAGMA user_version = {SCHEMA};
             COMMIT;"
        ))?;
        Ok(Versions {
            conn,
            limits: Limits::default(),
        })
    }

    /// The files known in `folder` as they were last seen, but deleted ones.
    pub fn known(&self, folder: &str) -> Result<HashMap<String, Stat>> {
        let mut q = self
            .conn
            .prepare_cached("SELECT name, at, size FROM files WHERE folder = ? AND gone IS NULL")?;
        let rows = q.query_map([folder], |r| Ok((r.get(0)?, stat(r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn seen(&self, folder: &str, name: &str) -> Result<Option<Stat>> {
        let sql = "SELECT at, size FROM files WHERE folder = ? AND name = ? AND gone IS NULL";
        let mut q = self.conn.prepare_cached(sql)?;
        Ok(q.query_row([folder, name], |r| Ok(stat(r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    /// Whether the copy of the file as it is now is of what was written `at`.
    pub fn holds(&self, folder: &str, name: &str, at: i64) -> Result<bool> {
        let sql = "SELECT 1 FROM files f JOIN versions v ON v.file = f.id AND v.now = 1
                   WHERE f.folder = ? AND f.name = ? AND f.at = ? AND f.gone IS NULL";
        let mut q = self.conn.prepare_cached(sql)?;
        Ok(q.exists(params![folder, name, at])?)
    }

    /// A file holds `bytes` now (`None`: too much to keep), written `by`. What
    /// it held before becomes a version, unless it's in the middle of a
    /// stretch of writing. Whether anything changed.
    pub fn changed(
        &mut self,
        folder: &str,
        name: &str,
        bytes: Option<&[u8]>,
        stat: Stat,
        by: By,
        ms: i64,
    ) -> Result<bool> {
        let lim = self.limits;
        let bytes = bytes.filter(|b| b.len() as u64 <= lim.raw);
        // (The slow part, before anything is locked.)
        let new = match bytes {
            Some(b) => Some((Sha256::digest(b).to_vec(), pack(b)?, b.is_empty())),
            None => None,
        };
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO files (folder, name) VALUES (?, ?)",
            [folder, name],
        )?;
        let row = tx.query_row(
            "SELECT id, kind, began, went FROM files WHERE folder = ? AND name = ?",
            [folder, name],
            |r| {
                Ok(Row {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    began: r.get(2)?,
                    went: r.get(3)?,
                })
            },
        )?;
        let f = row.id;
        tx.execute(
            "UPDATE files SET at = ?, size = ?, gone = NULL WHERE id = ?",
            params![stat.at, stat.size as i64, f],
        )?;
        let was = now_of(&tx, f)?;
        let same = matches!((&was, &new), (Some((_, h)), Some((n, ..))) if h == n);
        let runs = matches!(by, By::Auto | By::Other);
        let came_back = was.is_none();
        if same {
            // A save of the user's is a point to come back to.
            if !runs {
                tx.execute("UPDATE files SET kind = -1 WHERE id = ?", [f])?;
            }
            tx.commit()?;
            return Ok(false);
        }
        if let Some((id, _)) = was {
            let pause = if by == By::Auto { PAUSE } else { PAUSE_OTHER };
            let joins = runs
                && row.kind == by.code()
                && (0..pause).contains(&(ms - row.went))
                && (0..LONGEST).contains(&(ms - row.began));
            if joins {
                tx.execute("DELETE FROM versions WHERE id = ?", [id])?;
            } else {
                to_past(&tx, f, id, by, ms)?;
            }
            let (kind, began) = match (runs, joins) {
                (false, _) => (-1, ms),
                (true, true) => (by.code(), row.began),
                (true, false) => (by.code(), ms),
            };
            tx.execute(
                "UPDATE files SET kind = ?, began = ?, went = ? WHERE id = ?",
                params![kind, began, ms, f],
            )?;
        } else if !runs {
            tx.execute("UPDATE files SET kind = -1 WHERE id = ?", [f])?;
        }
        if let Some((hash, data, empty)) = new {
            // A file that came back as it was: that version is it.
            let back = match newest(&tx, f)? {
                Some((id, h)) if came_back && h == hash => Some(id),
                _ => None,
            };
            match back {
                Some(id) => {
                    tx.execute("UPDATE versions SET now = 1, by = 0, until = 0 WHERE id = ?", [id])?;
                }
                None => {
                    tx.execute(
                        "INSERT INTO versions (file, now, at, stored, empty, hash, data) VALUES (?, 1, ?, ?, ?, ?, ?)",
                        params![f, stat.at / 1_000_000, data.len() as i64, empty, hash, data],
                    )?;
                }
            }
        }
        trim(&tx, f, &lim)?;
        trim_all(&tx, &lim)?;
        tx.commit()?;
        self.give_back();
        Ok(true)
    }

    /// The file is deleted: what it held is a version for a while.
    pub fn gone(&mut self, folder: &str, name: &str, ms: i64) -> Result<bool> {
        let lim = self.limits;
        let tx = self.conn.transaction()?;
        let sql = "SELECT id FROM files WHERE folder = ? AND name = ? AND gone IS NULL";
        let Some(f): Option<i64> = tx.query_row(sql, [folder, name], |r| r.get(0)).optional()? else {
            return Ok(false);
        };
        if let Some((id, _)) = now_of(&tx, f)? {
            to_past(&tx, f, id, By::Other, ms)?;
        }
        tx.execute("UPDATE files SET gone = ?, kind = -1 WHERE id = ?", [ms, f])?;
        trim(&tx, f, &lim)?;
        trim_all(&tx, &lim)?;
        tx.commit()?;
        Ok(true)
    }

    /// A file or a folder was renamed or moved in `folder`: its versions go
    /// along. A deleted file's under the new name fill what room is left.
    pub fn moved(&mut self, folder: &str, from: &str, to: &str, ms: i64) -> Result<bool> {
        let lim = self.limits;
        let tx = self.conn.transaction()?;
        let all: Vec<(i64, String)> = {
            let mut q = tx.prepare("SELECT id, name FROM files WHERE folder = ?")?;
            let rows = q.query_map([folder], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut any = false;
        for (f, name) in &all {
            let dest = match name.strip_prefix(from) {
                Some("") => to.to_string(),
                Some(rest) if rest.starts_with('/') => format!("{to}{rest}"),
                _ => continue,
            };
            if dest == *name {
                continue;
            }
            any = true;
            // What the file holds (or held, when it was seen to be gone).
            let now = now_of(&tx, *f)?;
            let unseen = now.is_none();
            let holds = now.or(newest(&tx, *f)?).map(|(_, h)| h);
            if let Some((old, _)) = all.iter().find(|(_, n)| *n == dest) {
                match now_of(&tx, *old)? {
                    // It's this file, seen under its new name already.
                    Some((id, h)) if Some(&h) == holds.as_ref() => {
                        tx.execute("DELETE FROM versions WHERE id = ?", [id])?;
                    }
                    Some((id, _)) => to_past(&tx, *old, id, By::Other, ms)?,
                    None => {}
                }
                let own: i64 = tx.query_row("SELECT count(*) FROM versions WHERE file = ? AND now = 0", [f], |r| {
                    r.get(0)
                })?;
                // (Its own come first; these fill what's left.)
                tx.execute(
                    "DELETE FROM versions WHERE file = ?1 AND id NOT IN
                     (SELECT id FROM versions WHERE file = ?1 ORDER BY until DESC, id DESC LIMIT ?2)",
                    [*old, (lim.count - own).max(0)],
                )?;
                tx.execute("UPDATE versions SET file = ? WHERE file = ?", [f, old])?;
                tx.execute("DELETE FROM files WHERE id = ?", [old])?;
            }
            tx.execute("UPDATE files SET name = ?, gone = NULL WHERE id = ?", params![dest, f])?;
            if unseen {
                // Seen to be gone under its old name: it's read again.
                tx.execute("UPDATE files SET at = 0, size = -1 WHERE id = ?", [f])?;
            }
        }
        tx.commit()?;
        Ok(any)
    }

    /// An agent said it wrote the file: what was replaced since `ms` and
    /// nobody owned up to was its doing.
    pub fn agent_wrote(&mut self, folder: &str, name: &str, ms: i64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE versions SET by = ? WHERE now = 0 AND by = 0 AND until >= ?
             AND file = (SELECT id FROM files WHERE folder = ? AND name = ?)",
            params![By::Agent.code(), ms, folder, name],
        )?;
        Ok(n > 0)
    }

    /// What other programs write from here on is a new stretch (an agent's
    /// next step).
    pub fn new_stretch(&mut self, folder: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET kind = -1 WHERE folder = ? AND kind = ?",
            params![folder, By::Other.code()],
        )?;
        Ok(())
    }

    /// The files of `folder` with past versions.
    pub fn names(&self, folder: &str) -> Result<HashSet<String>> {
        let mut q = self.conn.prepare_cached(
            "SELECT name FROM files f WHERE folder = ? AND EXISTS
             (SELECT 1 FROM versions v WHERE v.file = f.id AND v.now = 0)",
        )?;
        let rows = q.query_map([folder], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A file's past versions, the newest first.
    pub fn list(&self, folder: &str, name: &str) -> Result<Vec<Version>> {
        let mut q = self.conn.prepare_cached(
            "SELECT v.id, v.at, v.by FROM versions v JOIN files f ON f.id = v.file
             WHERE f.folder = ? AND f.name = ? AND v.now = 0 ORDER BY v.until DESC, v.id DESC",
        )?;
        let rows = q.query_map([folder, name], |r| {
            Ok(Version {
                id: r.get(0)?,
                at: r.get(1)?,
                agent: r.get::<_, i64>(2)? == By::Agent.code(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What a version held, to the byte.
    pub fn read(&self, id: i64) -> Result<Vec<u8>> {
        let sql = "SELECT data, hash FROM versions WHERE id = ?";
        let (data, hash): (Vec<u8>, Vec<u8>) = self.conn.query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut out = Vec::new();
        ZlibDecoder::new(data.as_slice())
            .take(self.limits.raw + 1)
            .read_to_end(&mut out)?;
        if Sha256::digest(&out).as_slice() != hash {
            return Err(Error::Msg("this version is damaged".into()));
        }
        Ok(out)
    }

    /// Lets go of files deleted long ago.
    pub fn tidy(&mut self, ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let old = "SELECT id FROM files WHERE gone < ?";
        tx.execute(&format!("DELETE FROM versions WHERE file IN ({old})"), [ms - GONE])?;
        tx.execute("DELETE FROM files WHERE gone < ?", [ms - GONE])?;
        tx.commit()?;
        self.give_back();
        Ok(())
    }

    /// The room let go of goes back to the disk.
    fn give_back(&self) {
        if let Ok(mut q) = self.conn.prepare("PRAGMA incremental_vacuum")
            && let Ok(mut rows) = q.query([])
        {
            while matches!(rows.next(), Ok(Some(_))) {}
        }
    }
}

fn stat(at: i64, size: i64) -> Stat {
    Stat {
        at,
        size: u64::try_from(size).unwrap_or(u64::MAX),
    }
}

/// The copy of a file as it is now, and its fingerprint.
fn now_of(tx: &Transaction, file: i64) -> Result<Option<(i64, Vec<u8>)>> {
    let sql = "SELECT id, hash FROM versions WHERE file = ? AND now = 1";
    let mut q = tx.prepare_cached(sql)?;
    Ok(q.query_row([file], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// The newest past version.
fn newest(tx: &Transaction, file: i64) -> Result<Option<(i64, Vec<u8>)>> {
    let sql = "SELECT id, hash FROM versions WHERE file = ? AND now = 0 ORDER BY until DESC, id DESC LIMIT 1";
    let mut q = tx.prepare_cached(sql)?;
    Ok(q.query_row([file], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// The copy `id` was replaced: it's a past version. Nothing in it is none,
/// and the same as the last one is that one.
fn to_past(tx: &Transaction, file: i64, id: i64, by: By, ms: i64) -> Result<()> {
    let sql = "SELECT hash, empty FROM versions WHERE id = ?";
    let (hash, empty): (Vec<u8>, bool) = tx.query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let keep = match newest(tx, file)? {
        _ if empty => None,
        Some((last, h)) if h == hash => Some(last),
        _ => Some(id),
    };
    if keep != Some(id) {
        tx.execute("DELETE FROM versions WHERE id = ?", [id])?;
    }
    if let Some(k) = keep {
        tx.execute(
            "UPDATE versions SET now = 0, by = ?, until = ? WHERE id = ?",
            params![by.code(), ms, k],
        )?;
    }
    Ok(())
}

/// Drops a file's versions past its limits, the oldest first.
fn trim(tx: &Transaction, file: i64, lim: &Limits) -> Result<()> {
    let all: Vec<(i64, i64)> = {
        let mut q = tx.prepare_cached(
            "SELECT id, stored FROM versions WHERE file = ? AND now = 0 ORDER BY until DESC, id DESC",
        )?;
        let rows = q.query_map([file], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut size = 0;
    for (k, (id, stored)) in all.iter().enumerate() {
        size += stored;
        if k > 0 && (k as i64 >= lim.count || size > lim.file) {
            tx.execute("DELETE FROM versions WHERE id = ?", [*id])?;
        }
    }
    Ok(())
}

/// Drops versions and copies past what's kept in all.
fn trim_all(tx: &Transaction, lim: &Limits) -> Result<()> {
    for (now, most, order) in [(0, lim.past, "until, id"), (1, lim.now, "stored DESC, id")] {
        let sql = "SELECT coalesce(sum(stored), 0) FROM versions WHERE now = ?";
        let mut over = tx.query_row(sql, [now], |r| r.get::<_, i64>(0))? - most;
        while over > 0 {
            let sql = format!("SELECT id, stored FROM versions WHERE now = ? ORDER BY {order} LIMIT 1");
            let (id, stored): (i64, i64) = tx.query_row(&sql, [now], |r| Ok((r.get(0)?, r.get(1)?)))?;
            tx.execute("DELETE FROM versions WHERE id = ?", [id])?;
            over -= stored;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = "/files";
    const HOUR: i64 = 60 * MINUTE;

    fn at(ms: i64, size: usize) -> Stat {
        Stat {
            at: ms * 1_000_000,
            size: size as u64,
        }
    }

    struct Test {
        v: Versions,
        ms: i64,
        _dir: tempfile::TempDir,
    }

    impl Test {
        fn new() -> Test {
            let dir = tempfile::tempdir().unwrap();
            Test {
                v: Versions::open(dir.path()).unwrap(),
                ms: 1_000 * HOUR,
                _dir: dir,
            }
        }

        /// `name` is written after `wait` ms.
        fn put(&mut self, name: &str, text: impl AsRef<[u8]>, by: By, wait: i64) {
            self.ms += wait;
            let b = text.as_ref();
            self.v
                .changed(DIR, name, Some(b), at(self.ms, b.len()), by, self.ms)
                .unwrap();
        }

        fn past(&self, name: &str) -> Vec<String> {
            let list = self.v.list(DIR, name).unwrap();
            let text = |v: &Version| String::from_utf8_lossy(&self.v.read(v.id).unwrap()).into_owned();
            list.iter().map(text).collect()
        }
    }

    #[test]
    fn ten_versions_and_no_more_the_newest_first() {
        let mut t = Test::new();
        for k in 0..14 {
            t.put("a.pine", format!("v{k}"), By::User, 10);
        }
        let want: Vec<String> = (3..13).rev().map(|k| format!("v{k}")).collect();
        assert_eq!(t.past("a.pine"), want);
        // When each was written, not when it went.
        assert_eq!(t.v.list(DIR, "a.pine").unwrap()[0].at, t.ms - 10);
        // The same again isn't another, nor is nothing at all.
        t.put("a.pine", "v13", By::User, 10);
        assert_eq!(t.past("a.pine"), want);
        t.put("b.pine", "", By::User, 10);
        t.put("b.pine", "x", By::User, 10);
        assert!(t.past("b.pine").is_empty());
        assert_eq!(t.v.names(DIR).unwrap(), HashSet::from(["a.pine".to_string()]));
    }

    #[test]
    fn any_bytes_come_back_as_they_were() {
        let mut t = Test::new();
        let odd: Vec<u8> = (0..=255).chain(*b"\r\n\n\r\xFF\xFE\0").collect();
        t.put("p.png", &odd, By::Other, 0);
        t.put("p.png", "x", By::Agent, 10);
        let v = &t.v.list(DIR, "p.png").unwrap()[0];
        assert!(v.agent);
        assert_eq!(t.v.read(v.id).unwrap(), odd);
    }

    #[test]
    fn a_stretch_of_autosaves_is_one_version() {
        let mut t = Test::new();
        t.put("a", "start", By::User, 0);
        for k in 0..40 {
            t.put("a", format!("typing {k}"), By::Auto, 20_000);
        }
        assert_eq!(t.past("a"), ["start"], "13 minutes of it");
        // A long pause, or a save by hand (of the same text too), ends it.
        t.put("a", "later", By::Auto, 6 * MINUTE);
        assert_eq!(t.past("a"), ["typing 39", "start"]);
        t.put("a", "later", By::User, 1_000);
        t.put("a", "on", By::Auto, 1_000);
        t.put("a", "on and on", By::Auto, 1_000);
        assert_eq!(t.past("a"), ["later", "typing 39", "start"]);
        // Somebody else's change in the middle is a point of its own.
        t.put("a", "theirs", By::Agent, 1_000);
        t.put("a", "mine", By::Auto, 1_000);
        assert_eq!(t.past("a")[..2], ["theirs", "on and on"]);
        // And it never goes on for more than half an hour.
        for k in 0..100 {
            t.put("a", format!("long {k}"), By::Auto, MINUTE);
        }
        assert_eq!(t.past("a").len(), 5 + 3);
    }

    #[test]
    fn another_programs_writes_are_one_until_an_agents_next_step() {
        let mut t = Test::new();
        t.put("log.csv", "0", By::Other, 0);
        for k in 1..30 {
            t.put("log.csv", format!("{k}"), By::Other, 1_000);
        }
        assert_eq!(t.past("log.csv"), ["0"]);
        t.v.new_stretch(DIR).unwrap();
        let since = t.ms + 1;
        t.put("log.csv", "agent", By::Other, 1_000);
        assert_eq!(t.past("log.csv"), ["29", "0"]);
        // It says so once it's done.
        t.v.agent_wrote(DIR, "log.csv", since).unwrap();
        let by: Vec<bool> = t.v.list(DIR, "log.csv").unwrap().iter().map(|v| v.agent).collect();
        assert_eq!(by, [true, false]);
    }

    #[test]
    fn versions_follow_a_rename_and_names_never_mix() {
        let mut t = Test::new();
        for name in ["Rsi.pine", "rsi.pine", "ideas/rsi.pine", "ideas2/rsi.pine", "a%b_.txt"] {
            t.put(name, format!("old {name}"), By::User, 1);
            t.put(name, format!("new {name}"), By::User, 1);
        }
        t.v.moved(DIR, "ideas", "done/ideas", t.ms).unwrap();
        assert_eq!(t.past("done/ideas/rsi.pine"), ["old ideas/rsi.pine"]);
        assert!(t.past("ideas/rsi.pine").is_empty());
        assert_eq!(t.past("ideas2/rsi.pine"), ["old ideas2/rsi.pine"]);
        // Only the case changes, with the other one there still.
        t.v.moved(DIR, "Rsi.pine", "RSI.pine", t.ms).unwrap();
        assert_eq!(t.past("RSI.pine"), ["old Rsi.pine"]);
        assert_eq!(t.past("rsi.pine"), ["old rsi.pine"]);
        // Saved on under its new name, the list goes on.
        t.put("RSI.pine", "newer", By::User, 1);
        assert_eq!(t.past("RSI.pine"), ["new Rsi.pine", "old Rsi.pine"]);
        // Another folder's file of the same name.
        t.v.changed("/other", "rsi.pine", Some(b"x"), at(1, 1), By::User, t.ms)
            .unwrap();
        assert!(t.v.list("/other", "rsi.pine").unwrap().is_empty());
    }

    #[test]
    fn a_deleted_files_versions_wait_for_its_name() {
        let mut t = Test::new();
        t.put("a", "one", By::User, 1);
        t.put("a", "two", By::User, 1);
        t.v.gone(DIR, "a", t.ms).unwrap();
        assert!(!t.v.known(DIR).unwrap().contains_key("a"));
        t.put("a", "new file", By::User, HOUR);
        assert_eq!(t.past("a"), ["two", "one"]);
        // One that comes back as it was isn't its own past.
        t.v.gone(DIR, "a", t.ms).unwrap();
        t.put("a", "new file", By::Other, 1);
        assert_eq!(t.past("a"), ["two", "one"]);
        // A renamed file keeps all of its own, and has the deleted one's too.
        t.v.gone(DIR, "a", t.ms).unwrap();
        for k in 0..10 {
            t.put("b", format!("b{k}"), By::User, 1);
        }
        t.v.moved(DIR, "b", "a", t.ms).unwrap();
        let has = t.past("a");
        assert_eq!((has.len(), has[0].as_str(), has[8].as_str()), (10, "b8", "b0"));
        // A month on they go.
        t.v.gone(DIR, "a", t.ms).unwrap();
        t.v.tidy(t.ms + GONE - HOUR).unwrap();
        assert_eq!(t.past("a").len(), 10);
        t.v.tidy(t.ms + GONE + HOUR).unwrap();
        assert!(t.past("a").is_empty());
    }

    /// The folder is looked over between the rename on disk and the word of
    /// it: the new name is a new file by then, the old one deleted, or both.
    #[test]
    fn a_rename_seen_before_it_is_told_is_one_file() {
        for (new_seen, old_gone) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut t = Test::new();
            t.put("a", "one", By::User, 1);
            t.put("a", "two", By::User, 1);
            // (A rename keeps the file's time.)
            let stat = at(t.ms, 3);
            let sync = |t: &mut Test| {
                if t.v.seen(DIR, "b").unwrap() != Some(stat) {
                    t.v.changed(DIR, "b", Some(b"two"), stat, By::Other, t.ms).unwrap();
                }
            };
            if new_seen {
                sync(&mut t);
            }
            if old_gone {
                t.v.gone(DIR, "a", t.ms).unwrap();
            }
            t.v.moved(DIR, "a", "b", t.ms).unwrap();
            sync(&mut t);
            let case = format!("{new_seen} {old_gone}");
            assert_eq!(t.past("b"), ["one"], "{case}");
            assert!(t.past("a").is_empty(), "{case}");
            // What it holds is kept when it's replaced.
            t.put("b", "three", By::Other, 1);
            assert_eq!(t.past("b"), ["two", "one"], "{case}");
        }
        // Another file had the name, and its deletion wasn't seen yet.
        let mut t = Test::new();
        t.put("b", "theirs", By::User, 1);
        t.put("a", "one", By::User, 1);
        t.put("a", "two", By::User, 1);
        t.v.moved(DIR, "a", "b", t.ms + 1).unwrap();
        assert_eq!(t.past("b"), ["theirs", "one"]);
    }

    /// Bytes that don't get smaller.
    fn noise(n: usize, seed: u8) -> Vec<u8> {
        let mut out = Vec::new();
        let mut h = Sha256::digest([seed]);
        while out.len() < n {
            out.extend_from_slice(&h);
            h = Sha256::digest(h);
        }
        out.truncate(n);
        out
    }

    #[test]
    fn big_files_stay_within_the_limits() {
        let mut t = Test::new();
        t.v.limits = Limits {
            count: 10,
            raw: 20_000,
            file: 25_000,
            past: 40_000,
            now: 30_000,
        };
        for k in 0..6 {
            t.put("a", noise(10_000, k), By::User, 1);
        }
        assert_eq!(t.past("a").len(), 2, "a file's own limit");
        for k in 6..12 {
            t.put("b", noise(10_000, k), By::User, 1);
        }
        // All together: the oldest went, whichever file's.
        assert_eq!((t.past("a").len(), t.past("b").len()), (1, 2));
        // One too long isn't kept, but what was there before it is.
        t.put("b", noise(30_000, 20), By::User, 1);
        t.put("b", "short", By::User, 1);
        let list = t.v.list(DIR, "b").unwrap();
        assert_eq!(t.v.read(list[0].id).unwrap(), noise(10_000, 11));
        // The copies of big files give way to small ones.
        for (k, n) in ["c", "d", "e"].iter().enumerate() {
            t.put(n, noise(14_000, 30 + k as u8), By::Other, 1);
        }
        t.put("small", "s1", By::Other, 1);
        t.put("small", "s2", By::User, 1);
        assert_eq!(t.past("small"), ["s1"]);
    }

    #[test]
    fn a_damaged_database_is_put_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), vec![7u8; 5_000]).unwrap();
        let v = Versions::open(dir.path()).unwrap();
        assert!(v.names(DIR).unwrap().is_empty());
        assert!(dir.path().join("versions.damaged.db").exists());
        drop(v);
        // A newer Opentern's is left alone.
        let c = Connection::open(dir.path().join(FILE)).unwrap();
        c.execute_batch("PRAGMA user_version = 99").unwrap();
        drop(c);
        assert!(Versions::open(dir.path()).is_err());
        assert!(dir.path().join(FILE).exists());
    }
}
