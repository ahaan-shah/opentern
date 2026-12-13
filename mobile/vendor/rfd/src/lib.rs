//! `rfd` for Android.
//!
//! Android's file picker is the Storage Access Framework, which needs a
//! Java activity result; this shim does not bridge it yet, so every picker
//! reports "cancelled" and the app stays in its current state. Message
//! boxes are accepted silently (the app only uses them for errors that it
//! also writes to the diagnostics log).

use std::future::{ready, Ready};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FileHandle {
    path: PathBuf,
}

impl FileHandle {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn into_path(self) -> PathBuf {
        self.path
    }
}

#[derive(Default)]
pub struct AsyncFileDialog {
    _private: (),
}

impl AsyncFileDialog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_title(self, _title: &str) -> Self {
        self
    }

    pub fn set_file_name(self, _name: &str) -> Self {
        self
    }

    pub fn set_directory(self, _dir: impl AsRef<Path>) -> Self {
        self
    }

    pub fn add_filter(self, _name: &str, _extensions: &[&str]) -> Self {
        self
    }

    pub fn pick_file(self) -> Ready<Option<FileHandle>> {
        ready(None)
    }

    pub fn pick_files(self) -> Ready<Option<Vec<FileHandle>>> {
        ready(None)
    }

    pub fn pick_folder(self) -> Ready<Option<FileHandle>> {
        ready(None)
    }

    pub fn save_file(self) -> Ready<Option<FileHandle>> {
        ready(None)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageLevel {
    #[default]
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MessageButtons {
    #[default]
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
    OkCustom(String),
    YesNoCancelCustom(String, String, String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MessageDialogResult {
    #[default]
    Ok,
    Cancel,
    Yes,
    No,
    Custom(String),
}

#[derive(Default)]
pub struct MessageDialog {
    _private: (),
}

impl MessageDialog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_title(self, _title: &str) -> Self {
        self
    }

    pub fn set_description(self, _description: impl Into<String>) -> Self {
        self
    }

    pub fn set_buttons(self, _buttons: MessageButtons) -> Self {
        self
    }

    pub fn set_level(self, _level: MessageLevel) -> Self {
        self
    }

    pub fn show(self) -> MessageDialogResult {
        MessageDialogResult::Ok
    }
}
