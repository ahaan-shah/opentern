use super::*;
use crate::dialogs::Modal;
use crate::drive::Driver;
use egui::{Event, Key, Modifiers, PointerButton};
use serde_json::json;

fn open(name: &str, files: &[(&str, &[u8])]) -> Driver {
    let mut d = Driver::new(name);
    let root = d.app.scripts_dir();
    std::fs::create_dir_all(&root).unwrap();
    for (f, text) in files {
        std::fs::write(root.join(f), text).unwrap();
    }
    for (f, _) in files.iter().rev() {
        d.app.open_in_editor(f);
    }
    d.app.layout.tab = Some(crate::shell::Tab::Editor);
    d.app.layout.panel_h = 420.0;
    // (The files are in by the time the list is answered.)
    d.app.past_look();
    for _ in 0..40 {
        d.frame(vec![]);
    }
    let _ = past(&d, "");
    d
}

/// A file's past versions, the newest first, and which an agent replaced.
fn versions(d: &Driver, file: &str) -> Vec<(Vec<u8>, bool)> {
    let p = d.app.past.as_ref().unwrap();
    let wait = Duration::from_secs(20);
    let list = p.list(file).recv_timeout(wait).unwrap();
    let read = |v: &Version| {
        p.view(file, v.id, None)
            .recv_timeout(wait)
            .unwrap()
            .expect("a view")
            .bytes
    };
    list.iter().map(|v| (read(v), v.agent)).collect()
}

fn past(d: &Driver, file: &str) -> Vec<String> {
    let text = |(b, _): (Vec<u8>, bool)| String::from_utf8(b).unwrap();
    versions(d, file).into_iter().map(text).collect()
}

fn save(d: &mut Driver, file: &str, text: &str) {
    d.app.open_in_editor(file);
    let i = d.app.doc_index(file).unwrap();
    d.app.editor.docs[i].text = text.into();
    assert!(d.app.save_script(), "{}", d.app.editor.status);
}

fn write(d: &Driver, file: &str, text: &str) {
    // (Its time has to move.)
    std::thread::sleep(Duration::from_millis(15));
    std::fs::write(d.app.scripts_dir().join(file), text).unwrap();
}

#[test]
fn every_save_keeps_what_was_there() {
    let mut d = open("past-saves", &[("a.pine", b"zero"), ("t.csv", b"a,b\n1,2\n")]);
    for k in 1..=12 {
        save(&mut d, "a.pine", &format!("v{k}"));
    }
    let want: Vec<String> = (2..12).rev().map(|k| format!("v{k}")).collect();
    assert_eq!(past(&d, "a.pine"), want, "ten and no more");
    assert!(d.app.has_past("a.pine") && !d.app.has_past("t.csv"));
    // A table's cell, saved.
    save(&mut d, "t.csv", "a,b\n1,3\n");
    assert_eq!(past(&d, "t.csv"), ["a,b\n1,2\n"]);
    // Changed by another program, then saved over (asked for twice).
    write(&d, "a.pine", "theirs");
    let i = d.app.doc_index("a.pine").unwrap();
    d.app.editor.docs[i].text = "mine".into();
    d.app.editor.active = i;
    assert!(!d.app.save_script());
    assert!(d.app.save_script());
    assert_eq!(past(&d, "a.pine")[..2], ["theirs", "v12"]);
    // By another program alone, and by the app's export for an agent.
    write(&d, "t.csv", "from outside\n");
    d.app.past_sync("t.csv");
    assert_eq!(past(&d, "t.csv")[0], "a,b\n1,3\n");
    d.wait(|a| !a.chart.bars.is_empty());
    let args = json!({"what": "bars", "file": "t.csv"});
    let said = d.app.tool_export((0, "", &serde_json::Value::Null), &args).unwrap();
    assert!(said["isError"] != true, "{said}");
    assert_eq!(versions(&d, "t.csv")[0], (b"from outside\n".to_vec(), true));
}

#[test]
fn autosaves_of_one_stretch_are_one_version() {
    let mut d = open("past-autosave", &[("a.txt", b"before")]);
    d.app.editor.autosave = true;
    for k in 0..5 {
        d.app.editor.docs[0].text = format!("typing {k}").into();
        for _ in 0..90 {
            d.frame(vec![]);
        }
        let on_disk = std::fs::read_to_string(d.app.scripts_dir().join("a.txt")).unwrap();
        assert_eq!(on_disk, format!("typing {k}"));
    }
    assert_eq!(past(&d, "a.txt"), ["before"]);
    // A save by hand is a point of its own.
    save(&mut d, "a.txt", "by hand");
    assert_eq!(past(&d, "a.txt"), ["typing 4", "before"]);
}

#[test]
fn what_an_agent_overwrites_is_kept_with_animations_off() {
    let mut d = open("past-agent", &[("a.pine", b"mine"), ("b.md", b"notes")]);
    let root = d.app.scripts_dir();
    for d_anim in [false, true] {
        d.app.agent_anim = d_anim;
        let new = format!("agent {d_anim}");
        // By a tool that names the file: known to be the agent's.
        let input = json!({"file_path": root.join("a.pine"), "content": new});
        d.app.typing_call(0, "w", "Write", &input);
        let _ = past(&d, "a.pine");
        write(&d, "a.pine", &new);
        d.app.typing_answer(0, "w", false);
        assert!(versions(&d, "a.pine")[0].1);
        // By a shell command, which doesn't say what it writes.
        d.app.typing_call(0, "s", "Bash", &json!({"command": "…"}));
        let _ = past(&d, "b.md");
        write(&d, "b.md", &new);
        d.app.typing_answer(0, "s", false);
        assert!(!versions(&d, "b.md")[0].1);
    }
    assert_eq!(past(&d, "a.pine"), ["agent false", "mine"]);
    assert_eq!(past(&d, "b.md"), ["agent false", "notes"]);
    // Two steps in a row are two versions; one that failed isn't its doing.
    d.app
        .typing_call(0, "f", "Edit", &json!({"file_path": root.join("a.pine")}));
    let _ = past(&d, "a.pine");
    write(&d, "a.pine", "someone");
    d.app.typing_answer(0, "f", true);
    assert_eq!(versions(&d, "a.pine")[0], (b"agent true".to_vec(), false));
}

/// A folder full of big files: the small ones are kept first, and no more
/// than the most is read.
#[test]
fn a_first_look_reads_the_small_files_first() {
    let mut new: Vec<(u64, &str)> = vec![(MOST_READ, "c"), (5, "a"), (MOST_READ - 6, "b"), (1, "d")];
    assert_eq!(too_much(&mut new), ["c"]);
    assert_eq!(new.iter().map(|x| x.1).collect::<Vec<_>>(), ["d", "a", "b"]);
}

/// Nobody says a word: the folder is watched.
#[test]
fn another_programs_write_is_seen_by_itself() {
    let mut d = open("past-watch", &[("a.txt", b"one")]);
    std::fs::create_dir_all(d.app.scripts_dir().join("new/deep")).unwrap();
    write(&d, "new/deep/b.txt", "b1");
    write(&d, "a.txt", "two");
    d.wait(|a| a.has_past("a.txt"));
    // (The new folder is looked into, and watched from then on.)
    for _ in 0..40 {
        d.frame(vec![]);
        std::thread::sleep(Duration::from_millis(25));
    }
    write(&d, "new/deep/b.txt", "b2");
    d.wait(|a| a.has_past("new/deep/b.txt"));
}

#[test]
fn versions_go_along_with_a_rename_and_wait_after_a_delete() {
    let mut d = open("past-rename", &[("a.txt", b"one")]);
    save(&mut d, "a.txt", "two");
    d.app.rename_path("a.txt", "b.txt");
    assert_eq!(past(&d, "b.txt"), ["one"]);
    assert!(past(&d, "a.txt").is_empty());
    std::fs::create_dir_all(d.app.scripts_dir().join("ideas")).unwrap();
    d.app.move_script("b.txt", "ideas");
    d.app.rename_path("ideas", "done");
    save(&mut d, "done/b.txt", "three");
    assert_eq!(past(&d, "done/b.txt"), ["two", "one"]);
    d.app.delete_script("done/b.txt");
    d.app.past_look();
    write(&d, "done/b.txt", "again");
    d.app.past_sync("done/b.txt");
    assert_eq!(past(&d, "done/b.txt"), ["three", "two", "one"]);
    // Another files folder has its own; back in this one they're here.
    let (was, other) = (d.app.scripts_dir(), d.app.store.dir().join("other"));
    std::fs::create_dir_all(other.join("done")).unwrap();
    std::fs::write(other.join("done/b.txt"), "else").unwrap();
    d.app.folders.scripts = Some(other);
    d.frame(vec![]);
    assert!(past(&d, "done/b.txt").is_empty());
    d.app.folders.scripts = Some(was);
    d.frame(vec![]);
    assert_eq!(past(&d, "done/b.txt").len(), 3);
}

/// Restoring: exact bytes, what wasn't saved is kept, and Undo works.
#[test]
fn a_version_comes_back_and_nothing_is_lost() {
    // Windows-1252, with Windows' line ends.
    let first: &[u8] = b"Jos\xE9\r\nold line\r\nsame\r\n";
    let mut d = open("past-restore", &[("a.txt", first)]);
    save(&mut d, "a.txt", "José ₹\nsame\n");
    d.app.editor.docs[0].text.push_str("not saved");
    d.frame(vec![]);
    d.app.open_past("a.txt");
    d.wait(|a| matches!(&a.modal, Some(Modal::Versions(v)) if v.ready()));
    d.frame(vec![]);
    for text in ["Past versions of a.txt", "old line"] {
        assert!(d.text_rect(text).is_some(), "{text}");
    }
    let at = d.text_rect("Restore").unwrap().center();
    d.click(at);
    assert!(d.app.modal.is_none());
    let file = d.app.scripts_dir().join("a.txt");
    assert_eq!(std::fs::read(&file).unwrap(), first);
    let doc = &d.app.editor.docs[0];
    assert!(!doc.dirty() && doc.text == "José\r\nold line\r\nsame\r\n");
    // What was on disk, what wasn't saved, and the one that came back.
    let kept: Vec<Vec<u8>> = versions(&d, "a.txt").into_iter().map(|v| v.0).collect();
    let marked = |s: &str| [b"\xEF\xBB\xBF", s.as_bytes()].concat();
    let want = [
        marked("José ₹\nsame\nnot saved"),
        marked("José ₹\nsame\n"),
        first.to_vec(),
    ];
    assert_eq!(kept, want);
    // Undo brings the unsaved text back, not yet saved.
    d.frame(vec![]);
    let ctx = d.ctx.clone();
    d.app.undo_code(&ctx, false);
    let doc = &d.app.editor.docs[0];
    assert!(doc.dirty() && doc.text == "José ₹\nsame\nnot saved");
}

#[test]
fn a_folder_that_cant_be_written_changes_nothing_for_a_save() {
    let mut d = Driver::new("past-broken");
    // Where the database goes there's a folder.
    std::fs::create_dir_all(d.app.store.dir().join(versions::FILE)).unwrap();
    let root = d.app.scripts_dir();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "one").unwrap();
    save(&mut d, "a.txt", "two");
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "two");
    assert!(past(&d, "a.txt").is_empty() && !d.app.has_past("a.txt"));
}

/// The row's menu has it, dimmed without versions; the arrows go through
/// the list.
#[test]
fn the_menu_opens_the_list() {
    let mut d = open("past-menu", &[("a.txt", b"one"), ("b.txt", b"other")]);
    save(&mut d, "a.txt", "two");
    save(&mut d, "a.txt", "three");
    d.wait(|a| a.has_past("a.txt"));
    let menu = |d: &mut Driver, file: &str| {
        let at = d
            .text_rects(file)
            .into_iter()
            .min_by(|a, b| a.left().total_cmp(&b.left()));
        let pos = at.unwrap().center();
        d.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            d.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        for _ in 0..10 {
            d.frame(vec![]);
        }
        let at = d.text_rect("Past versions").expect("in the menu").center();
        d.click(at);
        d.frame(vec![]);
    };
    menu(&mut d, "b.txt");
    assert!(d.app.modal.is_none());
    d.key(Key::Escape, Modifiers::NONE);
    d.frame(vec![]);
    menu(&mut d, "a.txt");
    let shown = |a: &App| match &a.modal {
        Some(Modal::Versions(v)) if v.ready() => v.shown(),
        _ => None,
    };
    d.wait(|a| shown(a) == Some("two".into()));
    d.key(Key::ArrowDown, Modifiers::NONE);
    d.wait(|a| shown(a) == Some("one".into()));
    d.key(Key::Escape, Modifiers::NONE);
    d.frame(vec![]);
    assert!(d.app.modal.is_none());
}

/// A file another program never stops writing is read now and then, not all
/// the time.
#[test]
fn a_file_that_took_long_rests() {
    let (tx, _rx) = unbounded();
    let at = PathBuf::from("nowhere");
    let mut w = Worker::new(at.clone(), at, Default::default(), &Default::default(), tx);
    let now = Instant::now();
    let written = (now, now);
    assert_eq!(w.ready("log.csv", written), now + SETTLED);
    w.resting.insert("log.csv".into(), now + Duration::from_secs(20));
    assert_eq!(w.ready("log.csv", written), now + Duration::from_secs(20));
    assert_eq!(w.ready("a.pine", written), now + SETTLED);
    // Rested: it's taken in as before.
    w.resting.insert("log.csv".into(), now);
    assert_eq!(w.ready("log.csv", written), now + SETTLED);
}

/// The ways other editors save: writing over the file, putting a new one in
/// its place, moving the old one aside, or emptying it first. Each is one
/// version, and none is taken for a deleted file.
#[test]
fn saves_of_other_editors_are_versions() {
    let mut d = open("past-editors", &[("a.pine", b"v0")]);
    let file = d.app.scripts_dir().join("a.pine");
    let beside = |end: &str| file.with_file_name(format!("a.pine{end}"));
    let pause = || std::thread::sleep(Duration::from_millis(15));
    // (Kept apart, or saves this close together would be one version.)
    let part = |d: &Driver| {
        d.app.past_call("step", None);
        d.app.past_answer("step", true);
        let _ = past(d, "");
    };
    let mut want: Vec<String> = Vec::new();
    for (k, how) in ["over", "swap", "aside", "empty", "gone"].iter().enumerate() {
        pause();
        let text = format!("v{}", k + 1);
        match *how {
            "over" => std::fs::write(&file, &text).unwrap(),
            // (Temporary names, as VS Code, Vim and others use.)
            "swap" => {
                std::fs::write(beside(".tmp"), &text).unwrap();
                std::fs::rename(beside(".tmp"), &file).unwrap();
            }
            "aside" => {
                std::fs::rename(&file, beside("~")).unwrap();
                std::fs::write(&file, &text).unwrap();
                std::fs::remove_file(beside("~")).unwrap();
            }
            "empty" => {
                std::fs::write(&file, "").unwrap();
                pause();
                std::fs::write(&file, &text).unwrap();
            }
            // Caught in between: deleted, then there again.
            _ => {
                std::fs::remove_file(&file).unwrap();
                part(&d);
                std::fs::write(&file, &text).unwrap();
            }
        }
        part(&d);
        want.insert(0, format!("v{k}"));
        assert_eq!(past(&d, "a.pine"), want, "{how}");
    }
    // The open tab follows, and a save here goes on from theirs.
    d.wait(|a| a.editor.docs[0].text == "v5");
    save(&mut d, "a.pine", "mine");
    assert_eq!(past(&d, "a.pine")[..2], ["v5", "v4"]);
}

/// Saved in another editor while the dialog is open: it shows what differs
/// from the file as it is then, and Restore loses neither side.
#[test]
fn the_dialog_follows_a_save_from_elsewhere() {
    let mut d = open("past-elsewhere", &[("a.pine", b"one")]);
    save(&mut d, "a.pine", "two");
    d.app.open_past("a.pine");
    let shown = |a: &App, n: usize| matches!(&a.modal, Some(Modal::Versions(v)) if v.ready() && v.count() == n);
    d.wait(|a| shown(a, 1));
    write(&d, "a.pine", "theirs");
    d.wait(|a| shown(a, 2));
    d.frame(vec![]);
    // The one looked at stays the chosen one.
    assert!(matches!(&d.app.modal, Some(Modal::Versions(v)) if v.shown().as_deref() == Some("one")));
    // And once more, unseen, right before the click.
    write(&d, "a.pine", "theirs again");
    let at = d.text_rect("Restore").unwrap().center();
    d.click(at);
    assert_eq!(std::fs::read(d.app.scripts_dir().join("a.pine")).unwrap(), b"one");
    let kept = past(&d, "a.pine");
    assert!(
        kept.contains(&"theirs again".into()) && kept.contains(&"two".into()),
        "{kept:?}"
    );
    // The file deleted elsewhere with the dialog open is no trouble either.
    d.app.open_past("a.pine");
    d.wait(|a| matches!(&a.modal, Some(Modal::Versions(v)) if v.ready()));
    std::fs::remove_file(d.app.scripts_dir().join("a.pine")).unwrap();
    d.app.past_look();
    for _ in 0..20 {
        d.frame(vec![]);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(past(&d, "a.pine").contains(&"one".to_string()));
}
