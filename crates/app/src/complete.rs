//! Completions in the Script Editor: as you type a name, the built-ins of
//! the script's language that start with it (Pine's from the engine itself,
//! the documented API for Luau, JavaScript and TypeScript), keywords, and
//! the names already in the file. Nothing is offered inside a comment or a
//! string.

use crate::scripting::Lang;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A name used in this file (offered first: it's most often wanted).
    Name,
    Function,
    Value,
    Keyword,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub label: String,
    /// A function's parameters, shown beside it: `(source, length)`.
    pub detail: String,
    pub kind: Kind,
}

/// The list under the cursor.
#[derive(Clone, Debug)]
pub struct Popup {
    /// Where the word being completed starts (a char index), and the cursor
    /// it was made for.
    pub start: usize,
    pub at: usize,
    pub items: Vec<Item>,
    pub sel: usize,
}

/// At most this many suggestions.
const MAX: usize = 40;

/// The word ending at `cursor` (a char index): where it starts, and the
/// word (dots included, so `ta.s` finds `ta.sma`).
pub fn word_at(text: &str, cursor: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = text.chars().take(cursor).collect();
    let mut start = chars.len();
    while start > 0 && (chars[start - 1].is_alphanumeric() || matches!(chars[start - 1], '_' | '.')) {
        start -= 1;
    }
    let word: String = chars[start..].iter().collect();
    (!word.is_empty() && !word.starts_with(|c: char| c.is_ascii_digit() || c == '.')).then_some((start, word))
}

/// Whether the cursor sits in a comment or a string on its line.
fn quiet(line: &str, lang: Lang) -> bool {
    let comment = match lang {
        Lang::Python => "#",
        Lang::Luau => "--",
        _ => "//",
    };
    let mut quote: Option<char> = None;
    let mut prev = '\0';
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q && prev != '\\' => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' || (c == '`' && matches!(lang, Lang::Js | Lang::Ts)) => quote = Some(c),
            None if line[i..].starts_with(comment) => return true,
            None => {}
        }
        prev = c;
    }
    quote.is_some()
}

/// What to offer at `cursor`, or nothing. A word of two letters (or a
/// namespace and its dot) opens the list; `forced` (Ctrl+Space) opens it
/// for one letter too.
pub fn suggest(text: &str, cursor: usize, lang: Lang, forced: bool) -> Option<Popup> {
    let (start, word) = word_at(text, cursor)?;
    if word.chars().count() < 2 && !forced {
        return None;
    }
    let line_start = text
        .chars()
        .take(start)
        .collect::<String>()
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let before: String = text.chars().take(cursor).collect();
    if quiet(&before[line_start..], lang) {
        return None;
    }
    let lower = word.to_lowercase();
    let mut items: Vec<Item> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // Names in this file, then the language's own.
    for name in names_in(text, start) {
        if name.to_lowercase().starts_with(&lower) && name != word && seen.insert(name.clone()) {
            items.push(Item {
                label: name,
                detail: String::new(),
                kind: Kind::Name,
            });
        }
    }
    for it in builtins(lang) {
        if it.label.to_lowercase().starts_with(&lower) && it.label != word && seen.insert(it.label.clone()) {
            items.push(it.clone());
        }
    }
    // The case typed first, then this file's names, then the shortest.
    items.sort_by(|a, b| {
        let case = |i: &Item| !i.label.starts_with(&word);
        (case(a), a.kind, a.label.len(), &a.label).cmp(&(case(b), b.kind, b.label.len(), &b.label))
    });
    items.truncate(MAX);
    (!items.is_empty()).then_some(Popup {
        start,
        at: cursor,
        items,
        sel: 0,
    })
}

/// The names used in the file (three letters or more), leaving out the
/// one being typed.
fn names_in(text: &str, start: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut from = 0;
    let mut in_word = false;
    for (i, c) in text.chars().chain(std::iter::once(' ')).enumerate() {
        if c.is_alphanumeric() || c == '_' {
            if !in_word {
                from = i;
                in_word = true;
            }
            word.push(c);
            continue;
        }
        if in_word {
            // The word being typed isn't a suggestion for itself.
            let typed = from == start;
            if !typed && word.chars().count() >= 3 && !word.starts_with(|c: char| c.is_ascii_digit()) {
                out.push(std::mem::take(&mut word));
            }
            word.clear();
            in_word = false;
        }
    }
    out
}

fn func(label: &str, params: &str) -> Item {
    Item {
        label: label.to_string(),
        detail: format!("({params})"),
        kind: Kind::Function,
    }
}

fn value(label: &str) -> Item {
    Item {
        label: label.to_string(),
        detail: String::new(),
        kind: Kind::Value,
    }
}

fn keyword(label: &str) -> Item {
    Item {
        label: label.to_string(),
        detail: String::new(),
        kind: Kind::Keyword,
    }
}

/// The language's built-ins and keywords (made once).
fn builtins(lang: Lang) -> &'static [Item] {
    static PINE: OnceLock<Vec<Item>> = OnceLock::new();
    static PYTHON: OnceLock<Vec<Item>> = OnceLock::new();
    static LUAU: OnceLock<Vec<Item>> = OnceLock::new();
    static JS: OnceLock<Vec<Item>> = OnceLock::new();
    match lang {
        Lang::Pine => PINE.get_or_init(|| {
            let mut v: Vec<Item> = opentern_pine::completions()
                .into_iter()
                .map(|c| match c.params {
                    Some(p) => func(&c.name, &p.join(", ")),
                    None => value(&c.name),
                })
                .collect();
            for k in [
                "if", "else", "for", "while", "switch", "var", "varip", "import", "export", "method", "type", "enum",
                "true", "false", "and", "or", "not", "to", "by", "in", "continue", "break", "int", "float", "bool",
                "string", "color", "series", "simple", "const",
            ] {
                v.push(keyword(k));
            }
            v
        }),
        Lang::Python => PYTHON.get_or_init(|| {
            [
                "and", "as", "assert", "break", "class", "continue", "def", "elif", "else", "except", "False",
                "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "None", "nonlocal", "not",
                "or", "pass", "raise", "return", "True", "try", "while", "with", "yield", "print", "range", "len",
                "self",
            ]
            .iter()
            .map(|k| keyword(k))
            .collect()
        }),
        Lang::Luau => LUAU.get_or_init(|| {
            let mut v = in_process_api();
            for k in [
                "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local", "nil",
                "not", "or", "repeat", "return", "then", "true", "until", "while", "on_bar", "print",
            ] {
                v.push(keyword(k));
            }
            v
        }),
        Lang::Js | Lang::Ts => JS.get_or_init(|| {
            let mut v = in_process_api();
            for k in [
                "const",
                "let",
                "var",
                "function",
                "return",
                "if",
                "else",
                "for",
                "while",
                "break",
                "continue",
                "true",
                "false",
                "null",
                "undefined",
                "new",
                "typeof",
                "of",
                "in",
                "number",
                "string",
                "boolean",
                "onBar",
                "Math",
            ] {
                v.push(keyword(k));
            }
            v
        }),
        Lang::Text | Lang::Markdown | Lang::Csv | Lang::Image => &[],
    }
}

/// Luau, JavaScript and TypeScript share one API (`docs/scripting.md`).
fn in_process_api() -> Vec<Item> {
    let mut v = vec![
        func("indicator", "title, { overlay, shorttitle, precision }"),
        func(
            "strategy",
            "title, { overlay, initial_capital, default_qty_type, default_qty_value, … }",
        ),
        func("input.int", "title, default, { min, max, group }"),
        func("input.float", "title, default, { min, max, step, group }"),
        func("input.bool", "title, default"),
        func("input.string", "title, default, { options }"),
        func("input.source", "title, \"close\""),
        func("input.color", "title, \"#2962FF\""),
        func("hline", "title, price, { color, style }"),
        func("plot", "value, title, { color, style, linewidth }"),
        func("bgcolor", "color"),
        func("barcolor", "color"),
        func("alert", "message"),
        func("log", "…"),
        func("na", "x"),
        func("nz", "x, replacement"),
        func("close", "n"),
        func("open", "n"),
        func("high", "n"),
        func("low", "n"),
        func("volume", "n"),
        func("time", "n"),
        func("color.new", "color, transparency"),
        func("color.rgb", "r, g, b, transparency"),
        func("strategy.entry", "id, direction, { qty, limit, stop, comment }"),
        func("strategy.order", "id, direction, { qty, limit, stop, comment }"),
        func("strategy.exit", "id, from_entry, { qty, profit, loss, limit, stop, … }"),
        func("strategy.close", "id, { comment, qty, qty_percent, immediately }"),
        func("strategy.close_all", ""),
        func("strategy.cancel", "id"),
        func("strategy.cancel_all", ""),
        value("strategy.long"),
        value("strategy.short"),
        value("state"),
        value("syminfo.ticker"),
        value("syminfo.tickerid"),
        value("syminfo.mintick"),
        value("syminfo.currency"),
        value("syminfo.type"),
        value("syminfo.timezone"),
    ];
    for f in [
        "position_size",
        "position_avg_price",
        "equity",
        "openprofit",
        "netprofit",
        "initial_capital",
        "opentrades",
        "closedtrades",
        "wintrades",
        "losstrades",
    ] {
        v.push(func(&format!("strategy.{f}"), ""));
    }
    for (name, args) in opentern_script::host::TA {
        let params = match *args {
            0 => "",
            1 => "length",
            _ => "source, length",
        };
        v.push(func(&format!("ta.{name}"), params));
    }
    for (name, params) in [
        ("tr", ""),
        ("atr", "length"),
        ("sar", "start, inc, max"),
        ("stoch", "source, high, low, length"),
        ("crossover", "a, b"),
        ("crossunder", "a, b"),
        ("cross", "a, b"),
        ("prev", "x, n"),
        ("macd", "src, fast, slow, signal"),
        ("bb", "src, length, mult"),
        ("dmi", "length, smoothing"),
        ("supertrend", "factor, atrPeriod"),
    ] {
        v.retain(|i| i.label != format!("ta.{name}"));
        v.push(func(&format!("ta.{name}"), params));
    }
    for c in opentern_pine::completions() {
        if c.name.starts_with("color.") && c.params.is_none() {
            v.push(value(&c.name));
        }
    }
    for b in [
        "time",
        "open",
        "high",
        "low",
        "close",
        "volume",
        "hl2",
        "hlc3",
        "ohlc4",
        "hlcc4",
        "index",
        "is_last",
        "is_forming",
        "is_new_session",
    ] {
        v.push(value(&format!("bar.{b}")));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(p: &Popup) -> Vec<&str> {
        p.items.iter().map(|i| i.label.as_str()).collect()
    }

    #[test]
    fn pine_offers_built_ins_and_the_files_names() {
        let src = "//@version=6\nindicator(\"x\")\nfastLen = input.int(9)\nplot(ta.sm";
        let p = suggest(src, src.chars().count(), Lang::Pine, false).expect("a list");
        assert_eq!(p.start, src.chars().count() - 5, "the whole of ta.sm");
        assert_eq!(p.items[0].label, "ta.sma");
        assert!(p.items[0].detail.contains("length"), "{:?}", p.items[0]);
        // The file's own names come before the language's.
        let src = "fastLen = 9\nslowLen = 21\nplot(fa";
        let p = suggest(src, src.chars().count(), Lang::Pine, false).unwrap();
        assert_eq!(labels(&p)[0], "fastLen");
        assert!(labels(&p).contains(&"false"));
    }

    #[test]
    fn quiet_in_comments_strings_and_on_one_letter() {
        let pine = |s: &str| suggest(s, s.chars().count(), Lang::Pine, false);
        assert!(pine("// ta.sm").is_none());
        assert!(pine("x = \"ta.sm").is_none());
        assert!(pine("x = t").is_none(), "one letter waits");
        assert!(suggest("x = t", 5, Lang::Pine, true).is_some(), "unless asked");
        assert!(pine("x = 12").is_none(), "numbers aren't names");
        // A closed string doesn't silence what follows it.
        assert!(pine("x = \"a\" + ta.sm").is_some());
        let luau = "-- ta.sm";
        assert!(suggest(luau, luau.chars().count(), Lang::Luau, false).is_none());
    }

    #[test]
    fn luau_and_js_offer_the_shared_api() {
        let src = "local f = ta.cross";
        let p = suggest(src, src.chars().count(), Lang::Luau, false).unwrap();
        assert_eq!(labels(&p), ["ta.crossover", "ta.crossunder"]);
        let src = "const m = ta.";
        let p = suggest(src, src.chars().count(), Lang::Ts, false).unwrap();
        assert!(labels(&p).contains(&"ta.macd"));
        let src = "strategy.ent";
        let p = suggest(src, src.chars().count(), Lang::Js, false).unwrap();
        assert_eq!(labels(&p), ["strategy.entry"]);
    }
}
