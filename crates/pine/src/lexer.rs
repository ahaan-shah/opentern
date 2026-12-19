//! Turns Pine source into logical lines of tokens with their indentation.
//! A statement may wrap: inside brackets, after an operator or comma, or
//! on lines indented by something other than a multiple of four (Pine's
//! rule); wrapped lines are joined.

use crate::Error;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    /// 0xRRGGBBAA
    Color(u32),
    Op(&'static str),
}

#[derive(Clone, Debug)]
pub struct Line {
    pub indent: usize,
    pub toks: Vec<Tok>,
    /// 1-based source line where the statement starts.
    pub line: usize,
}

const OPS: [&str; 30] = [
    ":=", "+=", "-=", "*=", "/=", "%=", "==", "!=", "<=", ">=", "=>", "=", "<", ">", "+", "-", "*", "/", "%", "?", ":",
    ",", "(", ")", "[", "]", ".", "!", "{", "}",
];

fn lex_line(s: &str, line: usize) -> Result<Vec<Tok>, Error> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '/' && c.get(i + 1) == Some(&'/') {
            break;
        }
        if (ch == '"' || ch == '\'') && c[i..].starts_with(&[ch; 3]) {
            // As it's written, line breaks too.
            let Some(n) = c[i + 3..].windows(3).position(|w| w == [ch; 3]) else {
                return Err(Error::at(line, "This string isn't closed."));
            };
            out.push(Tok::Str(c[i + 3..i + 3 + n].iter().collect()));
            i += n + 6;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let mut j = i + 1;
            let mut text = String::new();
            while j < c.len() && c[j] != ch {
                if c[j] == '\\' && j + 1 < c.len() {
                    j += 1;
                    text.push(match c[j] {
                        'n' => '\n',
                        't' => '\t',
                        x => x,
                    });
                } else {
                    text.push(c[j]);
                }
                j += 1;
            }
            if j >= c.len() {
                return Err(Error::at(line, "This string isn't closed."));
            }
            out.push(Tok::Str(text));
            i = j + 1;
            continue;
        }
        if ch == '#' {
            let mut j = i + 1;
            while j < c.len() && c[j].is_ascii_hexdigit() {
                j += 1;
            }
            let hex: String = c[i + 1..j].iter().collect();
            if hex.is_empty() && !c.get(j).is_some_and(|x| x.is_alphanumeric()) {
                return Err(Error::at(line, "A comment starts with //, not #."));
            }
            let v = match hex.len() {
                6 => u32::from_str_radix(&hex, 16).map(|v| (v << 8) | 0xFF),
                8 => u32::from_str_radix(&hex, 16),
                _ => {
                    let rest = c[j..].iter().take_while(|x| x.is_alphanumeric());
                    let hex: String = hex.chars().chain(rest.copied()).collect();
                    return Err(Error::at(
                        line,
                        format!("\"#{hex}\" isn't a colour (use #RRGGBB or #RRGGBBAA)."),
                    ));
                }
            }
            .map_err(|_| Error::at(line, "Bad colour."))?;
            out.push(Tok::Color(v));
            i = j;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let mut j = i;
            let mut float = false;
            while j < c.len() && (c[j].is_ascii_digit() || c[j] == '.' || c[j] == '_') {
                if c[j] == '.' {
                    float = true;
                }
                j += 1;
            }
            if j < c.len() && (c[j] == 'e' || c[j] == 'E') {
                float = true;
                j += 1;
                if j < c.len() && (c[j] == '+' || c[j] == '-') {
                    j += 1;
                }
                while j < c.len() && c[j].is_ascii_digit() {
                    j += 1;
                }
            }
            let text: String = c[i..j].iter().filter(|x| **x != '_').collect();
            if c.get(j).is_some_and(|x| x.is_alphabetic()) {
                let name: String = c[i..]
                    .iter()
                    .take_while(|x| x.is_alphanumeric() || **x == '_')
                    .collect();
                return Err(Error::at(line, format!("A name can't start with a digit: \"{name}\".")));
            }
            if float {
                out.push(Tok::Float(
                    text.parse()
                        .map_err(|_| Error::at(line, format!("Bad number {text}.")))?,
                ));
            } else {
                // Too big for an int: as near as a float gets.
                match text.parse::<i64>() {
                    Ok(v) => out.push(Tok::Int(v)),
                    Err(_) => out.push(Tok::Float(
                        text.parse()
                            .map_err(|_| Error::at(line, format!("Bad number {text}.")))?,
                    )),
                }
            }
            i = j;
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let mut j = i;
            while j < c.len() && (c[j].is_alphanumeric() || c[j] == '_') {
                j += 1;
            }
            out.push(Tok::Ident(c[i..j].iter().collect()));
            i = j;
            continue;
        }
        let rest: String = c[i..c.len().min(i + 2)].iter().collect();
        match OPS.iter().find(|op| rest.starts_with(**op)) {
            Some(&"!") => return Err(Error::at(line, "Pine uses 'not' instead of '!'.")),
            Some(op) => {
                out.push(Tok::Op(op));
                i += op.len();
            }
            None => {
                return Err(Error::at(
                    line,
                    match ch {
                        '&' => "Pine uses 'and' instead of '&&'.".into(),
                        '|' => "Pine uses 'or' instead of '||'.".into(),
                        ';' => "Pine lines don't end with ';': take it out.".into(),
                        '“' | '”' | '‘' | '’' => format!("Use a straight quote (\" or ') instead of {ch}."),
                        _ => format!("Unexpected character '{ch}'."),
                    },
                ));
            }
        }
    }
    Ok(out)
}

fn ends_open(toks: &[Tok]) -> bool {
    match toks.last() {
        Some(Tok::Op(op)) => matches!(
            *op,
            "(" | "[" | "+" | "-" | "*" | "/" | "%" | "?" | ":" | "=" | ":=" | "==" | "!=" | "<" | ">" | "<=" | ">="
        ),
        Some(Tok::Ident(w)) => w == "and" || w == "or" || w == "not",
        _ => false,
    }
}

fn depth(toks: &[Tok]) -> i32 {
    toks.iter()
        .map(|t| match t {
            Tok::Op("(" | "[") => 1,
            Tok::Op(")" | "]") => -1,
            _ => 0,
        })
        .sum()
}

/// Whether `s` ends inside a string literal (outside comments), and whether
/// that one's in triple quotes.
fn ends_in_string(s: &str) -> Option<bool> {
    let mut quote = None;
    let mut rest = s;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if quote.is_none() && (rest.starts_with("\"\"\"") || rest.starts_with("'''")) {
            let end = rest[3..].find(&rest[..3]);
            match end {
                Some(n) => {
                    rest = &rest[n + 6..];
                    it = rest.chars().peekable();
                    continue;
                }
                None => return Some(true),
            }
        }
        rest = &rest[c.len_utf8()..];
        match quote {
            Some(_) if c == '\\' => {
                if let Some(x) = it.next() {
                    rest = &rest[x.len_utf8()..];
                }
            }
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '/' && it.peek() == Some(&'/') => return None,
            None => {}
        }
    }
    quote.map(|_| false)
}

/// Splits source into logical lines.
pub fn lines(src: &str) -> Result<Vec<Line>, Error> {
    let mut out: Vec<Line> = Vec::new();
    let mut open = false;
    // The brackets still open, and the lines they're on.
    let mut brackets: Vec<(&str, usize)> = Vec::new();
    let mut last_line = 0;
    let mut phys = src.lines().enumerate();
    while let Some((n, raw)) = phys.next() {
        let line_no = n + 1;
        // A string wrapped onto indented lines (v6): the line break and the
        // next line's indentation aren't part of it.
        let mut raw = std::borrow::Cow::Borrowed(raw);
        while let Some(triple) = ends_in_string(&raw) {
            match phys.next() {
                // In triple quotes the text is kept as it's written.
                Some((_, next)) if triple => {
                    raw.to_mut().push('\n');
                    raw.to_mut().push_str(next);
                }
                Some((_, next)) if next.starts_with([' ', '\t']) => raw.to_mut().push_str(next.trim_start()),
                _ => return Err(Error::at(line_no, "This string isn't closed.")),
            }
        }
        // A tab in the indentation counts as four spaces; one inside a
        // string stays a tab (elsewhere it's only a space between tokens).
        let body = raw.trim_start();
        let lead = &raw[..raw.len() - body.len()];
        let spaces = lead.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
        let toks = lex_line(body, line_no)?;
        if toks.is_empty() {
            continue;
        }
        for t in &toks {
            match t {
                Tok::Op("(") => brackets.push((")", line_no)),
                Tok::Op("[") => brackets.push(("]", line_no)),
                Tok::Op(o @ (")" | "]")) if brackets.last().is_some_and(|b| b.0 == *o) => {
                    brackets.pop();
                }
                _ => {}
            }
        }
        // A continuation: an unfinished previous line, or Pine's "not a
        // multiple of four" indent.
        let cont = open || (spaces % 4 != 0 && !out.is_empty());
        if cont && let Some(prev) = out.last_mut() {
            // Outside brackets a wrapped line is indented: at the very left
            // it's a statement of its own, and the one before is cut short.
            if spaces == 0 && depth(&prev.toks) <= 0 {
                let says = match prev.toks.as_slice() {
                    [.., Tok::Ident(n), Tok::Op(a @ ("+" | "-")), Tok::Op(b)] if a == b => {
                        format!("Pine has no '{a}{a}': write {n} {a}= 1.")
                    }
                    [.., Tok::Op(o)] => format!("Something's missing after '{o}'."),
                    [.., Tok::Ident(w)] => format!("Something's missing after '{w}'."),
                    _ => "The line ends too early.".into(),
                };
                return Err(Error::at(last_line, says));
            }
            last_line = line_no;
            prev.toks.extend(toks);
            open = depth(&prev.toks) > 0 || ends_open(&prev.toks);
            continue;
        }
        open = depth(&toks) > 0 || ends_open(&toks);
        last_line = line_no;
        out.push(Line {
            indent: spaces / 4,
            toks,
            line: line_no,
        });
    }
    // A bracket never closed takes in all the lines after it: say which one,
    // not where the mix-up first shows.
    if out.last().is_some_and(|l| depth(&l.toks) > 0)
        && let Some((close, line)) = brackets.last()
    {
        return Err(Error::at(*line, format!("Missing '{close}'.")));
    }
    if let Some(Tok::Op(o)) = out.last().filter(|l| ends_open(&l.toks)).and_then(|l| l.toks.last()) {
        return Err(Error::at(last_line, format!("Something's missing after '{o}'.")));
    }
    // A comma after a line's last statement says nothing more.
    for l in &mut out {
        if l.toks.last() == Some(&Tok::Op(",")) {
            l.toks.pop();
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_and_wrapping() {
        let src = "//@version=6\nindicator(\"X\", overlay=true)\nma = ta.sma(close,\n     20) // c\nc = #FF000080\nif ma > 1\n    plot(ma)\nx = 1 +\n  2";
        let ls = lines(src).unwrap();
        assert_eq!(ls.len(), 6);
        assert_eq!(ls[1].toks.len(), 10, "joined wrapped call");
        assert_eq!(ls[2].toks[2], Tok::Color(0xFF000080));
        assert_eq!(ls[4].indent, 1);
        assert_eq!(
            ls[5].toks,
            vec![
                Tok::Ident("x".into()),
                Tok::Op("="),
                Tok::Int(1),
                Tok::Op("+"),
                Tok::Int(2)
            ]
        );
        assert!(lines("s = \"open").is_err());
        assert!(lines("s = \"open\nx = 1").is_err());
        // A bracket left open, on its own line.
        for (src, line, says) in [
            ("x = 1\ny = f(a, b * 2\n\nplot(x)\nplot(y)", 2, "Missing ')'."),
            ("y = f(a,\n  g(b)\nplot(y)", 1, "Missing ')'."),
            ("[a, b = f()", 1, "Missing ']'."),
        ] {
            let e = lines(src).unwrap_err();
            assert_eq!((e.line, e.message.as_str()), (line, says), "{src}");
        }
        let ls = lines("s = \"a long\n  text\" // c\nx = 1").unwrap();
        assert_eq!(ls[0].toks[2], Tok::Str("a longtext".into()));
        assert_eq!(ls[1].line, 3);
    }
}
