//! What a table's cells mean, for lining up, sorting, filtering and adding
//! up (never for writing: a cell stays as it was typed), and blocks of cells
//! on the clipboard.

use std::cmp::Ordering;

/// How a column writes its numbers and dates: `1.5` or `1,5`, the day or the
/// month first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub comma: bool,
    pub day_first: bool,
}

impl Style {
    /// Read from a column's cells: one that can only be the one or the other
    /// settles it.
    pub fn of<'a>(cells: impl Iterator<Item = &'a str>) -> Style {
        let mut votes = [0; 4];
        cells.for_each(|s| Style::vote(s, &mut votes));
        Style::by(votes)
    }

    /// What a cell says about it: a point, a comma, the day first, the month.
    pub fn vote(s: &str, votes: &mut [usize; 4]) {
        if s.len() > 40 || !s.bytes().any(|b| b.is_ascii_digit()) {
            return;
        }
        match (number(s, false), number(s, true)) {
            (Some(_), None) => votes[0] += 1,
            (None, Some(_)) => votes[1] += 1,
            _ => {}
        }
        if let Some((a, b)) = slashed(s) {
            votes[2] += usize::from(a > 12);
            votes[3] += usize::from(b > 12);
        }
    }

    pub fn by(votes: [usize; 4]) -> Style {
        Style {
            comma: votes[1] > votes[0],
            day_first: votes[2] > votes[3],
        }
    }
}

/// `30/12/2026`'s and `12-30-2026`'s first two numbers.
fn slashed(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.trim().splitn(3, ['/', '-']);
    let mut two = || parts.next().filter(|p| p.len() <= 2)?.parse().ok();
    Some((two()?, two()?))
}

/// The number in a cell, as spreadsheets read them: `1,234.50`, `-5%`,
/// `$12`, `(3)`, `1e5`. `comma`: the decimal point is a comma.
pub(crate) fn number(s: &str, comma: bool) -> Option<f64> {
    let s = s.trim();
    if s.len() > 60 || !s.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let (mut s, mut minus) = match s.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        Some(inside) => (inside, true),
        None => (s, false),
    };
    let money = |c: char| matches!(c, '$' | '€' | '£' | '¥' | '₹' | '₽' | '₩' | '₿' | '₺' | '₫' | '₪');
    // A sign and a currency, in either order, each once.
    let (mut sign, mut cur) = (minus, false);
    while let Some(c) = s.chars().next() {
        match c {
            '-' | '\u{2212}' if !sign => (sign, minus) = (true, true),
            '+' if !sign => sign = true,
            c if money(c) && !cur => cur = true,
            _ => break,
        }
        s = s[c.len_utf8()..].trim_start();
    }
    let mut part = 1.0;
    if let Some(r) = s.strip_suffix('%') {
        (s, part) = (r.trim_end(), 0.01);
    } else if let Some(r) = s.strip_suffix(money).filter(|_| !cur) {
        s = r.trim_end();
    }
    let (body, exp) = match s.find(['e', 'E']) {
        Some(k) => (&s[..k], Some(&s[k + 1..])),
        None => (s, None),
    };
    let (point, group) = if comma { (',', '.') } else { ('.', ',') };
    let (whole, frac) = body.split_once(point).unwrap_or((body, ""));
    if !frac.bytes().all(|b| b.is_ascii_digit()) || (whole.is_empty() && frac.is_empty()) {
        return None;
    }
    let gap = |c: char| c == group || matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '\'' | '’');
    let mut plain = String::with_capacity(s.len());
    if whole.bytes().all(|b| b.is_ascii_digit()) {
        plain.push_str(whole);
    } else {
        // In threes from the right (in twos before that, as in India), all
        // by the same sign.
        let by = whole.chars().find(|c| gap(*c))?;
        let groups: Vec<&str> = whole.split(by).collect();
        let n = groups.len();
        for (i, g) in groups.iter().enumerate() {
            let long = match i {
                0 => (1..=3).contains(&g.len()),
                _ if i == n - 1 => g.len() == 3,
                _ => (2..=3).contains(&g.len()),
            };
            if !long || !g.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            plain.push_str(g);
        }
    }
    if !frac.is_empty() {
        plain.push('.');
        plain.push_str(frac);
    }
    if let Some(e) = exp {
        let digits = e.strip_prefix(['+', '-']).unwrap_or(e);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        plain.push('e');
        plain.push_str(e);
    }
    let v: f64 = plain.parse().ok()?;
    let v = v * part * if minus { -1.0 } else { 1.0 };
    v.is_finite().then_some(v)
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// The date in a cell, with a time or not, as seconds since 1970: ISO,
/// `30/12/2026`, `30.12.2026`, `30 Dec 2026`, `Dec 30, 2026`.
pub(crate) fn date(s: &str, day_first: bool) -> Option<f64> {
    let s = s.trim();
    if !(6..=40).contains(&s.len()) || !s.is_ascii() || !s.as_bytes().iter().any(u8::is_ascii_digit) {
        return None;
    }
    // The day, then what's left: a time.
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let n = digits(s);
    let (y, m, d, rest) = if n > 0 && matches!(s.as_bytes().get(n), Some(b'-' | b'/' | b'.')) {
        let by = char::from(s.as_bytes()[n]);
        let mut it = s.splitn(3, by);
        let (a, b, c) = (it.next()?, it.next()?, it.next()?);
        let k = digits(c);
        let (c, rest) = c.split_at(k);
        let num = |s: &str| (!s.is_empty() && s.len() <= 4).then(|| s.parse::<i32>().ok()).flatten();
        if a.len() == 4 {
            (num(a)?, month(b)?, num(c)?, rest)
        } else if a.len() > 2 || !matches!(c.len(), 2 | 4) {
            return None;
        } else {
            let (a, y) = (num(a)?, year(num(c)?, c.len()));
            match b.parse::<i32>() {
                // Points are the day first wherever they're used.
                Ok(b) if by == '.' || day_first || a > 12 => (y, b, a, rest),
                Ok(b) => (y, a, b, rest),
                Err(_) => (y, month(b)?, a, rest),
            }
        }
    } else {
        // Words: a day, a month's name and a year.
        let mut it = s.splitn(4, [' ', ',']).filter(|w| !w.is_empty());
        let (a, b) = (it.next()?, it.next()?);
        let tail = s[b.as_ptr() as usize - s.as_ptr() as usize + b.len()..].trim_start_matches([' ', ',']);
        let k = digits(tail);
        let (c, rest) = tail.split_at(k);
        if !matches!(k, 2 | 4) {
            return None;
        }
        let y = year(c.parse().ok()?, k);
        let (a, b) = (a.trim_end_matches('.'), b.trim_end_matches('.'));
        match (a.parse::<i32>(), b.parse::<i32>()) {
            (Ok(d), Err(_)) => (y, named(b)?, d, rest),
            (Err(_), Ok(d)) => (y, named(a)?, d, rest),
            _ => return None,
        }
    };
    let day = jiff::civil::Date::new(i16::try_from(y).ok()?, i8::try_from(m).ok()?, i8::try_from(d).ok()?).ok()?;
    let days = day.since(jiff::civil::date(1970, 1, 1)).ok()?.get_days();
    Some(f64::from(days) * 86_400.0 + clock(rest)?)
}

fn year(y: i32, digits: usize) -> i32 {
    match digits {
        2 if y < 70 => 2000 + y,
        2 => 1900 + y,
        _ => y,
    }
}

fn month(s: &str) -> Option<i32> {
    match s.len() {
        1 | 2 if s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok(),
        _ => named(s),
    }
}

fn named(s: &str) -> Option<i32> {
    let s = s.to_ascii_lowercase();
    let whole = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let at = MONTHS
        .iter()
        .zip(whole)
        .position(|(m, w)| s == *m || s == w || (s == "sept" && *m == "sep"))?;
    i32::try_from(at + 1).ok()
}

/// A time of day after a date (nothing is midnight), with a zone or not.
fn clock(s: &str) -> Option<f64> {
    let s = s.strip_prefix('T').unwrap_or(s).trim();
    if s.is_empty() {
        return Some(0.0);
    }
    let end = s
        .find(|c: char| !c.is_ascii_digit() && c != ':' && c != '.')
        .unwrap_or(s.len());
    let (time, zone) = s.split_at(end);
    let mut parts = time.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next().map_or(Some(0.0), |x| x.parse().ok())?;
    if h > 24.0 || m >= 60.0 || sec > 60.0 || parts.next().is_some() {
        return None;
    }
    let zone = zone.trim();
    let shift = match zone.to_ascii_lowercase().as_str() {
        "" | "z" | "utc" | "gmt" | "am" => 0.0,
        "pm" => -12.0 * 3600.0,
        _ => {
            let by = if zone.starts_with('-') { -1.0 } else { 1.0 };
            let z = zone.strip_prefix(['+', '-'])?.replace(':', "");
            if !matches!(z.len(), 2 | 4) || !z.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let hours: f64 = z[..2].parse().ok()?;
            let minutes: f64 = z
                .get(2..)
                .filter(|m| !m.is_empty())
                .map_or(Some(0.0), |m| m.parse().ok())?;
            by * (hours * 3600.0 + minutes * 60.0)
        }
    };
    let twelve = matches!(zone.to_ascii_lowercase().as_str(), "am" | "pm") && h == 12.0;
    Some(if twelve { 0.0 } else { h } * 3600.0 + m * 60.0 + sec - shift)
}

/// A cell as it's sorted: numbers, then dates, then text whatever its case.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Key {
    /// With its digits when it has more than a float holds (long ids).
    Number(f64, Option<Box<str>>),
    Date(f64),
    Text(String),
    Blank,
}

impl Key {
    pub fn of(s: &str, style: Style) -> Key {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Key::Blank;
        }
        if let Some(v) = number(trimmed, style.comma) {
            let long = trimmed.len() > 15 && trimmed.bytes().all(|b| b.is_ascii_digit());
            return Key::Number(v, long.then(|| trimmed.trim_start_matches('0').into()));
        }
        if let Some(d) = date(trimmed, style.day_first) {
            return Key::Date(d);
        }
        Key::Text(s.to_lowercase())
    }

    fn rank(&self) -> u8 {
        match self {
            Key::Number(..) => 0,
            Key::Date(_) => 1,
            Key::Text(_) => 2,
            Key::Blank => 3,
        }
    }

    /// In order, `down` turned round; blanks are last both ways.
    pub fn order(&self, other: &Key, down: bool) -> Ordering {
        let by = match (self, other) {
            (Key::Blank, _) | (_, Key::Blank) => return self.rank().cmp(&other.rank()),
            (Key::Number(a, x), Key::Number(b, y)) => a.total_cmp(b).then_with(|| match (x, y) {
                (Some(x), Some(y)) => x.len().cmp(&y.len()).then_with(|| x.cmp(y)),
                _ => Ordering::Equal,
            }),
            (Key::Date(a), Key::Date(b)) => a.total_cmp(b),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            _ => self.rank().cmp(&other.rank()),
        };
        if down { by.reverse() } else { by }
    }
}

/// Sum, average and count of the numbers selected.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Stats {
    pub count: usize,
    pub sum: f64,
    /// Decimals to show: as many as the cells have.
    pub decimals: usize,
    /// All of them in %.
    pub percent: bool,
}

impl Stats {
    pub fn add(&mut self, s: &str, style: Style) {
        let Some(v) = number(s, style.comma) else { return };
        let s = s.trim();
        let percent = s.ends_with('%');
        self.percent = percent && (self.percent || self.count == 0);
        self.count += 1;
        self.sum += v;
        let point = if style.comma { ',' } else { '.' };
        let after = s
            .split_once(point)
            .map_or(0, |(_, f)| f.bytes().take_while(u8::is_ascii_digit).count());
        let decimals = match s.find(['e', 'E']) {
            Some(_) => (0..10)
                .find(|d| (v * 10f64.powi(*d) - (v * 10f64.powi(*d)).round()).abs() < 1e-9)
                .unwrap_or(10) as usize,
            None => after,
        };
        self.decimals = self.decimals.max(decimals.min(10));
    }

    /// Both together.
    pub fn with(self, o: Stats) -> Stats {
        match (self.count, o.count) {
            (0, _) => o,
            (_, 0) => self,
            _ => Stats {
                count: self.count + o.count,
                sum: self.sum + o.sum,
                decimals: self.decimals.max(o.decimals),
                percent: self.percent && o.percent,
            },
        }
    }

    fn show(&self, v: f64, more: usize) -> String {
        let (v, end) = if self.percent { (v * 100.0, "%") } else { (v, "") };
        let mut s = crate::format::grouped(v, self.decimals + more);
        if more > 0 && s.contains('.') {
            // An average's extra decimals only where they say something.
            while s.ends_with('0') && s.rsplit('.').next().is_some_and(|f| f.len() > self.decimals) {
                s.pop();
            }
            s.truncate(s.trim_end_matches('.').len());
        }
        s + end
    }

    pub fn sum_text(&self) -> String {
        self.show(self.sum, 0)
    }

    pub fn average_text(&self) -> String {
        self.show(self.sum / self.count.max(1) as f64, 2)
    }
}

/// Rows of cells as spreadsheets put them on the clipboard: tabs between
/// them, quotes only round a cell that would be read as something else.
pub(crate) fn to_clipboard(rows: impl Iterator<Item = Vec<String>>) -> String {
    let mut out = String::new();
    for (i, row) in rows.enumerate() {
        if i > 0 {
            out.push('\n');
        }
        for (k, cell) in row.iter().enumerate() {
            if k > 0 {
                out.push('\t');
            }
            if cell.starts_with('"') || cell.contains(['\t', '\n', '\r']) {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
    }
    out
}

/// Cells from the clipboard, whichever program they're from. A quote opens a
/// cell only when it's closed at the cell's end (`"hello" world` is text).
pub(crate) fn from_clipboard(text: &str) -> Vec<Vec<String>> {
    let b = text.as_bytes();
    let mut rows = vec![Vec::new()];
    let mut i = 0;
    loop {
        let start = i;
        let mut cell = None;
        if b.get(i) == Some(&b'"') {
            let mut k = i + 1;
            while k < b.len() {
                if b[k] == b'"' {
                    if b.get(k + 1) != Some(&b'"') {
                        break;
                    }
                    k += 1;
                }
                k += 1;
            }
            if k < b.len() && matches!(b.get(k + 1), None | Some(b'\t' | b'\n' | b'\r')) {
                cell = Some(text[i + 1..k].replace("\"\"", "\""));
                i = k + 1;
            }
        }
        if cell.is_none() {
            while i < b.len() && !matches!(b[i], b'\t' | b'\n' | b'\r') {
                i += 1;
            }
        }
        let cell = cell.unwrap_or_else(|| text[start..i].to_string());
        if let Some(row) = rows.last_mut() {
            row.push(cell);
        }
        match b.get(i) {
            Some(b'\t') => i += 1,
            Some(c) => {
                i += if *c == b'\r' && b.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                // The break most programs put after the last row.
                if i >= b.len() {
                    return rows;
                }
                rows.push(Vec::new());
            }
            None => return rows,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_people_write_them() {
        let n = |s: &str| number(s, false);
        for (s, v) in [
            ("007", 7.0),
            ("1.50", 1.5),
            ("1e5", 1e5),
            ("1.5E-3", 0.0015),
            ("1,234.50", 1234.5),
            ("12,34,567", 1_234_567.0),
            ("1 234 567", 1_234_567.0),
            ("-5%", -0.05),
            ("$12", 12.0),
            ("-$1,200.5", -1200.5),
            ("$-3", -3.0),
            ("12 €", 12.0),
            ("(3.5)", -3.5),
            ("\u{2212}4", -4.0),
            (" +.5 ", 0.5),
        ] {
            assert!(n(s).is_some_and(|x| (x - v).abs() < 1e-9), "{s}: {:?}", n(s));
        }
        for s in [
            "",
            "-",
            "abc",
            "1.2.3",
            "1,23",
            "12,3456",
            "1-2",
            "2026-12-30",
            "nan",
            "inf",
            "1e",
            "$",
            "%",
            "1e999",
            "5 apples",
            "0x1F",
            "--5",
            "1 23",
        ] {
            assert_eq!(n(s), None, "{s}");
        }
        assert_eq!(number("1.234,50", true), Some(1234.5));
        assert_eq!(number("1,5", true), Some(1.5));
        // A column says which it is.
        assert!(Style::of(["1,234", "1,5"].into_iter()).comma);
        assert!(!Style::of(["1,234", "2.5"].into_iter()).comma);
        assert!(Style::of(["01/02/2026", "13/02/2026"].into_iter()).day_first);
    }

    #[test]
    fn dates_as_people_write_them() {
        let day = date("2026-12-30", false).unwrap();
        assert_eq!(day, 1_798_588_800.0);
        for s in [
            "2026/12/30",
            "30.12.2026",
            "30/12/2026",
            "12/30/2026",
            "30 Dec 2026",
            "Dec 30, 2026",
            "December 30 2026",
            "30-Dec-2026",
            "30-Dec-26",
            "2026-12-30T00:00:00Z",
            "2026-12-30 05:30+05:30",
            "2026-12-30 12:00 am",
        ] {
            assert_eq!(date(s, false), Some(day), "{s}");
        }
        assert_eq!(date("2026-12-30 14:05:06.5", false), Some(day + 50_706.5));
        assert_eq!(date("2026-12-30 2:05 PM", false), Some(day + 50_700.0));
        assert_eq!(date("05/06/2026", true), date("2026-06-05", false));
        assert_eq!(date("05/06/2026", false), date("2026-05-06", false));
        for s in [
            "2026",
            "2026-13-01",
            "31.02.2026",
            "1.2.3",
            "10-20",
            "Maybe 3, 2026",
            "é 30 Dec 2026",
        ] {
            assert_eq!(date(s, false), None, "{s}");
        }
    }

    #[test]
    fn cells_sort_as_what_they_are() {
        fn sorted<'a>(cells: &[&'a str], down: bool) -> Vec<&'a str> {
            let mut v = cells.to_vec();
            let style = Style::of(cells.iter().copied());
            v.sort_by(|a, b| Key::of(a, style).order(&Key::of(b, style), down));
            v
        }
        let mixed = ["b", "", "10", "A", "9", "-5%", "2026-01-02", "a", "1,000"];
        assert_eq!(
            sorted(&mixed, false),
            ["-5%", "9", "10", "1,000", "2026-01-02", "A", "a", "b", ""]
        );
        // The other way round, blanks still last and equals in their order.
        assert_eq!(
            sorted(&mixed, true),
            ["b", "A", "a", "2026-01-02", "1,000", "10", "9", "-5%", ""]
        );
        let ids = ["9007199254740993", "9007199254740992", "10007199254740993"];
        assert_eq!(sorted(&ids, false), [ids[1], ids[0], ids[2]]);
    }

    #[test]
    fn the_clipboard_goes_both_ways() {
        let rows = |r: &[&[&str]]| -> Vec<Vec<String>> {
            r.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect()
        };
        for block in [
            rows(&[&["a", "b"], &["1", ""]]),
            rows(&[&["two\nlines", "tab\there"], &["\"quoted\"", "5\" pipe"]]),
            rows(&[&["", ""], &["", "x"]]),
        ] {
            assert_eq!(from_clipboard(&to_clipboard(block.iter().cloned())), block);
        }
        // Excel ends with a line break, and doubles quotes only in quotes.
        assert_eq!(from_clipboard("a\tb\r\n1\t2\r\n"), rows(&[&["a", "b"], &["1", "2"]]));
        assert_eq!(
            from_clipboard("\"say \"\"hi\"\"\nyou\"\t5\" x"),
            rows(&[&["say \"hi\"\nyou", "5\" x"]])
        );
        assert_eq!(
            from_clipboard("\"hello\" world\t\"open"),
            rows(&[&["\"hello\" world", "\"open"]])
        );
        assert_eq!(from_clipboard("plain"), rows(&[&["plain"]]));
    }

    #[test]
    fn sums_have_the_cells_decimals() {
        let mut s = Stats::default();
        for c in ["0.1", "0.2", "x", "3"] {
            s.add(c, Style::default());
        }
        assert_eq!(
            (s.count, s.sum_text().as_str(), s.average_text().as_str()),
            (3, "3.3", "1.1")
        );
        let mut p = Stats::default();
        for c in ["5%", "6%"] {
            p.add(c, Style::default());
        }
        assert_eq!((p.sum_text().as_str(), p.average_text().as_str()), ("11%", "5.5%"));
    }
}
