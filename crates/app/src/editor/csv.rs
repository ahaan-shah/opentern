//! Reads CSV as Excel and Python do. The text is gone through once to find
//! where each row starts; a row's cells are read when they're asked for, so
//! a file of a million rows opens at once and costs little more than its
//! own size.

use std::borrow::Cow;

/// What may stand between two cells, the likeliest first.
const BETWEEN: [u8; 4] = *b",;\t|";
/// The rows looked at to tell which one it is.
const SAMPLE: usize = 100;

pub(crate) struct Csv {
    pub text: String,
    pub between: u8,
    /// Where each row starts and ends, its line break left out.
    rows: Vec<(usize, usize)>,
    /// The cells in the longest row.
    pub columns: usize,
}

/// Goes through the row that starts at `at`: where it ends, where the next
/// one starts, and each cell's range (`cell`: its start, its end, whether
/// it's in quotes). `lone` is the first quote found to have no other end
/// than the file's: it's part of its cell, or it would swallow the rest.
fn row(
    b: &[u8],
    between: u8,
    at: usize,
    lone: &mut Option<usize>,
    mut cell: impl FnMut(usize, usize, bool),
) -> (usize, usize) {
    let mut i = at;
    loop {
        let start = i;
        let mut quoted = false;
        if b.get(i) == Some(&b'"') && lone.is_none_or(|l| l != i) {
            let mut k = i + 1;
            loop {
                match b.get(k) {
                    None => {
                        *lone = Some(i);
                        break;
                    }
                    Some(b'"') if b.get(k + 1) == Some(&b'"') => k += 2,
                    Some(b'"') => {
                        quoted = true;
                        i = k + 1;
                        break;
                    }
                    Some(_) => k += 1,
                }
            }
        }
        while let Some(c) = b.get(i)
            && *c != between
            && !matches!(c, b'\n' | b'\r')
        {
            i += 1;
        }
        cell(start, i, quoted);
        match b.get(i) {
            Some(b'\r') if b.get(i + 1) == Some(&b'\n') => return (i, i + 2),
            Some(b'\r' | b'\n') => return (i, i + 1),
            None => return (i, i),
            Some(_) => i += 1,
        }
    }
}

/// How well `between` splits the first rows: how many have the same number
/// of cells (of those looked at, in thousandths), more than one.
fn fit(b: &[u8], between: u8) -> usize {
    let mut seen: Vec<usize> = Vec::new();
    let (mut at, mut lone) = (0, None);
    while at < b.len() && seen.len() < SAMPLE {
        let mut n = 0;
        let (end, next) = row(b, between, at, &mut lone, |_, _, _| n += 1);
        if end > at {
            seen.push(n);
        }
        at = next;
    }
    let same = |n: &usize| seen.iter().filter(|x| *x == n).count();
    let best = seen.iter().filter(|n| **n > 1).map(same).max().unwrap_or(0);
    best * 1000 / seen.len().max(1)
}

impl Csv {
    pub fn read(text: String) -> Csv {
        let b = text.as_bytes();
        // Some files say it themselves, for Excel, in a line of its own.
        let said = match b {
            [b's', b'e', b'p', b'=', c, rest @ ..] if matches!(rest.first(), None | Some(b'\r' | b'\n')) => Some(*c),
            _ => None,
        };
        let between = said.filter(u8::is_ascii).unwrap_or_else(|| {
            // (The first of the best: a comma unless another fits better.)
            let all = BETWEEN.map(|c| (fit(b, c), c));
            let best = all.iter().map(|x| x.0).max().unwrap_or(0);
            all.iter().find(|x| x.0 == best).map_or(b',', |x| x.1)
        });
        let (mut rows, mut columns) = (Vec::new(), 0);
        let (mut at, mut lone) = (0, None);
        while at < b.len() {
            let mut n = 0;
            let (end, next) = row(b, between, at, &mut lone, |_, _, _| n += 1);
            if at > 0 || said.is_none() {
                rows.push((at, end));
                columns = columns.max(n);
            }
            at = next;
        }
        Csv {
            text,
            between,
            rows,
            columns,
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Row `i`'s cells, without their quotes.
    pub fn cells(&self, i: usize) -> Vec<Cow<'_, str>> {
        let Some(&(at, end)) = self.rows.get(i) else {
            return Vec::new();
        };
        let line = &self.text[at..end];
        let mut out = Vec::new();
        row(line.as_bytes(), self.between, 0, &mut None, |a, z, quoted| {
            let s = &line[a..z];
            out.push(match quoted {
                false => Cow::Borrowed(s),
                true => {
                    // `"a ""b"""`, and what may follow its last quote.
                    let mut inside = String::with_capacity(s.len());
                    let mut rest = &s[1..];
                    while let Some(k) = rest.find('"') {
                        inside.push_str(&rest[..k]);
                        let more = rest[k + 1..].strip_prefix('"');
                        rest = more.unwrap_or(&rest[k + 1..]);
                        if more.is_none() {
                            break;
                        }
                        inside.push('"');
                    }
                    inside.push_str(rest);
                    Cow::Owned(inside)
                }
            });
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Csv;

    fn all(text: &str) -> Vec<Vec<String>> {
        let c = Csv::read(text.to_string());
        let own = |i| c.cells(i).into_iter().map(String::from).collect::<Vec<_>>();
        let all: Vec<Vec<String>> = (0..c.len()).map(own).collect();
        assert_eq!(all.iter().map(Vec::len).max().unwrap_or(0), c.columns);
        all
    }

    #[test]
    fn cells_quotes_and_line_breaks() {
        assert_eq!(
            all("a,b,c\r\n1,\"x, y\",\"say \"\"hi\"\"\"\n2,\"two\nlines\",\n"),
            [
                vec!["a", "b", "c"],
                vec!["1", "x, y", "say \"hi\""],
                vec!["2", "two\nlines", ""],
            ]
        );
        // No line break at the end, an empty file, old Macs' line breaks,
        // an empty row, a last cell that's only quotes.
        assert_eq!(all("a,b"), [["a", "b"]]);
        assert!(all("").is_empty());
        assert_eq!(all("a,b\r1,2\r"), [["a", "b"], ["1", "2"]]);
        assert_eq!(all("a,b\n\n1,2\n"), [vec!["a", "b"], vec![""], vec!["1", "2"]]);
        assert_eq!(all("a\n\"\""), [["a"], [""]]);
        assert_eq!(all("\"\"\"\",\"a\"b\n"), [["\"", "ab"]]);
        // A quote inside a cell is part of it, and one nobody closed doesn't
        // swallow the rest of the file.
        assert_eq!(all("5\" pipe,2\nx,3\n"), [["5\" pipe", "2"], ["x", "3"]]);
        assert_eq!(all("a,b\n\"1,2\n3,4\n"), [["a", "b"], ["\"1", "2"], ["3", "4"]]);
    }

    #[test]
    fn what_stands_between_cells() {
        // Excel where a comma is the decimal point.
        assert_eq!(all("a;b\n1,5;2\n1,7;3\n"), [["a", "b"], ["1,5", "2"], ["1,7", "3"]]);
        assert_eq!(all("a\tb\n1\t2, 3\n"), [["a", "b"], ["1", "2, 3"]]);
        assert_eq!(all("a|b\n1|2\n"), [["a", "b"], ["1", "2"]]);
        assert_eq!(all("sep=;\r\na;b,c\r\n"), [["a", "b,c"]]);
        // Commas, whatever the cells hold; one column.
        assert_eq!(all("a,b\n\"x;y\",1;2\n\"z;w\",3;4\n")[1], ["x;y", "1;2"]);
        assert_eq!(all("note\nhello; there\nplain\n")[2], ["plain"]);
        assert_eq!(all("one\ntwo\n"), [["one"], ["two"]]);
    }

    /// Whatever the cells hold, written out and read back they're the same.
    #[test]
    fn written_cells_read_back() {
        let bits = [
            "a", "é😀", "\"", ",", ";", "\n", "\r\n", "\r", " ", "1.5", "", "|", "\t",
        ];
        let mut x = 7u64;
        let mut roll = |n: usize| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 33) as usize % n
        };
        for between in [',', ';', '\t', '|'] {
            for _ in 0..500 {
                let cols = 2 + roll(4);
                let cell =
                    |roll: &mut dyn FnMut(usize) -> usize| (0..roll(5)).map(|_| bits[roll(bits.len())]).collect();
                let rows: Vec<Vec<String>> = (0..1 + roll(6))
                    .map(|_| (0..cols).map(|_| cell(&mut roll)).collect())
                    .collect();
                let mut text = format!("sep={between}\n");
                for r in &rows {
                    let quoted: Vec<String> = r.iter().map(|c| format!("\"{}\"", c.replace('"', "\"\""))).collect();
                    text += &quoted.join(&between.to_string());
                    text.push('\n');
                }
                assert_eq!(all(&text), rows, "{text:?}");
            }
        }
    }
}
