use super::*;
use crate::drive::Driver;
use crate::editor::tests::{editor_with, field, frames};
use egui::Event;

fn q(text: &str) -> Query {
    Query {
        text: text.into(),
        ..Default::default()
    }
}

fn spans(q: &Query, text: &str) -> Vec<(usize, usize)> {
    q.find(text).unwrap().into_iter().map(|h| h.chars).collect()
}

#[test]
fn finds_by_case_word_and_expression() {
    let text = "Len = len\nlength // é len";
    assert_eq!(spans(&q("len"), text), [(0, 3), (6, 9), (10, 13), (22, 25)]);
    assert_eq!(spans(&Query { case: true, ..q("Len") }, text), [(0, 3)]);
    assert_eq!(
        spans(&Query { word: true, ..q("len") }, text),
        [(0, 3), (6, 9), (22, 25)]
    );
    // Characters, lines and columns, not bytes.
    let last = q("len").find(text).unwrap().pop().unwrap();
    assert_eq!((last.from, last.to), ((1, 12), (1, 15)));
    assert_eq!(&text[last.bytes], "len");
    // A dot is a dot until it's an expression.
    assert!(spans(&q("l.n"), text).is_empty());
    let re = |s: &str| Query { regex: true, ..q(s) };
    assert_eq!(spans(&re(r"^l\w+$"), "len\r\nlen x\r\nlength"), [(0, 3), (12, 18)]);
    // Half typed, it doesn't read; empty matches don't count.
    assert!(re("(len").find(text).is_none());
    assert!(spans(&re("x*"), text).is_empty());
}

#[test]
fn replacements_fill_in_groups() {
    let text = "sma(close, 20)";
    let rx = Query {
        regex: true,
        ..q(r"(\w+)\((\w+), (\d+)\)")
    };
    let hit = rx.find(text).unwrap().remove(0);
    let with = |w: &str| rx.replacement(&rx.compile().unwrap(), text, &hit, w);
    assert_eq!(with("ta.$1($2, $35)"), "ta.sma(close, 205)");
    assert_eq!(with(r"$$ $& $9 \n"), "$ sma(close, 20) $9 \n");
    // Plain, it goes in as typed.
    let plain = q("sma");
    let hit = plain.find(text).unwrap().remove(0);
    assert_eq!(
        plain.replacement(&plain.compile().unwrap(), text, &hit, "$1\\n"),
        "$1\\n"
    );
}

#[test]
fn lines_read() {
    assert_eq!(parse_line(" 120 "), Some((119, 0)));
    assert_eq!(parse_line("120:5"), Some((119, 4)));
    assert_eq!(parse_line("0"), Some((0, 0)));
    assert_eq!(parse_line("x"), None);
}

fn open(name: &str, code: &str) -> (Driver, Id) {
    let mut d = Driver::new(name);
    let root = d.app.scripts_dir();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("f.pine"), code).unwrap();
    d.app.open_in_editor("f.pine");
    d.app.layout.tab = Some(crate::shell::Tab::Editor);
    d.app.layout.panel_h = 420.0;
    for _ in 0..60 {
        d.frame(vec![]);
    }
    let id = Id::new(("code", "f.pine"));
    cursor(&mut d, id, 0, 0);
    (d, id)
}

fn cursor(d: &mut Driver, id: Id, a: usize, b: usize) {
    let mut s = egui::TextEdit::load_state(&d.ctx, id).unwrap_or_default();
    s.cursor
        .set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
    s.store(&d.ctx, id);
    d.ctx.memory_mut(|m| m.request_focus(id));
    d.frame(vec![]);
}

fn typed(d: &mut Driver, s: &str) {
    d.frame(vec![Event::Text(s.into())]);
    d.frame(vec![]);
}

fn text(d: &Driver) -> String {
    d.app.editor.docs[0].text.to_string()
}

/// Opens Replace as this computer does.
fn ctrl_h(d: &mut Driver) {
    if cfg!(target_os = "macos") {
        d.key(Key::F, Modifiers::COMMAND | Modifiers::ALT);
    } else {
        d.key(Key::H, Modifiers::COMMAND);
    }
}

#[test]
fn find_and_replace_from_the_keyboard() {
    let code = "fast = 1\nslow = 2\nplot(fast)\nplot(fast + slow)\n";
    let (mut d, id) = open("editor-find", code);
    d.key(Key::F, Modifiers::COMMAND);
    d.frame(vec![]);
    assert!(
        d.ctx.memory(|m| m.has_focus(field(&d, Field::Find))),
        "the field has the keyboard"
    );
    typed(&mut d, "fast");
    assert_eq!(d.app.code_selection(&d.ctx, id), (0, 4));
    assert!(d.all_texts().iter().any(|(t, _)| t == "1 of 3"));
    d.key(Key::Enter, Modifiers::NONE);
    assert_eq!(d.app.code_selection(&d.ctx, id), (23, 27));
    d.key(Key::Enter, Modifiers::SHIFT);
    d.key(Key::Enter, Modifiers::SHIFT);
    assert_eq!(d.app.code_selection(&d.ctx, id), (34, 38), "round the top to the last");
    assert!(
        d.ctx.memory(|m| m.has_focus(field(&d, Field::Find))),
        "still in the field"
    );
    assert_eq!(text(&d), code, "nothing typed into the code");

    // Esc closes it, the cursor back in the code, on the match.
    d.key(Key::Escape, Modifiers::NONE);
    assert_eq!(d.app.editor.find().unwrap().bar, None);
    assert!(d.ctx.memory(|m| m.has_focus(id)));
    assert_eq!(d.app.code_selection(&d.ctx, id), (34, 38));

    // Replace takes what's selected; one, then the rest.
    ctrl_h(&mut d);
    d.key(Key::Tab, Modifiers::NONE);
    d.frame(vec![]);
    assert!(d.ctx.memory(|m| m.has_focus(field(&d, Field::Replace))));
    typed(&mut d, "quick");
    d.key(Key::Enter, Modifiers::NONE);
    assert_eq!(text(&d), "fast = 1\nslow = 2\nplot(fast)\nplot(quick + slow)\n");
    assert_eq!(
        d.app.code_selection(&d.ctx, id),
        (0, 4),
        "on to the next, round the end"
    );
    let all = d.text_rects("Replace all")[0].center();
    d.click(all);
    let done = "quick = 1\nslow = 2\nplot(quick)\nplot(quick + slow)\n";
    assert_eq!(text(&d), done);
    // One undo takes all of it back.
    assert!(d.ctx.memory(|m| m.has_focus(id)), "the code has the keyboard");
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(text(&d), "fast = 1\nslow = 2\nplot(fast)\nplot(quick + slow)\n");
}

#[test]
fn going_to_a_line() {
    let code: String = (1..=200).map(|i| format!("v{i} = {i}\n")).collect();
    let (mut d, id) = open("editor-go-to-line", &code);
    let ctrl = if cfg!(target_os = "macos") {
        Modifiers::CTRL
    } else {
        Modifiers::COMMAND
    };
    d.key(Key::G, ctrl);
    d.frame(vec![]);
    typed(&mut d, "150:3");
    d.key(Key::Enter, Modifiers::NONE);
    for _ in 0..60 {
        d.frame(vec![]);
    }
    assert_eq!(d.app.editor.doc().unwrap().caret, (150, 3));
    assert!(!d.text_rects("150").is_empty(), "it scrolled there");
    // It stays for the next line, what's typed taking the last one's place.
    typed(&mut d, "7");
    d.key(Key::Enter, Modifiers::NONE);
    assert_eq!(d.app.editor.doc().unwrap().caret, (7, 1));
    assert_eq!(d.app.editor.find().unwrap().bar, Some(Bar::Line));
    // Esc closes it, the cursor where it went.
    d.key(Key::Escape, Modifiers::NONE);
    assert_eq!(d.app.editor.find().unwrap().bar, None);
    assert!(d.ctx.memory(|m| m.has_focus(id)));
    assert_eq!(d.app.editor.doc().unwrap().caret, (7, 1));
}

/// Ctrl+K starts a chord, as in VS Code and Pine Editor: Ctrl+C then
/// comments the lines (never copying them), Ctrl+U uncomments them. Outside
/// a chord Ctrl+C copies, and a chord never waits for long.
#[test]
fn ctrl_k_chords_comment_and_uncomment() {
    let code = "a = 1\n    b = 2\nc = 3\n";
    let commented = "// a = 1\n//     b = 2\nc = 3\n";
    let (mut d, id) = open("editor-comment-chord", code);
    let ctrl = |d: &mut Driver, k: Key| d.key(k, Modifiers::COMMAND);
    // Ctrl+C reaches the editor as a copy, not a key.
    let copy = |d: &mut Driver| {
        d.copied = None;
        d.frame(vec![Event::Copy]);
        d.frame(vec![]);
    };
    cursor(&mut d, id, 0, 15);
    ctrl(&mut d, Key::K);
    assert_eq!(text(&d), code, "Ctrl+K alone waits");
    assert!(d.app.editor.chord.is_some());
    copy(&mut d);
    assert_eq!(text(&d), commented);
    assert_eq!(d.copied, None, "the chord's Ctrl+C copies nothing");
    assert!(d.app.editor.chord.is_none());
    // Commenting comments again; uncommenting takes one off at a time.
    ctrl(&mut d, Key::K);
    copy(&mut d);
    assert_eq!(text(&d), "// // a = 1\n// //     b = 2\nc = 3\n");
    for want in [commented, code, code] {
        ctrl(&mut d, Key::K);
        ctrl(&mut d, Key::U);
        assert_eq!(text(&d), want);
    }
    // Ctrl+/ still toggles.
    ctrl(&mut d, Key::Slash);
    assert_eq!(text(&d), commented);
    ctrl(&mut d, Key::Slash);
    assert_eq!(text(&d), code);
    // Ctrl+U alone deletes nothing; Ctrl+C alone copies.
    cursor(&mut d, id, 2, 2);
    ctrl(&mut d, Key::U);
    assert_eq!(text(&d), code);
    cursor(&mut d, id, 0, 5);
    copy(&mut d);
    assert_eq!(d.copied.as_deref(), Some("a = 1"));
    // Esc lets the chord go, and Ctrl+C copies again.
    ctrl(&mut d, Key::K);
    d.key(Key::Escape, Modifiers::NONE);
    assert!(d.app.editor.chord.is_none());
    copy(&mut d);
    assert_eq!((text(&d).as_str(), d.copied.as_deref()), (code, Some("a = 1")));
    // So do a click and a few seconds' wait.
    ctrl(&mut d, Key::K);
    let at = d.ctx.content_rect().center();
    d.click(at);
    assert!(d.app.editor.chord.is_none());
    cursor(&mut d, id, 0, 5);
    ctrl(&mut d, Key::K);
    if let Some((_, at)) = d.app.editor.chord.as_mut() {
        *at -= crate::editor::CHORD_WAIT + 1.0;
    }
    copy(&mut d);
    assert_eq!((text(&d).as_str(), d.copied.as_deref()), (code, Some("a = 1")));
    // Both keys in one frame (typed fast).
    let k = Event::Key {
        key: Key::K,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    };
    cursor(&mut d, id, 0, 15);
    d.copied = None;
    d.frame(vec![k.clone(), Event::Copy]);
    d.frame(vec![]);
    assert_eq!((text(&d).as_str(), d.copied.as_deref()), (commented, None));
    d.frame(vec![
        k,
        Event::Key {
            key: Key::U,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        },
    ]);
    d.frame(vec![]);
    assert_eq!(text(&d), code);
    cursor(&mut d, id, 0, 5);
    // Another Ctrl key isn't a chord: it does nothing, and says so.
    ctrl(&mut d, Key::K);
    ctrl(&mut d, Key::J);
    assert_eq!(text(&d), code);
    assert!(
        d.app.editor.status.contains("isn't a shortcut"),
        "{}",
        d.app.editor.status
    );
    // A key without Ctrl ends it and types.
    cursor(&mut d, id, 0, 0);
    ctrl(&mut d, Key::K);
    d.frame(vec![
        Event::Key {
            key: Key::X,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
        Event::Text("x".into()),
    ]);
    d.frame(vec![]);
    assert_eq!(text(&d), format!("x{code}"));
    assert!(d.app.editor.chord.is_none());
}

/// The search options are named in a menu; Esc closes it before the bar.
#[test]
fn search_options_in_words() {
    let (mut d, _) = open("editor-find-options", "len = 1\nLen = 2\nlength = 3\n");
    d.key(Key::F, Modifiers::COMMAND);
    d.frame(vec![]);
    typed(&mut d, "len");
    assert_eq!(d.app.editor.find().unwrap().hits.len(), 3);
    let options = d.text_rects(ph::SLIDERS_HORIZONTAL);
    let options = options.iter().max_by(|a, b| a.right().total_cmp(&b.right())).unwrap();
    d.click(options.center());
    let word = d.text_rects("Whole word")[0].center();
    d.click(word);
    assert_eq!(d.app.editor.find().unwrap().hits.len(), 2);
    let case = d.text_rects("Match case")[0].center();
    d.click(case);
    assert_eq!(
        d.app.editor.find().unwrap().hits.len(),
        1,
        "the menu stays open for a second"
    );
    d.key(Key::Escape, Modifiers::NONE);
    d.frame(vec![]);
    assert!(d.text_rects("Whole word").is_empty(), "the menu closed");
    assert_eq!(d.app.editor.find().unwrap().bar, Some(Bar::Find), "the bar didn't");
    d.key(Key::Escape, Modifiers::NONE);
    assert_eq!(d.app.editor.find().unwrap().bar, None);
}

/// Page Down and Page Up move the cursor and the view, Shift selects, and
/// the column survives a short line.
#[test]
fn paging_through_the_code() {
    let code: String = (1..=200)
        .map(|i| {
            if i == 200 {
                "end".into()
            } else {
                format!("value{i} = {i}\n")
            }
        })
        .collect();
    let (mut d, id) = open("editor-paging", &code);
    cursor(&mut d, id, 5, 5);
    d.key(Key::PageDown, Modifiers::NONE);
    d.frame(vec![]);
    let (line, col) = d.app.editor.doc().unwrap().caret;
    assert!(line > 5 && col == 6, "{line}:{col}");
    assert!(d.app.editor.scrolled.0 > 0.0, "the view moved");
    for _ in 0..60 {
        d.key(Key::PageDown, Modifiers::NONE);
    }
    assert_eq!(d.app.editor.doc().unwrap().caret, (200, 4), "the last line, at its end");
    d.key(Key::PageUp, Modifiers::NONE);
    d.frame(vec![]);
    assert_eq!(
        d.app.editor.doc().unwrap().caret,
        (200 - (line - 1), 6),
        "back a page, in its column"
    );
    d.key(Key::PageUp, Modifiers::SHIFT);
    let (a, b) = d.app.code_selection(&d.ctx, id);
    assert!(b > a, "Shift selects");
    assert_eq!(text(&d), code);
}

/// With nothing selected, Find takes the word the cursor is in; an expression
/// that doesn't read says so.
#[test]
fn find_takes_the_word_at_the_cursor() {
    let (mut d, id) = open("editor-find-word", "fast_len = 9\nplot(fast_len)\n");
    cursor(&mut d, id, 20, 20);
    d.key(Key::F, Modifiers::COMMAND);
    d.frame(vec![]);
    assert_eq!(d.app.editor.find().unwrap().query.text, "fast_len");
    assert_eq!(d.app.code_selection(&d.ctx, id), (18, 26));
    assert!(d.all_texts().iter().any(|(t, _)| t == "2 of 2"));
    // Away from any word, it keeps what was looked for.
    d.key(Key::Escape, Modifiers::NONE);
    cursor(&mut d, id, 10, 10);
    d.app.editor.docs[0].find.query.regex = true;
    d.key(Key::F, Modifiers::COMMAND);
    d.frame(vec![]);
    assert_eq!(d.app.editor.find().unwrap().query.text, "fast_len");
    typed(&mut d, "(fast");
    assert!(d.all_texts().iter().any(|(t, _)| t == "Invalid pattern"));
    assert_eq!(word_at("a  b", 2), None);
    assert_eq!(word_at("é_1 b", 3), Some((0, 3)));
}

/// Tab indents and Shift+Tab takes it back, for a cursor and for lines.
#[test]
fn tab_and_back() {
    let code = "alpha\nbeta\n";
    let (mut d, id) = open("editor-tab-back", code);
    for (a, b) in [(0, 0), (0, 10)] {
        cursor(&mut d, id, a, b);
        d.key(Key::Tab, Modifiers::NONE);
        assert!(text(&d).starts_with("    alpha"), "{a}-{b}: {:?}", text(&d));
        assert!(d.ctx.memory(|m| m.has_focus(id)), "{a}-{b}: Tab kept the keyboard");
        d.key(Key::Tab, Modifiers::SHIFT);
        assert!(
            d.ctx.memory(|m| m.has_focus(id)),
            "{a}-{b}: Shift+Tab kept the keyboard"
        );
        assert_eq!(text(&d), code, "{a}-{b}");
    }
}

const ONE: &str = "fast = 1\nslow = 2\nplot(fast)\nplot(fast + slow)\n";
const TWO: &str = "slow = 1\nplot(slow)\nfast = slow\n";
const CELLS: &str = "k,v\nab,1\nb,ab\nc,ab\n";

/// Files open side by side, with no explorer, so a name is its tab's.
fn several(name: &str, files: &[(&str, &str)]) -> Driver {
    let mut d = editor_with(name, files);
    d.app.editor.show_files(false);
    frames(&mut d, 40);
    d
}

/// A click on a file's tab.
fn tab(d: &mut Driver, name: &str) {
    let at = d.text_rects(name);
    let at = at.iter().min_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
    d.click(at.center());
    assert_eq!(d.app.editor.doc().unwrap().key, name);
}

fn code(d: &Driver) -> Id {
    Id::new(("code", &d.app.editor.doc().unwrap().key))
}

/// The keyboard goes to the text in front, the cursor at its start.
fn write(d: &mut Driver) {
    let id = code(d);
    cursor(d, id, 0, 0);
}

fn focus(d: &Driver) -> Option<Id> {
    d.ctx.memory(|m| m.focused())
}

/// The bar in front, what's typed in it and whether Replace is open.
fn bar(d: &Driver) -> (Option<Bar>, &str, &str, bool) {
    let f = d.app.editor.find().unwrap();
    (f.bar, &f.query.text, &f.with, f.replacing)
}

fn says(d: &mut Driver, what: &str) -> bool {
    d.texts().iter().any(|s| s == what)
}

#[test]
fn every_file_has_its_own_find() {
    let mut d = several("find-own", &[("one.pine", ONE), ("two.pine", TWO)]);
    write(&mut d);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "slow");
    d.key(Key::Enter, Modifiers::NONE);
    assert!(says(&mut d, "2 of 3"));

    // The other one's was never opened, and nothing is typed anywhere.
    tab(&mut d, "one.pine");
    assert_eq!(bar(&d), (None, "", "", false));
    assert_eq!(focus(&d), None);
    assert_eq!(d.app.editor.docs[0].text, ONE);
    assert_eq!(d.app.editor.docs[1].find.query.text, "slow");
    write(&mut d);
    ctrl_h(&mut d);
    typed(&mut d, "fast");
    d.key(Key::Tab, Modifiers::NONE);
    d.frame(vec![]);
    typed(&mut d, "quick");
    d.app.editor.docs[0].find.query.case = true;
    assert_eq!(bar(&d), (Some(Bar::Find), "fast", "quick", true));

    // Back and forth, each as it was left, its match still selected.
    for _ in 0..2 {
        tab(&mut d, "two.pine");
        assert_eq!(bar(&d), (Some(Bar::Find), "slow", "", false));
        assert!(!d.app.editor.find().unwrap().query.case);
        assert!(says(&mut d, "2 of 3") && !says(&mut d, "Replace all"));
        assert_eq!(focus(&d), None, "as after any click on a tab");
        tab(&mut d, "one.pine");
        assert_eq!(bar(&d), (Some(Bar::Find), "fast", "quick", true));
        assert!(says(&mut d, "1 of 3") && says(&mut d, "Replace all"));
        assert_eq!(focus(&d), None);
    }

    // Closing one leaves the other open; so does going to a line.
    write(&mut d);
    d.key(Key::Escape, Modifiers::NONE);
    assert_eq!(bar(&d).0, None);
    d.app.open_go_to_line();
    frames(&mut d, 2);
    typed(&mut d, "3");
    d.key(Key::Enter, Modifiers::NONE);
    assert_eq!(d.app.line_gone_to(), Some(2));
    tab(&mut d, "two.pine");
    assert_eq!(bar(&d), (Some(Bar::Find), "slow", "", false));
    assert_eq!(d.app.line_gone_to(), None);
    tab(&mut d, "one.pine");
    assert_eq!(bar(&d).0, Some(Bar::Line));
    assert_eq!(d.app.editor.find().unwrap().line, "3");
    assert_eq!(d.app.line_gone_to(), Some(2), "its own line, not the other's");
    assert_eq!(d.app.panics, 0);
}

/// F3 and Replace all look for what the file in front does, with its bar
/// closed too.
#[test]
fn stepping_and_replacing_stay_in_the_file() {
    let mut d = several("find-in-front", &[("one.pine", ONE), ("two.pine", TWO)]);
    write(&mut d);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "slow");
    d.key(Key::Escape, Modifiers::NONE);
    tab(&mut d, "one.pine");
    // Nothing was looked for here.
    write(&mut d);
    d.key(Key::F3, Modifiers::NONE);
    assert_eq!(bar(&d).0, None);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "fast");
    d.key(Key::Escape, Modifiers::NONE);

    tab(&mut d, "two.pine");
    write(&mut d);
    d.key(Key::F3, Modifiers::NONE);
    let id = code(&d);
    assert_eq!(bar(&d).1, "slow");
    assert_eq!(d.app.code_selection(&d.ctx, id), (0, 4));
    d.key(Key::F3, Modifiers::SHIFT);
    assert_eq!(d.app.code_selection(&d.ctx, id), (27, 31));

    // (Open already, it goes on to Replace with.)
    ctrl_h(&mut d);
    typed(&mut d, "s");
    assert_eq!(bar(&d), (Some(Bar::Find), "slow", "s", true));
    frames(&mut d, 30);
    let all = d.text_rects("Replace all")[0].center();
    d.click(all);
    assert_eq!(d.app.editor.docs[1].text, TWO.replace("slow", "s"));
    assert_eq!(d.app.editor.docs[0].text, ONE);
    tab(&mut d, "one.pine");
    assert_eq!(bar(&d), (None, "fast", "", false));
    assert_eq!(d.app.panics, 0);
}

/// Undo in the field takes back what was typed in it, never brings what was
/// looked for in another file.
#[test]
fn undo_in_the_field_is_the_files_own() {
    let mut d = several("find-undo", &[("one.pine", ONE), ("two.pine", TWO)]);
    write(&mut d);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "slow");
    frames(&mut d, 90);
    tab(&mut d, "one.pine");
    write(&mut d);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "plot");
    frames(&mut d, 90);
    typed(&mut d, "ting");
    frames(&mut d, 90);
    assert_eq!(bar(&d).1, "plotting");
    assert_eq!(focus(&d), Some(field(&d, Field::Find)));
    d.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(bar(&d).1, "plot");
    for _ in 0..5 {
        d.key(Key::Z, Modifiers::COMMAND);
        assert!(!bar(&d).1.contains("slow"), "{}", bar(&d).1);
    }
    assert_eq!(d.app.editor.docs[1].find.query.text, "slow");
    assert_eq!(
        (&d.app.editor.docs[0].text, &d.app.editor.docs[1].text),
        (&ONE.into(), &TWO.into())
    );
}

/// The first frame after a switch is the last one: nothing slides, jumps or
/// is the other file's. Only opening and closing it move.
#[test]
fn a_switch_shows_the_files_find_at_once() {
    let note = "# Notes\n\nfast and slow\n";
    let files = [
        ("one.pine", ONE),
        ("two.pine", TWO),
        ("n.md", note),
        ("t.csv", CELLS),
        ("u.csv", CELLS),
    ];
    let mut d = several("find-still", &files);
    let show = |d: &mut Driver, f: &str| {
        d.app.open_in_editor(f);
        frames(d, 40);
    };
    for (f, what) in [("t.csv", "ab"), ("n.md", "slow"), ("one.pine", "fast")] {
        show(&mut d, f);
        write(&mut d);
        d.key(Key::F, Modifiers::COMMAND);
        frames(&mut d, 2);
        typed(&mut d, what);
        if f != "n.md" {
            ctrl_h(&mut d);
        }
        frames(&mut d, 40);
    }
    let seen = |d: &mut Driver| {
        let all = d.all_texts();
        let r = d.app.panel_rect.unwrap();
        let round = |r: Rect| [r.left(), r.top(), r.right(), r.bottom()].map(|x| x.round() as i32);
        let here = all.into_iter().filter(|(_, at)| r.contains(at.center()));
        here.map(|(s, at)| (s, round(at))).collect::<Vec<_>>()
    };
    let order = [
        "two.pine", "one.pine", "u.csv", "t.csv", "one.pine", "t.csv", "two.pine", "n.md", "u.csv", "n.md", "one.pine",
    ];
    for f in order {
        d.app.open_in_editor(f);
        let first = seen(&mut d);
        let f_ = d.app.editor.find().unwrap();
        let at = (f32::from(u8::from(f_.bar.is_some())), f32::from(u8::from(f_.replacing)));
        assert_eq!(d.app.find_motion(&d.ctx), at, "{f}");
        frames(&mut d, 40);
        assert_eq!(first, seen(&mut d), "{f}");
    }

    // Left in the middle of its slide, it's there on the way back.
    show(&mut d, "u.csv");
    write(&mut d);
    d.app.open_go_to_line();
    frames(&mut d, 3);
    let k = d.app.find_motion(&d.ctx).0;
    assert!(k > 0.0 && k < 1.0, "it slides when it's opened: {k}");
    d.app.open_in_editor("two.pine");
    d.frame(vec![]);
    assert_eq!(d.app.find_motion(&d.ctx).0, 0.0);
    d.app.open_in_editor("u.csv");
    d.frame(vec![]);
    assert_eq!(d.app.find_motion(&d.ctx).0, 1.0);
    assert_eq!(d.app.panics, 0);
}

/// A switch that's not a click (the agent's) takes the keyboard from the
/// other file's field, and what's typed then goes nowhere.
#[test]
fn a_switch_takes_the_keys_from_the_other_files_field() {
    let mut d = several("find-keys", &[("t.csv", CELLS), ("two.pine", TWO)]);
    d.app.open_in_editor("t.csv");
    frames(&mut d, 5);
    write(&mut d);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "ab");
    assert!(says(&mut d, "1 of 3"));
    d.app.open_in_editor("two.pine");
    d.frame(vec![Event::Text("z".into())]);
    frames(&mut d, 2);
    assert_eq!(focus(&d), None);
    assert_eq!(bar(&d), (None, "", "", false));
    write(&mut d);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "plot");
    d.app.open_in_editor("t.csv");
    d.frame(vec![Event::Text("z".into())]);
    frames(&mut d, 2);
    assert_eq!(bar(&d), (Some(Bar::Find), "ab", "", false));
    assert_eq!(focus(&d), None);
    assert_eq!(
        (&d.app.editor.docs[0].text, &d.app.editor.docs[1].text),
        (&CELLS.into(), &TWO.into())
    );
    // A field that was to have the keyboard doesn't take it later.
    d.app.open_go_to_line();
    d.app.open_in_editor("two.pine");
    frames(&mut d, 2);
    d.app.open_in_editor("t.csv");
    frames(&mut d, 2);
    assert_eq!(focus(&d), None);
    assert_eq!(d.app.panics, 0);
}

#[test]
fn closing_a_tab_forgets_its_find() {
    let files = [("one.pine", ONE), ("two.pine", TWO), ("three.pine", ONE)];
    let mut d = several("find-closed", &files);
    for (f, what) in [("three.pine", "plot"), ("two.pine", "slow")] {
        d.app.open_in_editor(f);
        frames(&mut d, 3);
        write(&mut d);
        d.key(Key::F, Modifiers::COMMAND);
        frames(&mut d, 2);
        typed(&mut d, what);
    }
    // A neighbour's tab goes: this one's stays, the keys in it.
    d.app.close_or_ask(0);
    frames(&mut d, 3);
    assert_eq!(bar(&d), (Some(Bar::Find), "slow", "", false));
    assert_eq!(focus(&d), Some(field(&d, Field::Find)));
    // Its own goes, from the field: the next file is ready to type in.
    d.app.editor.home = true;
    d.key(Key::W, Modifiers::COMMAND);
    frames(&mut d, 3);
    assert_eq!(d.app.editor.doc().unwrap().key, "three.pine");
    assert_eq!(bar(&d), (Some(Bar::Find), "plot", "", false));
    assert_eq!(focus(&d), Some(code(&d)));
    d.app.reopen_doc();
    frames(&mut d, 3);
    assert_eq!(d.app.editor.doc().unwrap().key, "two.pine");
    assert_eq!(bar(&d), (None, "", "", false));
    assert_eq!(d.app.panics, 0);
}

/// Another workspace's files are put aside and come back with their Find.
#[test]
fn a_file_put_aside_keeps_its_find() {
    let mut d = Driver::new("find-aside");
    let root = d.app.scripts_dir();
    std::fs::create_dir_all(&root).unwrap();
    for f in ["one.pine", "two.pine"] {
        std::fs::write(root.join(f), ONE).unwrap();
    }
    d.app.new_workspace();
    d.app.open_in_editor("two.pine");
    d.app.open_in_editor("one.pine");
    let f = &mut d.app.editor.docs[1].find;
    (f.bar, f.query, f.with) = (Some(Bar::Find), q("fast"), "quick".into());
    d.app.switch_workspace(0);
    d.frame(vec![]);
    assert!(d.app.editor.docs.is_empty());
    d.app.switch_workspace(1);
    d.frame(vec![]);
    assert_eq!(d.app.editor.doc().unwrap().key, "one.pine");
    assert_eq!(bar(&d), (Some(Bar::Find), "fast", "quick", false));
    assert_eq!(d.app.editor.docs[0].find.bar, None);
}

/// Renamed, a file keeps its Find; changed on disk while another is in
/// front, it's looked through again before anything of it shows.
#[test]
fn find_follows_the_file() {
    let long = format!("k,v\n{}", "ab,ab\n".repeat(50));
    let mut d = several("find-follows", &[("t.csv", &long), ("one.pine", ONE)]);
    write(&mut d);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "fast");
    d.key(Key::Enter, Modifiers::NONE);
    assert!(says(&mut d, "2 of 3"));
    d.app.rename_path("one.pine", "new.pine");
    frames(&mut d, 3);
    assert_eq!(bar(&d), (Some(Bar::Find), "fast", "", false));
    assert!(says(&mut d, "2 of 3"), "on the same match");

    tab(&mut d, "t.csv");
    write(&mut d);
    d.key(Key::F, Modifiers::COMMAND);
    frames(&mut d, 2);
    typed(&mut d, "ab");
    d.key(Key::Enter, Modifiers::SHIFT);
    assert!(says(&mut d, "100 of 100"));
    let root = d.app.scripts_dir();
    std::fs::write(root.join("new.pine"), "fast\n").unwrap();
    frames(&mut d, 3);
    tab(&mut d, "new.pine");
    assert_eq!(d.app.editor.find().unwrap().hits.len(), 1);
    let (_, end) = d.app.code_selection(&d.ctx, code(&d));
    assert!(end <= 5, "{end}");
    std::fs::write(root.join("t.csv"), "k\né\nab\n").unwrap();
    frames(&mut d, 3);
    tab(&mut d, "t.csv");
    assert_eq!(d.app.editor.doc().unwrap().cell_hits(), [(2, 0)]);
    write(&mut d);
    d.key(Key::F3, Modifiers::NONE);
    assert!(says(&mut d, "1 of 1"));
    assert_eq!(d.app.panics, 0);
}

/// A built-in has Find without Replace; a picture has none.
#[test]
fn read_only_files_and_pictures() {
    let mut d = several("find-read-only", &[("one.pine", ONE), ("p.png", "")]);
    d.key(Key::F, Modifiers::COMMAND);
    d.key(Key::F3, Modifiers::NONE);
    assert_eq!(bar(&d).0, None);
    d.app.open_in_editor("one.pine");
    frames(&mut d, 3);
    write(&mut d);
    ctrl_h(&mut d);
    frames(&mut d, 3);
    assert!(says(&mut d, "Replace all"));
    d.app.open_builtin_source("rsi");
    frames(&mut d, 3);
    assert_eq!(bar(&d), (None, "", "", false));
    write(&mut d);
    ctrl_h(&mut d);
    typed(&mut d, "rsi");
    assert_eq!(bar(&d), (Some(Bar::Find), "rsi", "", false));
    assert!(!says(&mut d, "Replace all"));
    d.key(Key::Tab, Modifiers::NONE);
    assert_ne!(focus(&d), Some(field(&d, Field::Replace)));
    assert_eq!(d.app.panics, 0);
}
