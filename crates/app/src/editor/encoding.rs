//! What a text file's bytes say, and back: UTF-8 (with Excel's mark or
//! without), UTF-16, and what older programs write (Windows-1252; plain
//! "CSV" from Excel). A file is saved the way it came, so nothing else that
//! reads it is surprised.

use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Encoding {
    #[default]
    Utf8,
    /// UTF-8 behind a byte order mark, which isn't part of the text.
    Utf8Mark,
    Utf16Le,
    Utf16Be,
    /// Any bytes read as this, each its own character: they come back as
    /// they were even if it was something else.
    Windows1252,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 | Encoding::Utf8Mark => "UTF-8",
            Encoding::Utf16Le | Encoding::Utf16Be => "UTF-16",
            Encoding::Windows1252 => "Windows-1252",
        }
    }
}

/// What 0x80 to 0x9F are in Windows-1252 (the five it leaves out stay the
/// control characters they'd be, so every byte has its way back).
const HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’',
    '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// The text in `bytes`; `None` when they aren't text.
pub(crate) fn decode(bytes: Vec<u8>) -> Option<(String, Encoding)> {
    let wide = |of: fn([u8; 2]) -> u16| {
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|b| of(*b));
        let whole = bytes.len().is_multiple_of(2);
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .ok()
            .filter(|_| whole)
    };
    match bytes.as_slice() {
        [0xFF, 0xFE, ..] => return wide(u16::from_le_bytes).map(|t| (t, Encoding::Utf16Le)),
        [0xFE, 0xFF, ..] => return wide(u16::from_be_bytes).map(|t| (t, Encoding::Utf16Be)),
        [0xEF, 0xBB, 0xBF, rest @ ..] => {
            if let Ok(t) = std::str::from_utf8(rest) {
                return Some((t.to_string(), Encoding::Utf8Mark));
            }
        }
        _ => {}
    }
    let bytes = match String::from_utf8(bytes) {
        Ok(t) => return Some((t, Encoding::Utf8)),
        Err(e) => e.into_bytes(),
    };
    if bytes.contains(&0) {
        return None;
    }
    let one = |b: &u8| match b {
        0x80..=0x9F => HIGH[usize::from(b - 0x80)],
        b => char::from(*b),
    };
    Some((bytes.iter().map(one).collect(), Encoding::Windows1252))
}

/// `text` as bytes in `enc`, or in UTF-8 (with its mark) where it now has a
/// character that `enc` doesn't; and which it was.
pub(crate) fn encode(text: &str, enc: Encoding) -> (Vec<u8>, Encoding) {
    let marked = || [b"\xEF\xBB\xBF", text.as_bytes()].concat();
    let wide = |of: fn(u16) -> [u8; 2]| [0xFEFF].into_iter().chain(text.encode_utf16()).flat_map(of).collect();
    let bytes = match enc {
        // (A first character that would be read as the mark.)
        Encoding::Utf8 if text.starts_with('\u{feff}') => return (marked(), Encoding::Utf8Mark),
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Mark => marked(),
        Encoding::Utf16Le => wide(u16::to_le_bytes),
        Encoding::Utf16Be => wide(u16::to_be_bytes),
        Encoding::Windows1252 => {
            let one = |c: char| match u32::from(c) {
                n @ (0..=0x7F | 0xA0..=0xFF) => u8::try_from(n).ok(),
                _ => HIGH
                    .iter()
                    .position(|h| *h == c)
                    .and_then(|i| u8::try_from(0x80 + i).ok()),
            };
            match text.chars().map(one).collect::<Option<Vec<u8>>>() {
                // Read back it must be this again, not UTF-8 by chance.
                Some(bytes) if text.is_ascii() || !taken_for_another(&bytes) => bytes,
                _ => return (marked(), Encoding::Utf8Mark),
            }
        }
    };
    (bytes, enc)
}

/// Whether bytes in Windows-1252 would be read as something else.
fn taken_for_another(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
        || bytes.contains(&0)
        || [&b"\xFF\xFE"[..], b"\xFE\xFF", b"\xEF\xBB\xBF"]
            .iter()
            .any(|m| bytes.starts_with(m))
}

/// A file's text. One that isn't text is an error, never an empty file:
/// saving would replace it.
pub(crate) fn read(path: &Path) -> std::io::Result<(String, Encoding)> {
    decode(std::fs::read(path)?).ok_or_else(|| std::io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_back_byte_for_byte() {
        let utf16 = |s: &str, of: fn(u16) -> [u8; 2]| -> Vec<u8> {
            [0xFEFF].into_iter().chain(s.encode_utf16()).flat_map(of).collect()
        };
        let all_bytes: Vec<u8> = (1..=255).collect();
        for (bytes, text, enc) in [
            ("a,é,₹\n".as_bytes().to_vec(), "a,é,₹\n", Encoding::Utf8),
            (b"\xEF\xBB\xBFa,b\r\n".to_vec(), "a,b\r\n", Encoding::Utf8Mark),
            (utf16("a,₹,😀\n", u16::to_le_bytes), "a,₹,😀\n", Encoding::Utf16Le),
            (utf16("a,₹,😀\n", u16::to_be_bytes), "a,₹,😀\n", Encoding::Utf16Be),
            (b"Jos\xE9,\x80 5\n".to_vec(), "José,€ 5\n", Encoding::Windows1252),
            (Vec::new(), "", Encoding::Utf8),
        ] {
            let (t, e) = decode(bytes.clone()).unwrap();
            assert_eq!((t.as_str(), e), (text, enc));
            assert_eq!(encode(&t, e), (bytes, enc));
        }
        let (t, e) = decode(all_bytes.clone()).unwrap();
        assert_eq!((encode(&t, e).0, t.chars().count()), (all_bytes, 255));
        // A character it can't hold: UTF-8 from then on, nothing lost.
        let (now, _) = encode("José ₹", Encoding::Windows1252);
        assert_eq!(decode(now).unwrap(), ("José ₹".to_string(), Encoding::Utf8Mark));
        // Nor is one that would then be read as another.
        for t in ["Ã©", "ÿþa", "é\0", "\u{feff}a"] {
            let enc = if t.starts_with('\u{feff}') {
                Encoding::Utf8
            } else {
                Encoding::Windows1252
            };
            let (now, _) = encode(t, enc);
            assert_eq!(decode(now).unwrap(), (t.to_string(), Encoding::Utf8Mark));
        }
        // Not text: a picture, half a UTF-16 character.
        assert!(decode(b"\x89PNG\r\n\x1a\n\0\0".to_vec()).is_none());
        assert!(decode(b"\xFF\xFEa".to_vec()).is_none());
    }
}
