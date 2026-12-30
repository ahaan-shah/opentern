use super::*;
use crate::drive::Driver;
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
        d.ctx.memory(|m| m.has_focus(Field::Find.id())),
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
    assert!(d.ctx.memory(|m| m.has_focus(Field::Find.id())), "still in the field");
    assert_eq!(text(&d), code, "nothing typed into the code");

    // Esc closes it, the cursor back in the code, on the match.
    d.key(Key::Escape, Modifiers::NONE);
    assert_eq!(d.app.editor.find.bar, None);
    assert!(d.ctx.memory(|m| m.has_focus(id)));
    assert_eq!(d.app.code_selection(&d.ctx, id), (34, 38));

    // Replace takes what's selected; one, then the rest.
    ctrl_h(&mut d);
    d.key(Key::Tab, Modifiers::NONE);
    d.frame(vec![]);
    assert!(d.ctx.memory(|m| m.has_focus(Field::Replace.id())));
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
    assert_eq!(d.app.editor.caret, (150, 3));
    assert!(!d.text_rects("150").is_empty(), "it scrolled there");
    // It stays for the next line, what's typed taking the last one's place.
    typed(&mut d, "7");
    d.key(Key::Enter, Modifiers::NONE);
    assert_eq!(d.app.editor.caret, (7, 1));
    assert_eq!(d.app.editor.find.bar, Some(Bar::Line));
    // Esc closes it, the cursor where it went.
    d.key(Key::Escape, Modifiers::NONE);
    assert_eq!(d.app.editor.find.bar, None);
    assert!(d.ctx.memory(|m| m.has_focus(id)));
    assert_eq!(d.app.editor.caret, (7, 1));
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
    assert_eq!(d.app.editor.find.hits.len(), 3);
    let options = d.text_rects(ph::SLIDERS_HORIZONTAL);
    let options = options.iter().max_by(|a, b| a.right().total_cmp(&b.right())).unwrap();
    d.click(options.center());
    let word = d.text_rects("Whole word")[0].center();
    d.click(word);
    assert_eq!(d.app.editor.find.hits.len(), 2);
    let case = d.text_rects("Match case")[0].center();
    d.click(case);
    assert_eq!(d.app.editor.find.hits.len(), 1, "the menu stays open for a second");
    d.key(Key::Escape, Modifiers::NONE);
    d.frame(vec![]);
    assert!(d.text_rects("Whole word").is_empty(), "the menu closed");
    assert_eq!(d.app.editor.find.bar, Some(Bar::Find), "the bar didn't");
    d.key(Key::Escape, Modifiers::NONE);
    assert_eq!(d.app.editor.find.bar, None);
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
    let (line, col) = d.app.editor.caret;
    assert!(line > 5 && col == 6, "{line}:{col}");
    assert!(d.app.editor.scrolled.0 > 0.0, "the view moved");
    for _ in 0..60 {
        d.key(Key::PageDown, Modifiers::NONE);
    }
    assert_eq!(d.app.editor.caret, (200, 4), "the last line, at its end");
    d.key(Key::PageUp, Modifiers::NONE);
    d.frame(vec![]);
    assert_eq!(d.app.editor.caret, (200 - (line - 1), 6), "back a page, in its column");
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
    assert_eq!(d.app.editor.find.query.text, "fast_len");
    assert_eq!(d.app.code_selection(&d.ctx, id), (18, 26));
    assert!(d.all_texts().iter().any(|(t, _)| t == "2 of 2"));
    // Away from any word, it keeps what was looked for.
    d.key(Key::Escape, Modifiers::NONE);
    cursor(&mut d, id, 10, 10);
    d.app.editor.find.query.regex = true;
    d.key(Key::F, Modifiers::COMMAND);
    d.frame(vec![]);
    assert_eq!(d.app.editor.find.query.text, "fast_len");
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
