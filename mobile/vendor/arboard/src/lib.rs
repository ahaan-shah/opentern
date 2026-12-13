//! `arboard` for Android.
//!
//! The system clipboard is only reachable through Java (`ClipboardManager`),
//! which this shim does not bridge yet. Both getters report "nothing there",
//! which the app already handles: it tells the person there is no image or
//! file on the clipboard.

use std::borrow::Cow;
use std::marker::PhantomData;
use std::path::PathBuf;

#[derive(Debug)]
pub enum Error {
    ClipboardOccupied,
    ContentNotAvailable,
    ConversionFailure,
    Unknown { description: String },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::ClipboardOccupied => write!(f, "the clipboard is in use by another process"),
            Error::ContentNotAvailable => write!(f, "the clipboard has no content of that type"),
            Error::ConversionFailure => write!(f, "the clipboard content couldn't be converted"),
            Error::Unknown { description } => write!(f, "{description}"),
        }
    }
}

impl std::error::Error for Error {}

pub struct ImageData<'a> {
    pub width: usize,
    pub height: usize,
    pub bytes: Cow<'a, [u8]>,
}

#[derive(Default)]
pub struct Clipboard;

impl Clipboard {
    pub fn new() -> Result<Self, Error> {
        Ok(Self)
    }

    pub fn get(&mut self) -> Get<'_> {
        Get(PhantomData)
    }

    pub fn get_image(&mut self) -> Result<ImageData<'static>, Error> {
        Err(Error::ContentNotAvailable)
    }

    pub fn get_text(&mut self) -> Result<String, Error> {
        Err(Error::ContentNotAvailable)
    }

    pub fn set_text(&mut self, _text: impl Into<String>) -> Result<(), Error> {
        Err(Error::ContentNotAvailable)
    }
}

pub struct Get<'a>(PhantomData<&'a mut Clipboard>);

impl Get<'_> {
    pub fn file_list(&mut self) -> Result<Vec<PathBuf>, Error> {
        Err(Error::ContentNotAvailable)
    }

    pub fn get_image(&mut self) -> Result<ImageData<'static>, Error> {
        Err(Error::ContentNotAvailable)
    }
}
