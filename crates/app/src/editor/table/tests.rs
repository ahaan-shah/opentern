//! The table through the real app: keys, clicks and drags as they come.

use super::*;
use crate::drive::Driver;
use crate::editor::find::Field;
use crate::editor::grid::{HEAD_H, ROW_H};
use crate::editor::tests::{editor_with, field, frames, typed};
use crate::icons::ph;
use egui::{Event, ImeEvent, Key as K, Pos2};

const PEOPLE: &str = "name,qty,day\nAnn,10,2026-01-02\nbob,9,2026-03-01\nCid,\"1,200\",2025-12-31\n";

fn table(name: &str, text: &str) -> Driver {
    let mut d = editor_with(name, &[("t.csv", text)]);
    d.app.editor.show_files(false);
    frames(&mut d, 40);
    d
}

fn doc(d: &Driver) -> &Doc {
    d.app.editor.doc().expect("a file")
}

fn text(d: &Driver) -> String {
    doc(d).text.to_string()
}

fn on_disk(d: &Driver) -> Vec<u8> {
    std::fs::read(d.app.scripts_dir().join(&doc(d).key)).unwrap()
}

/// Where a text is; a tool's starts with its icon.
fn find(d: &mut Driver, label: &str) -> Option<Pos2> {
    let of = |s: &str| s.trim_start_matches(|c| ('\u{e000}'..='\u{f8ff}').contains(&c)) == label;
    let all = d.all_texts();
    all.iter().rev().find(|x| of(&x.0)).map(|x| x.1.center())
}

fn press(d: &mut Driver, label: &str) {
    let p = find(d, label).unwrap_or_else(|| panic!("{label}"));
    d.click(p);
    frames(d, 2);
}

/// The middle of a cell, by the line it's on (0: the heading) and column.
fn at(d: &Driver, line: usize, column: usize) -> Pos2 {
    let g = &doc(d).table.grid;
    let body = g.body.expect("on screen");
    let x = g.heading(column).left() + g.width(column).min(60.0) / 2.0;
    match line {
        0 => pos2(x, body.top() - HEAD_H / 2.0),
        l => pos2(x, body.top() + (l as f32 - 0.5) * ROW_H),
    }
}

fn click(d: &mut Driver, line: usize, column: usize) {
    let p = at(d, line, column);
    d.click(p);
    frames(d, 2);
}

fn key(d: &mut Driver, k: K) {
    keys(d, k, Modifiers::NONE);
}

fn keys(d: &mut Driver, k: K, m: Modifiers) {
    d.frame(vec![event(k, m)]);
    frames(d, 2);
}

/// The keys for Replace and Go to cell on this computer.
fn replace_keys() -> (K, Modifiers) {
    if cfg!(target_os = "macos") {
        (K::F, Modifiers::COMMAND | Modifiers::ALT)
    } else {
        (K::H, Modifiers::COMMAND)
    }
}

fn go_to_keys() -> (K, Modifiers) {
    if cfg!(target_os = "macos") {
        (K::G, Modifiers::CTRL)
    } else {
        (K::G, Modifiers::COMMAND)
    }
}

fn event(key: K, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn paste(d: &mut Driver, s: &str) {
    d.frame(vec![Event::Paste(s.into())]);
    frames(d, 2);
}

fn sel(d: &Driver) -> Sel {
    doc(d).table.grid.sel
}

fn tool(d: &mut Driver, t: Tool) {
    let ctx = d.ctx.clone();
    d.app.table_doc_mut().unwrap().use_tool(&ctx, t);
    frames(d, 3);
}

fn undo(d: &mut Driver) {
    keys(d, K::Z, Modifiers::COMMAND);
}

#[test]
fn typing_writes_only_that_cell() {
    let mut d = table("table-type", PEOPLE);
    click(&mut d, 1, 1);
    assert_eq!(sel(&d), Sel::cell(1, 1));
    // Typing replaces, Enter goes down, Tab across; Esc leaves it alone.
    typed(&mut d, "007");
    assert_eq!(text(&d), PEOPLE, "not before it's done");
    assert!(doc(&d).dirty());
    key(&mut d, K::Enter);
    assert_eq!(text(&d), PEOPLE.replace("10", "007"));
    assert_eq!(sel(&d), Sel::cell(2, 1));
    typed(&mut d, "x");
    key(&mut d, K::Escape);
    assert_eq!(text(&d), PEOPLE.replace("10", "007"));
    key(&mut d, K::F2);
    typed(&mut d, "5");
    key(&mut d, K::Tab);
    assert_eq!(text(&d), PEOPLE.replace("10", "007").replace(",9,", ",95,"));
    assert_eq!(sel(&d), Sel::cell(2, 2));
    // Enter after Tab goes back under where it started.
    typed(&mut d, "a, \"b\"");
    key(&mut d, K::Enter);
    assert!(text(&d).contains("bob,95,\"a, \"\"b\"\"\"\n"), "{}", text(&d));
    assert_eq!(sel(&d), Sel::cell(3, 1));
    // A click elsewhere keeps what was typed; so does saving.
    typed(&mut d, "3");
    click(&mut d, 1, 0);
    assert!(text(&d).contains("Cid,3,"), "{}", text(&d));
    typed(&mut d, "Zoe");
    keys(&mut d, K::S, Modifiers::COMMAND);
    assert_eq!(on_disk(&d), text(&d).as_bytes());
    assert!(text(&d).contains("Zoe,007") && !doc(&d).dirty());
    // Undone one by one to what it was; the symbol search never opened.
    for _ in 0..5 {
        undo(&mut d);
    }
    assert_eq!(text(&d), PEOPLE);
    assert!(!doc(&d).history.can_undo());
    keys(&mut d, K::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(text(&d), PEOPLE.replace("10", "007"));
    keys(&mut d, K::Y, Modifiers::COMMAND);
    assert!(text(&d).contains(",95,"));
    assert!(d.app.modal.is_none());
    assert_eq!(d.app.panics, 0);
}

/// Several keys in one frame, as a slow frame gets them, are taken in their
/// order.
#[test]
fn keys_in_one_frame_keep_their_order() {
    let mut d = table("table-order", PEOPLE);
    click(&mut d, 1, 0);
    let t = |s: &str| Event::Text(s.into());
    let none = Modifiers::NONE;
    d.frame(vec![
        t("a"),
        t("b"),
        event(K::Enter, none),
        t("c"),
        event(K::Tab, none),
        event(K::ArrowDown, none),
        t("7"),
        event(K::Enter, none),
        event(K::Z, Modifiers::COMMAND),
        t("8"),
        event(K::S, Modifiers::COMMAND),
    ]);
    frames(&mut d, 14);
    let want = PEOPLE.replace("Ann", "ab").replace("bob", "c");
    let last = text(&d);
    assert!(last.starts_with(&want[..want.find("Cid").unwrap()]), "{last}");
    assert!(last.contains("Cid,8,"), "{last}");
    assert_eq!(on_disk(&d), last.as_bytes());
}

#[test]
fn an_input_method_writes_in_cells() {
    let mut d = table("table-ime", PEOPLE);
    click(&mut d, 1, 0);
    let half = |s: &str| {
        Event::Ime(ImeEvent::Preedit {
            text: s.into(),
            active_range_chars: None,
        })
    };
    d.frame(vec![half("に")]);
    d.frame(vec![half("にほ")]);
    // Enter picks the word: it's the input method's, not the table's.
    d.frame(vec![event(K::Enter, Modifiers::NONE), half("日本")]);
    assert!(doc(&d).table.typing());
    d.frame(vec![Event::Ime(ImeEvent::Commit("日本".into()))]);
    frames(&mut d, 2);
    assert!(doc(&d).table.typing(), "it goes on");
    key(&mut d, K::Enter);
    assert_eq!(text(&d), PEOPLE.replace("Ann", "日本"));
}

/// A cell's text stays put when it's typed in, and the box grows away from it.
#[test]
fn a_cell_being_typed_in_keeps_its_place() {
    let long = "Watch the gap at 298, then the 50-day average";
    let csv = format!("name,price,note\nAnn,312.55,\"{long}\"\nBob,7,x\n");
    let mut d = table("table-place", &csv);
    let place = |d: &mut Driver, s: &str| {
        let all = d.all_texts();
        all.iter()
            .rev()
            .find(|x| x.0 == s)
            .map(|x| x.1)
            .unwrap_or_else(|| panic!("{s}"))
    };
    for (column, s) in [(0, "Ann"), (1, "312.55"), (2, long)] {
        click(&mut d, 1, column);
        let was = place(&mut d, s);
        key(&mut d, K::F2);
        assert!(doc(&d).table.typing());
        let now = place(&mut d, s);
        assert!((now.min - was.min).length() < 1.0, "{s}: {was:?} to {now:?}");
        // More of it: a number's end stays, words' start does.
        typed(&mut d, "00");
        let more = place(&mut d, &format!("{s}00"));
        match column {
            1 => assert!((more.right() - was.right()).abs() < 1.0, "{was:?} to {more:?}"),
            _ => assert!((more.left() - was.left()).abs() < 1.0, "{was:?} to {more:?}"),
        }
        key(&mut d, K::Escape);
        assert!((place(&mut d, s).min - was.min).length() < 1.0);
    }
}

/// The arrow keys bring all of a column into view.
#[test]
fn arrows_show_whole_columns() {
    let head: Vec<String> = (0..30).map(|i| format!("column number {i}")).collect();
    let mut d = table("table-arrows", &format!("{}\n{}\n", head.join(","), "word,".repeat(29)));
    click(&mut d, 1, 0);
    for (k, name) in head.iter().enumerate().skip(1) {
        key(&mut d, K::ArrowRight);
        frames(&mut d, 2);
        let g = &doc(&d).table.grid;
        let (body, r) = (g.body.unwrap(), g.heading(k));
        assert!(
            r.left() >= body.left() - 0.5 && r.right() <= body.right() + 0.5,
            "{k}: {r:?} in {body:?}"
        );
        let name = d.inked().into_iter().find(|x| x.0 == *name).expect("its heading");
        assert!(name.2.contains_rect(name.1.intersect(name.2)) && name.1.right() <= name.2.right() + 0.5);
    }
}

#[test]
fn moving_and_selecting_by_keys() {
    let mut d = table("table-move", "h,k\n1,a\n2,b\n,c\n4,\n5,e\n");
    click(&mut d, 1, 0);
    let (c, s) = (Modifiers::COMMAND, Modifiers::SHIFT);
    for (k, m, want) in [
        (K::ArrowDown, c, (2, 0)),
        (K::ArrowDown, c, (4, 0)),
        (K::ArrowDown, c, (5, 0)),
        (K::ArrowUp, c, (4, 0)),
        (K::Home, c, (0, 0)),
        (K::End, c, (5, 1)),
        (K::Home, Modifiers::NONE, (5, 0)),
        (K::End, Modifiers::NONE, (5, 1)),
        (K::ArrowLeft, Modifiers::NONE, (5, 0)),
        (K::PageUp, Modifiers::NONE, (0, 0)),
    ] {
        keys(&mut d, k, m);
        assert_eq!(sel(&d).at, want, "{k:?} {m:?}");
    }
    click(&mut d, 1, 0);
    keys(&mut d, K::ArrowDown, s);
    keys(&mut d, K::ArrowRight, s);
    let is = sel(&d);
    assert_eq!((is.at, is.to), ((1, 0), (2, 1)));
    // Everything, and only what's there is copied.
    keys(&mut d, K::A, c);
    assert_eq!(sel(&d).whole, Whole::All);
    d.frame(vec![Event::Copy]);
    assert_eq!(d.copied.as_deref(), Some("h\tk\n1\ta\n2\tb\n\tc\n4\t\n5\te"));
    // Shift Tab and Shift Enter go back.
    click(&mut d, 2, 1);
    keys(&mut d, K::Tab, s);
    assert_eq!(sel(&d), Sel::cell(2, 0));
    keys(&mut d, K::Enter, s);
    assert_eq!(sel(&d), Sel::cell(1, 0));
}

#[test]
fn moving_and_selecting_by_mouse() {
    let mut d = table("table-mouse", PEOPLE);
    let (a, b) = (at(&d, 1, 0), at(&d, 3, 1));
    d.drag(a, b);
    frames(&mut d, 2);
    assert_eq!((sel(&d).at, sel(&d).to), ((1, 0), (3, 1)));
    // Numbers selected: what they come to, without the words.
    let t = d.texts();
    for want in ["Sum 1,219", "Average 406.33", "Count 3", "A2"] {
        assert!(t.iter().any(|s| s == want), "{want}: {t:?}");
    }
    d.mods = Modifiers::SHIFT;
    click(&mut d, 2, 2);
    d.mods = Modifiers::NONE;
    assert_eq!((sel(&d).at, sel(&d).to), ((1, 0), (2, 2)));
    // A heading is its column, a number its row, the corner everything.
    let p = at(&d, 0, 1);
    d.click(p);
    frames(&mut d, 2);
    assert_eq!((sel(&d).whole, sel(&d).at.1), (Whole::Columns, 1));
    let body = doc(&d).table.grid.body.unwrap();
    d.click(pos2(body.left() - 10.0, body.top() + 1.5 * ROW_H));
    frames(&mut d, 2);
    assert_eq!((sel(&d).whole, sel(&d).at.0), (Whole::Rows, 2));
    d.click(body.left_top() - vec2(10.0, 10.0));
    frames(&mut d, 2);
    assert_eq!(sel(&d).whole, Whole::All);
    // An edge drags the column wider; a double click fits it again.
    let was = doc(&d).table.grid.width(0);
    let edge = pos2(doc(&d).table.grid.heading(1).left(), body.top() - 10.0);
    d.drag(edge, edge + vec2(80.0, 0.0));
    frames(&mut d, 2);
    assert!((doc(&d).table.grid.width(0) - was - 80.0).abs() < 2.0);
    let edge = edge + vec2(80.0, 0.0);
    frames(&mut d, 30);
    d.click(edge);
    d.click(edge);
    frames(&mut d, 2);
    let fits = doc(&d).table.grid.width(0);
    assert!(fits < was + 2.0, "{was} to {fits}");
    frames(&mut d, 30);
    // A double click types in a cell, where a second one is the text's.
    let p = at(&d, 1, 0);
    d.click(p);
    d.click(p);
    frames(&mut d, 2);
    assert!(doc(&d).table.typing());
    typed(&mut d, "e");
    key(&mut d, K::Enter);
    assert_eq!(text(&d), PEOPLE.replace("Ann", "Anne"));
}

/// A drag past the edge scrolls on.
#[test]
fn a_drag_scrolls_at_the_edges() {
    let rows: String = (0..500).map(|i| format!("{i},x\n")).collect();
    let mut d = table("table-drag", &format!("n,k\n{rows}"));
    let body = doc(&d).table.grid.body.unwrap();
    let a = at(&d, 2, 0);
    d.frame(vec![Event::PointerMoved(a)]);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    d.frame(vec![button(a, true)]);
    let past = pos2(a.x, body.bottom() + 60.0);
    for _ in 0..90 {
        d.frame(vec![Event::PointerMoved(past)]);
    }
    d.frame(vec![button(past, false)]);
    let far = sel(&d).to.0;
    assert!(far > (body.height() / ROW_H) as usize + 10, "{far}");
    assert_eq!(sel(&d).at, (2, 0));
}

#[test]
fn copy_and_paste_blocks() {
    let mut d = table("table-paste", PEOPLE);
    let (a, b) = (at(&d, 1, 0), at(&d, 2, 1));
    d.drag(a, b);
    frames(&mut d, 2);
    d.frame(vec![Event::Copy]);
    assert_eq!(d.copied.as_deref(), Some("Ann\t10\nbob\t9"));
    // Past the end the table grows, in one step.
    click(&mut d, 3, 2);
    paste(&mut d, "Ann\t10\nbob\t\"two\nlines\"\n");
    assert_eq!(
        text(&d),
        PEOPLE.replace("2025-12-31", "Ann,10") + ",,bob,\"two\nlines\"\n"
    );
    assert_eq!((sel(&d).at, sel(&d).to), ((3, 2), (4, 3)));
    undo(&mut d);
    assert_eq!(text(&d), PEOPLE);
    // One cell fills what's selected; a block goes in as often as it fits.
    let (a, b) = (at(&d, 1, 1), at(&d, 3, 1));
    d.drag(a, b);
    frames(&mut d, 2);
    paste(&mut d, "0");
    assert_eq!(
        text(&d),
        "name,qty,day\nAnn,0,2026-01-02\nbob,0,2026-03-01\nCid,0,2025-12-31\n"
    );
    let b = at(&d, 3, 0);
    click(&mut d, 1, 0);
    d.mods = Modifiers::SHIFT;
    d.click(b);
    d.mods = Modifiers::NONE;
    frames(&mut d, 2);
    paste(&mut d, "x\ny\nz");
    assert!(text(&d).contains("\nx,0,") && text(&d).contains("\nz,0,"));
    // Cut, and Delete.
    d.frame(vec![Event::Cut]);
    frames(&mut d, 2);
    assert_eq!(d.copied.as_deref(), Some("x\ny\nz"));
    assert!(text(&d).contains("\n,0,2026-01-02"));
    click(&mut d, 1, 2);
    key(&mut d, K::Delete);
    assert!(text(&d).contains("\n,0,\n"));
    // An empty last row that was copied is still a row.
    click(&mut d, 1, 0);
    keys(&mut d, K::ArrowDown, Modifiers::SHIFT);
    d.frame(vec![Event::Copy]);
    let copied = d.copied.clone().unwrap();
    click(&mut d, 1, 1);
    paste(&mut d, &copied);
    assert!(text(&d).contains("\n,,\n,,2026-03-01"), "{}", text(&d));
}

#[test]
fn rows_and_columns_come_and_go() {
    let mut d = table("table-rows", PEOPLE);
    click(&mut d, 2, 1);
    tool(&mut d, Tool::RowsAbove);
    assert_eq!(text(&d), PEOPLE.replace("bob", ",,\nbob"));
    assert_eq!(sel(&d), Sel::cell(2, 1));
    tool(&mut d, Tool::DeleteRows);
    assert_eq!(text(&d), PEOPLE);
    tool(&mut d, Tool::RowsBelow);
    assert_eq!(text(&d), PEOPLE.replace("Cid", ",,\nCid"));
    undo(&mut d);
    // Nothing goes above the headings.
    let ctx = d.ctx.clone();
    d.app.table_doc_mut().unwrap().go_to_cell(&ctx, "B1");
    assert!(!doc(&d).can(Tool::RowsAbove));
    tool(&mut d, Tool::ColumnsLeft);
    assert!(text(&d).starts_with("name,,qty,day\nAnn,,10,"), "{}", text(&d));
    tool(&mut d, Tool::DeleteColumns);
    assert_eq!(text(&d), PEOPLE);
    tool(&mut d, Tool::ColumnsRight);
    assert!(text(&d).starts_with("name,qty,,day\n"));
    for _ in 0..3 {
        undo(&mut d);
    }
    assert_eq!(text(&d), PEOPLE);
    // The right-click menu does it too.
    let p = at(&d, 3, 0);
    d.right_click(p);
    frames(&mut d, 12);
    assert_eq!(sel(&d), Sel::cell(3, 0));
    press(&mut d, "Delete row");
    assert_eq!(text(&d), PEOPLE[..PEOPLE.find("Cid").unwrap()]);
}

#[test]
fn sorting_moves_the_rows() {
    let mut d = table("table-sort", PEOPLE);
    click(&mut d, 1, 1);
    tool(&mut d, Tool::SortUp);
    assert_eq!(
        text(&d),
        "name,qty,day\nbob,9,2026-03-01\nAnn,10,2026-01-02\nCid,\"1,200\",2025-12-31\n"
    );
    tool(&mut d, Tool::SortDown);
    assert!(text(&d).starts_with("name,qty,day\nCid,"));
    undo(&mut d);
    undo(&mut d);
    assert_eq!(text(&d), PEOPLE);
    // Without headings the first row is one of them.
    tool(&mut d, Tool::Header);
    assert!(!doc(&d).table.header());
    tool(&mut d, Tool::SortUp);
    assert!(text(&d).ends_with("name,qty,day\n"));
}

fn rule(d: &mut Driver, column: usize, with: &str) {
    let ctx = d.ctx.clone();
    let rule = Rule {
        with: with.into(),
        ..Default::default()
    };
    d.app.table_doc_mut().unwrap().set_rule(&ctx, column, rule);
    frames(d, 3);
}

/// A hidden row is never changed or deleted.
#[test]
fn hidden_rows_are_left_alone() {
    const T: &str = "k,v\na1,1\nb1,2\na2,3\nb2,4\na3,5\n";
    let mut d = table("table-hidden", T);
    rule(&mut d, 0, "a");
    let doc_lines = |d: &Driver| doc(d).table.shown(&doc(d).text).lines();
    assert_eq!(doc_lines(&d), 4);
    assert!(d.texts().iter().any(|s| s == "3 of 5 rows"));
    assert_eq!(text(&d), T, "a filter changes nothing");
    assert!(!doc(&d).dirty());
    // Clear, paste, copy and sort.
    let (a, b) = (at(&d, 1, 1), at(&d, 3, 1));
    d.drag(a, b);
    frames(&mut d, 2);
    d.frame(vec![Event::Copy]);
    assert_eq!(d.copied.as_deref(), Some("1\n3\n5"));
    key(&mut d, K::Delete);
    assert_eq!(text(&d), "k,v\na1,\nb1,2\na2,\nb2,4\na3,\n");
    undo(&mut d);
    paste(&mut d, "7\n8\n9");
    assert_eq!(text(&d), "k,v\na1,7\nb1,2\na2,8\nb2,4\na3,9\n");
    tool(&mut d, Tool::SortDown);
    assert_eq!(text(&d), "k,v\na3,9\nb1,2\na2,8\nb2,4\na1,7\n");
    undo(&mut d);
    undo(&mut d);
    // What a paste has left over goes under the last row.
    click(&mut d, 3, 1);
    paste(&mut d, "x\ny");
    assert_eq!(text(&d), "k,v\na1,1\nb1,2\na2,3\nb2,4\na3,x\n,y\n");
    assert_eq!(doc_lines(&d), 5, "and it shows");
    undo(&mut d);
    assert_eq!((text(&d).as_str(), doc_lines(&d)), (T, 4));
    // Everything selected and deleted: only what shows, not the headings.
    keys(&mut d, K::A, Modifiers::COMMAND);
    assert!(!doc(&d).can(Tool::DeleteColumns), "hidden cells would go too");
    tool(&mut d, Tool::DeleteRows);
    assert_eq!(text(&d), "k,v\nb1,2\nb2,4\n");
    undo(&mut d);
    assert_eq!((text(&d).as_str(), doc_lines(&d)), (T, 4));
    // Rows made while it's on show too, and the rest stays hidden.
    click(&mut d, 2, 0);
    tool(&mut d, Tool::RowsBelow);
    assert_eq!(text(&d), T.replace("b2", ",\nb2"));
    assert_eq!(doc_lines(&d), 5);
    tool(&mut d, Tool::ClearFilters);
    assert_eq!(doc_lines(&d), 7);
}

#[test]
fn the_filter_card_works() {
    let mut d = table("table-card", PEOPLE);
    let p = at(&d, 0, 0);
    d.move_to(p);
    frames(&mut d, 12);
    let r = doc(&d).table.grid.heading(0);
    d.click(pos2(r.right() - 13.0, r.center().y));
    frames(&mut d, 12);
    assert!(doc(&d).table.card.is_some());
    // Its search has the keyboard; Enter shows what's found.
    typed(&mut d, "b");
    let t = d.texts();
    assert!(t.iter().any(|s| s == "bob"));
    key(&mut d, K::Enter);
    frames(&mut d, 4);
    assert!(doc(&d).table.card.is_none());
    assert_eq!(doc(&d).rows_shown(), Some((1, 3)));
    assert_eq!(text(&d), PEOPLE);
    // The keys are the table's again.
    click(&mut d, 1, 0);
    typed(&mut d, "Bo");
    key(&mut d, K::Enter);
    assert_eq!(text(&d), PEOPLE.replace("bob", "Bo"));
    // From the bar: a value unticked, and one click clears it.
    tool(&mut d, Tool::ClearFilters);
    assert_eq!(doc(&d).rows_shown(), None);
    click(&mut d, 1, 0);
    press(&mut d, "Filter");
    frames(&mut d, 12);
    press(&mut d, "Cid");
    assert_eq!(doc(&d).rows_shown(), Some((2, 3)));
    key(&mut d, K::Escape);
    frames(&mut d, 4);
    assert!(doc(&d).table.card.is_none());
}

#[test]
fn the_bar_folds_and_remembers() {
    let mut d = table("table-bar", PEOPLE);
    assert!(find(&mut d, "Header row").is_some(), "open at first");
    let open = doc(&d).table.grid.body.unwrap().top();
    click(&mut d, 1, 0);
    typed(&mut d, "Eve");
    let caret = d.app.editor.more_at.left_center() - vec2(14.0, 0.0);
    d.click(caret);
    // It goes up without a jump, and what was being typed is kept.
    let mut last = open;
    for _ in 0..40 {
        d.frame(vec![]);
        let now = doc(&d).table.grid.body.unwrap().top();
        assert!(now <= last + 0.01 && last - now < 14.0, "{last} to {now}");
        last = now;
    }
    assert!((open - last - super::super::table_bar::BAR_H).abs() < 1.0);
    assert!(text(&d).contains("Eve,10"));
    assert_eq!(d.app.store.value("editor_table_bar").as_deref(), Some("folded"));
    d.click(caret);
    frames(&mut d, 40);
    // A click as it starts to open counts too.
    d.app.fold_table_bar();
    frames(&mut d, 40);
    d.app.fold_table_bar();
    let p = at(&d, 2, 1);
    d.click(p);
    assert_eq!(sel(&d).at.1, 1);
    frames(&mut d, 40);
    // A click on a tool leaves the keyboard with the table.
    click(&mut d, 1, 0);
    press(&mut d, "Row");
    press(&mut d, "Insert row below");
    assert_eq!(sel(&d), Sel::cell(2, 0));
    typed(&mut d, "new");
    assert!(doc(&d).table.typing() && d.app.modal.is_none());
    key(&mut d, K::Escape);
    undo(&mut d);
    // To text and back; the cell being typed in is written.
    click(&mut d, 1, 0);
    typed(&mut d, "Joe");
    press(&mut d, "Text");
    assert!(text(&d).contains("Joe,10") && d.app.table_doc().is_none());
    typed(&mut d, "#");
    assert_eq!(text(&d).matches('#').count(), 1, "the text has the keyboard");
    press(&mut d, "Table");
    assert!(d.app.table_doc().is_some());
    keys(&mut d, K::Z, Modifiers::COMMAND);
    keys(&mut d, K::Z, Modifiers::COMMAND);
    keys(&mut d, K::Z, Modifiers::COMMAND);
    assert_eq!(text(&d), PEOPLE);
}

/// Rows and columns have a menu each; Esc gives the cells the keys back.
#[test]
fn rows_and_columns_in_their_menus() {
    let mut d = table("table-menus", PEOPLE);
    d.screen = vec2(1400.0, 900.0);
    frames(&mut d, 40);
    click(&mut d, 1, 0);
    press(&mut d, "Row");
    assert!(find(&mut d, "Insert row above").is_some() && find(&mut d, "Insert column left").is_none());
    key(&mut d, K::Escape);
    frames(&mut d, 4);
    assert!(find(&mut d, "Insert row above").is_none());
    typed(&mut d, "x");
    assert!(doc(&d).table.typing(), "the cells have the keys");
    key(&mut d, K::Escape);
    press(&mut d, "Row");
    press(&mut d, "Delete row");
    assert!(!text(&d).contains("Ann"));
    undo(&mut d);
    press(&mut d, "Column");
    press(&mut d, "Insert column right");
    assert!(text(&d).starts_with("name,,qty,day\n"), "{}", text(&d));
    press(&mut d, "Column");
    press(&mut d, "Delete column");
    assert_eq!(text(&d), PEOPLE);
    // In the narrowest bar they share one, and Filter is still there.
    d.app.editor.table_bar = Some(true);
    d.screen = vec2(620.0, 700.0);
    frames(&mut d, 40);
    assert!(find(&mut d, "Row").is_none());
    // (The bar's, not a tab's icon over it.)
    let bar = doc(&d).table.grid.body.unwrap().top() - HEAD_H - 40.0;
    let funnel = |d: &mut Driver| {
        let all = d.all_texts();
        let here = |x: &&(String, egui::Rect)| x.0 == ph::FUNNEL && x.1.top() > bar;
        all.iter().find(here).map(|x| x.1.center())
    };
    let p = funnel(&mut d).expect("Filter");
    click(&mut d, 1, 0);
    d.click(p);
    frames(&mut d, 4);
    assert!(doc(&d).table.card.is_some());
    assert_eq!(d.app.panics, 0);
}

/// With no breadcrumbs, the tab says which folder a table is in.
#[test]
fn a_tables_tab_names_its_folder() {
    let mut d = table("table-folder", PEOPLE);
    let dir = d.app.scripts_dir().join("old");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.csv"), PEOPLE).unwrap();
    d.app.open_in_editor("old/t.csv");
    frames(&mut d, 40);
    assert!(find(&mut d, "old/t.csv").is_none());
    let p = find(&mut d, "t.csv").unwrap();
    d.move_to(p);
    frames(&mut d, 90);
    assert!(find(&mut d, "old/t.csv").is_some());
}

/// Find is a row between the tools and the headings: it slides, leaves no
/// gap, and is where it was when the file shows as text.
#[test]
fn find_slides_open_in_a_row_of_its_own() {
    use super::super::table_bar::BAR_H;
    let mut d = table("table-find-row", PEOPLE);
    d.screen = vec2(1500.0, 900.0);
    frames(&mut d, 40);
    let top = |d: &Driver| doc(d).table.grid.body.unwrap().top();
    // Runs until it's still; never a jump on the way.
    let slide = |d: &mut Driver| {
        let mut last = top(d);
        for _ in 0..45 {
            d.frame(vec![]);
            assert!((top(d) - last).abs() < 14.0, "{last} to {}", top(d));
            last = top(d);
        }
        last
    };
    let y = |d: &mut Driver, s: &str| find(d, s).unwrap_or_else(|| panic!("{s}")).y;
    let shut = top(&d);
    let tools = y(&mut d, "Header row");
    // The headings are right under the tools.
    assert!((shut - HEAD_H - (tools + BAR_H / 2.0)).abs() < 1.5);
    click(&mut d, 1, 0);
    d.frame(vec![event(K::F, Modifiers::COMMAND)]);
    assert!((slide(&mut d) - shut - BAR_H).abs() < 1.0);
    typed(&mut d, "b");
    // Replace is in the same row when there's room.
    let (k, m) = replace_keys();
    d.frame(vec![event(k, m)]);
    assert!((slide(&mut d) - shut - BAR_H).abs() < 1.0);
    let row = y(&mut d, "Replace all");
    assert!((row - tools - BAR_H).abs() < 1.5, "{row} under {tools}");
    // As text: the same row, at the same place.
    press(&mut d, "Text");
    frames(&mut d, 40);
    assert!((y(&mut d, "Replace all") - row).abs() < 0.5 && (y(&mut d, "Header row") - tools).abs() < 0.5);
    press(&mut d, "Table");
    // Where there isn't, in a second one.
    d.screen = vec2(760.0, 900.0);
    frames(&mut d, 40);
    assert!((top(&d) - shut - 2.0 * BAR_H).abs() < 1.0);
    // Esc shuts it, and the cells have the keys.
    let p = field(&d, Field::Find);
    d.ctx.clone().memory_mut(|m| m.request_focus(p));
    frames(&mut d, 2);
    d.frame(vec![event(K::Escape, Modifiers::NONE)]);
    assert!((slide(&mut d) - shut).abs() < 1.0);
    typed(&mut d, "z");
    assert!(doc(&d).table.typing());
    key(&mut d, K::Escape);
    // Go to cell is one too.
    let (k, m) = go_to_keys();
    d.frame(vec![event(k, m)]);
    assert!((slide(&mut d) - shut - BAR_H).abs() < 1.0);
    assert_eq!(d.app.panics, 0);
}

#[test]
fn find_and_replace_in_cells() {
    let mut d = table("table-find", "k,v\nab,1\nb,ab\nc,\"ab,ab\"\n");
    click(&mut d, 1, 0);
    keys(&mut d, K::F, Modifiers::COMMAND);
    typed(&mut d, "ab");
    frames(&mut d, 30);
    assert_eq!(sel(&d), Sel::cell(1, 0));
    assert!(d.texts().iter().any(|s| s == "1 of 3"), "{:?}", d.texts());
    key(&mut d, K::Enter);
    assert_eq!(sel(&d), Sel::cell(2, 1));
    // Only cells that show.
    rule(&mut d, 0, "c");
    assert!(d.texts().iter().any(|s| s.ends_with(" of 1")));
    tool(&mut d, Tool::ClearFilters);
    let (k, m) = replace_keys();
    keys(&mut d, k, m);
    frames(&mut d, 30);
    typed(&mut d, "x");
    press(&mut d, "Replace all");
    assert_eq!(text(&d), "k,v\nx,1\nb,x\nc,\"x,x\"\n");
    undo(&mut d);
    assert_eq!(text(&d), "k,v\nab,1\nb,ab\nc,\"ab,ab\"\n");
    let (k, m) = go_to_keys();
    keys(&mut d, k, m);
    typed(&mut d, "b3");
    key(&mut d, K::Enter);
    assert_eq!(sel(&d), Sel::cell(2, 1));
    key(&mut d, K::Escape);
    typed(&mut d, "9");
    key(&mut d, K::Enter);
    assert!(text(&d).contains("b,9\n"), "{}", text(&d));
}

/// Changed on disk, gone from it, or left with a cell open.
#[test]
fn nothing_is_lost_or_written_over() {
    let mut d = table("table-outside", PEOPLE);
    let path = d.app.scripts_dir().join("t.csv");
    let write = |s: &str| {
        // (A file written twice in one tick of the clock looks the same.)
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, s).unwrap();
    };
    click(&mut d, 3, 2);
    write("k,v\n1,2\n");
    frames(&mut d, 3);
    assert_eq!(text(&d), "k,v\n1,2\n");
    assert_eq!(sel(&d), Sel::cell(1, 1), "inside what's left");
    // Typing in a cell: it's kept, and saving asks before it replaces.
    typed(&mut d, "mine");
    write("k,v\n1,theirs\n");
    frames(&mut d, 3);
    assert!(doc(&d).table.typing());
    keys(&mut d, K::S, Modifiers::COMMAND);
    assert_eq!(on_disk(&d), b"k,v\n1,theirs\n");
    assert!(doc(&d).dirty() && text(&d) == "k,v\n1,mine\n");
    keys(&mut d, K::S, Modifiers::COMMAND);
    assert_eq!(on_disk(&d), b"k,v\n1,mine\n");
    // Gone: what's open stays, and saving makes it again.
    std::fs::remove_file(&path).unwrap();
    click(&mut d, 1, 0);
    typed(&mut d, "5");
    keys(&mut d, K::S, Modifiers::COMMAND);
    assert_eq!(on_disk(&d), b"k,v\n5,mine\n");
    // Another file, then back.
    typed(&mut d, "6");
    std::fs::write(d.app.scripts_dir().join("u.csv"), "").unwrap();
    d.app.open_in_editor("u.csv");
    frames(&mut d, 3);
    assert!(d.app.editor.docs[0].text.contains("6,mine"));
    // An empty file is a table to write in.
    let p = at(&d, 1, 0);
    d.click(p);
    frames(&mut d, 2);
    typed(&mut d, "first");
    assert!(d.app.editor.docs[1].dirty());
    d.app.close_or_ask(1);
    assert!(d.app.editor_asks(), "a cell being typed in is a change");
    assert_eq!(d.app.panics, 0);
}

/// The agent writes the file that's open as a table.
#[test]
fn the_agent_never_writes_over_a_cell() {
    let mut d = table("table-agent", PEOPLE);
    let path = d.app.scripts_dir().join("t.csv");
    let theirs = PEOPLE.replace("bob", "Bea");
    let write = |d: &mut Driver, id: &str, s: &str| {
        d.app.typing_call(0, id, "Bash", &serde_json::json!({"command": "…"}));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, s).unwrap();
        d.app.typing_answer(0, id, false);
    };
    // With nothing of the user's in it, it's shown and then a table again.
    click(&mut d, 3, 2);
    write(&mut d, "one", &theirs);
    frames(&mut d, 2);
    d.frame(vec![Event::Text("z".into()), event(K::Enter, Modifiers::NONE)]);
    frames(&mut d, 300);
    assert!(d.app.typing.now.is_none() && d.app.table_doc().is_some());
    assert_eq!(text(&d), theirs, "nothing typed meanwhile went in");
    d.app.modal = None;
    // In the middle of a cell: it's kept, and saving asks first.
    click(&mut d, 1, 0);
    typed(&mut d, "mine");
    write(&mut d, "two", PEOPLE);
    frames(&mut d, 300);
    assert_eq!(on_disk(&d), PEOPLE.as_bytes());
    keys(&mut d, K::S, Modifiers::COMMAND);
    assert_eq!(on_disk(&d), PEOPLE.as_bytes(), "asked before it's replaced");
    assert_eq!(text(&d), theirs.replace("Ann", "mine"));
    assert!(doc(&d).dirty());
    assert_eq!(d.app.panics, 0);
}

/// Opened and saved, a file is what it was.
#[test]
fn a_file_saved_unchanged_is_the_same() {
    let name = "table-same";
    let bytes: [&[u8]; 5] = [
        b"\xEF\xBB\xBFsep=;\r\na;\"b\"\n\n 007;1.50\r1e5;long;row",
        b"\xFF\xFEa\0,\0b\0\n\0",
        b"Jos\xE9,\"1,5\"\r\n",
        b"\"open,1\n2,3\n",
        b"",
    ];
    let mut d = editor_with(name, &[("a.csv", "x\n")]);
    for (i, b) in bytes.iter().enumerate() {
        let f = format!("f{i}.csv");
        std::fs::write(d.app.scripts_dir().join(&f), b).unwrap();
        d.app.open_in_editor(&f);
        frames(&mut d, 3);
        d.app.save_script();
        assert_eq!(on_disk(&d), *b, "{i}");
        // A cell changed and changed back.
        click(&mut d, 1, 0);
        typed(&mut d, "₹");
        key(&mut d, K::Enter);
        undo(&mut d);
        d.app.save_script();
        assert_eq!(on_disk(&d), *b, "{i}, undone");
    }
}

/// The stills show what they're named for.
#[test]
fn the_stills_open() {
    let all = [
        "table",
        "table:folded",
        "table:select",
        "table:edit",
        "table:filter",
        "table:find",
        "table:replace",
    ];
    for what in all {
        let mut d = Driver::new(&format!("still-{}", what.replace(':', "-")));
        d.app.open_still(what);
        frames(&mut d, 60);
        let t = &doc(&d).table;
        assert_eq!(t.typing(), what == "table:edit", "{what}");
        assert_eq!(t.card.is_some(), what == "table:filter", "{what}");
        assert_eq!(t.grid.sel.single(), what != "table:select", "{what}");
        assert_eq!(d.app.table_bar_open(), what != "table:folded", "{what}");
        let find = d.app.editor.find().unwrap();
        assert_eq!(find.bar.is_some(), what == "table:find" || what == "table:replace");
        assert_eq!(find.replacing, what == "table:replace");
    }
}

/// A file big enough for its work to have a thread of its own: edits, sorts
/// and undo come out the same, and keys pressed meanwhile wait.
#[test]
fn big_files_work_on_a_thread() {
    let rows = 60_000;
    let mut t = String::from("id,name,price\n");
    for i in 0..rows {
        let k = (i * 7919) % rows;
        t += &format!("{k},name {k},{}.50\n", k % 977);
    }
    assert!(t.len() > BIG);
    let mut d = table("table-big", &t);
    let ready = |a: &App| a.table_doc().is_some_and(|d| !d.table.busy() && !d.table.part);
    d.wait(ready);
    click(&mut d, 1, 0);
    let ctx = d.ctx.clone();
    d.app.table_doc_mut().unwrap().use_tool(&ctx, Tool::SortUp);
    assert!(doc(&d).table.busy());
    d.frame(vec![Event::Text("first".into()), event(K::Enter, Modifiers::NONE)]);
    d.wait(ready);
    frames(&mut d, 4);
    let now = text(&d);
    assert!(
        now.starts_with("id,name,price\nfirst,name 0,0.50\n1,name 1,1.50\n"),
        "{}",
        &now[..60]
    );
    undo(&mut d);
    undo(&mut d);
    d.wait(ready);
    assert!(text(&d) == t, "undone");
    // Saving waits for what's under way.
    d.app.table_doc_mut().unwrap().use_tool(&ctx, Tool::ColumnsLeft);
    assert!(doc(&d).table.busy());
    d.app.save_script();
    assert!(on_disk(&d).starts_with(b",id,name,price\n,"));
    undo(&mut d);
    d.wait(ready);
    rule(&mut d, 1, "name 1234");
    d.wait(ready);
    assert_eq!(doc(&d).rows_shown().map(|x| x.0), Some(11));
    assert_eq!(d.app.panics, 0);
}

/// What it costs, for the report: `cargo test -p opentern -- --ignored
/// table_speed --nocapture`.
#[test]
#[ignore]
fn table_speed() {
    let rows = 1_000_000usize;
    let mut t = String::with_capacity(90_000_000);
    t += "id,name,price,qty,day,a,b,c,d,e\n";
    for i in 0..rows {
        use std::fmt::Write;
        let k = (i * 7919) % rows;
        let _ = writeln!(
            t,
            "{k},name {k},{}.50,{},2026-{:02}-{:02},alpha,beta,{},x,{}",
            k % 977,
            k % 13,
            1 + k % 12,
            1 + k % 28,
            i % 100,
            i % 7
        );
    }
    println!("{} MB", t.len() / 1_000_000);
    let mut d = editor_with("table-speed", &[("small.csv", "a,b\n1,2\n")]);
    d.app.editor.show_files(false);
    std::fs::write(d.app.scripts_dir().join("big.csv"), &t).unwrap();
    let now = std::time::Instant::now;
    let ready = |a: &App| {
        a.table_doc()
            .is_some_and(|d| !d.table.busy() && !d.table.part && !d.table.grid.waiting())
    };
    let memory = || {
        let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let l = s.lines().find(|l| l.starts_with("VmRSS")).unwrap_or("").to_string();
        l.split_whitespace()
            .nth(1)
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0)
            / 1000
    };
    let before = memory();
    // The longest frame, and how long until it's done.
    let run = |d: &mut Driver, what: &str| {
        let start = now();
        let mut worst = 0.0f64;
        let mut n = 0;
        while n < 5 {
            let f = now();
            d.frame(vec![]);
            worst = worst.max(f.elapsed().as_secs_f64() * 1e3);
            n = if ready(&d.app) { n + 1 } else { 0 };
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        println!(
            "{what:<28} {:>6.0} ms in all, longest frame {worst:>5.0} ms, {} MB",
            start.elapsed().as_secs_f64() * 1e3 - 20.0,
            memory().saturating_sub(before)
        );
    };
    let s = now();
    d.app.open_in_editor("big.csv");
    println!("read from disk {:.0} ms", s.elapsed().as_secs_f64() * 1e3);
    run(&mut d, "open");
    let timed = |d: &mut Driver, what: &str| {
        let mut all: Vec<f64> = (0..40).map(|_| d.timed(1.0 / 60.0, 1.0)[0]).collect();
        all.sort_by(f64::total_cmp);
        println!("{what:<28} middle {:.1} ms, longest {:.1} ms", all[20], all[39]);
    };
    timed(&mut d, "a frame");
    let step = |d: &mut Driver, what: &str, events: Vec<Event>| {
        let s = now();
        d.frame(events);
        println!("{what:<28} its frame {:>5.0} ms", s.elapsed().as_secs_f64() * 1e3);
        run(d, what);
    };
    click(&mut d, 1, 0);
    step(&mut d, "to the end", vec![event(K::End, Modifiers::COMMAND)]);
    timed(&mut d, "a frame at the end");
    step(
        &mut d,
        "Ctrl Up over a column",
        vec![event(K::ArrowUp, Modifiers::COMMAND)],
    );
    for k in 0..3 {
        d.frame(vec![Event::Text("hello".into())]);
        step(
            &mut d,
            &format!("write a cell ({k})"),
            vec![event(K::Enter, Modifiers::NONE)],
        );
    }
    step(&mut d, "undo a cell", vec![event(K::Z, Modifiers::COMMAND)]);
    let ctx = d.ctx.clone();
    for (what, t) in [
        ("sort", Tool::SortUp),
        ("insert a row", Tool::RowsAbove),
        ("insert a column", Tool::ColumnsLeft),
        ("delete a column", Tool::DeleteColumns),
    ] {
        let s = now();
        d.app.table_doc_mut().unwrap().use_tool(&ctx, t);
        println!("{what:<28} starts in {:>5.0} ms", s.elapsed().as_secs_f64() * 1e3);
        run(&mut d, what);
    }
    for k in 0..4 {
        step(&mut d, &format!("undo {k}"), vec![event(K::Z, Modifiers::COMMAND)]);
    }
    rule_now(&mut d, 1, "77");
    run(&mut d, "filter");
    keys(&mut d, K::A, Modifiers::COMMAND);
    run(&mut d, "select all, filtered");
    tool_now(&mut d, Tool::ClearFilters);
    run(&mut d, "clear the filter");
    keys(&mut d, K::A, Modifiers::COMMAND);
    d.wait(|a| a.table_doc().is_some_and(|d| d.table.stats.got.is_some()));
    run(&mut d, "select all");
    step(&mut d, "copy it all", vec![Event::Copy]);
    step(&mut d, "clear it all", vec![event(K::Delete, Modifiers::NONE)]);
    step(&mut d, "undo that", vec![event(K::Z, Modifiers::COMMAND)]);
    let s = now();
    d.app.save_script();
    println!("save {:.0} ms", s.elapsed().as_secs_f64() * 1e3);
}

fn rule_now(d: &mut Driver, column: usize, with: &str) {
    let ctx = d.ctx.clone();
    let rule = Rule {
        with: with.into(),
        ..Default::default()
    };
    d.app.table_doc_mut().unwrap().set_rule(&ctx, column, rule);
}

fn tool_now(d: &mut Driver, t: Tool) {
    let ctx = d.ctx.clone();
    d.app.table_doc_mut().unwrap().use_tool(&ctx, t);
}

/// Pictures to look at, not a check: `TABLE_PICTURES=<folder>`.
#[test]
#[ignore]
fn table_pictures() {
    let Ok(to) = std::env::var("TABLE_PICTURES") else {
        return;
    };
    let to = std::path::PathBuf::from(to);
    std::fs::create_dir_all(&to).unwrap();
    for theme in ["Midnight", "Daylight"] {
        let mut d = editor_with(&format!("table-pictures-{theme}"), &[("holdings.csv", &made_up())]);
        let ctx = d.ctx.clone();
        d.app.set_theme(&ctx, theme);
        d.app.layout.panel_h = 620.0;
        d.app.editor.show_files(false);
        frames(&mut d, 80);
        let name = theme.to_lowercase();
        let shot = |d: &mut Driver, what: &str| {
            frames(d, 40);
            d.picture(&to.join(format!("{what}-{name}.png")), 1.5);
        };
        click(&mut d, 3, 1);
        d.move_to(pos2(5.0, 5.0));
        shot(&mut d, "1-bar-open");
        let (a, b) = (at(&d, 2, 3), at(&d, 9, 5));
        d.drag(a, b);
        d.move_to(pos2(5.0, 5.0));
        shot(&mut d, "2-selection");
        d.app.fold_table_bar();
        shot(&mut d, "3-folded");
        d.app.fold_table_bar();
        frames(&mut d, 40);
        click(&mut d, 3, 7);
        key(&mut d, K::F2);
        shot(&mut d, "4-cell-edited");
        key(&mut d, K::Escape);
        click(&mut d, 1, 2);
        d.app.filter_here(&ctx);
        shot(&mut d, "5-filter-open");
        press(&mut d, "Technology");
        press(&mut d, "Energy");
        shot(&mut d, "6-filter-ticked");
        key(&mut d, K::Escape);
        shot(&mut d, "7-filtered");
        tool(&mut d, Tool::ClearFilters);
        let p = at(&d, 4, 1);
        d.right_click(p);
        shot(&mut d, "8-menu");
        key(&mut d, K::Escape);
        keys(&mut d, K::F, Modifiers::COMMAND);
        typed(&mut d, "Technology");
        shot(&mut d, "9-find");
        let (k, m) = replace_keys();
        keys(&mut d, k, m);
        shot(&mut d, "11-find-replace");
        press(&mut d, "Text");
        shot(&mut d, "13-text-find");
        press(&mut d, "Table");
        let field = field(&d, Field::Find);
        ctx.memory_mut(|m| m.request_focus(field));
        frames(&mut d, 2);
        key(&mut d, K::Escape);
        frames(&mut d, 40);
        press(&mut d, "Row");
        shot(&mut d, "12-row-menu");
        key(&mut d, K::Escape);
        d.screen = vec2(620.0, 700.0);
        d.app.layout.panel_h = 420.0;
        shot(&mut d, "10-narrow");
        let (k, m) = replace_keys();
        keys(&mut d, k, m);
        typed(&mut d, "Tech");
        shot(&mut d, "14-narrow-find-replace");
    }
}
