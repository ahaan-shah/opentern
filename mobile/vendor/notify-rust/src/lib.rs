//! `notify-rust` for Android.
//!
//! Desktop notifications here go through D-Bus, which Android does not
//! have. The shim accepts every notification and reports success, so alert
//! delivery doesn't fail; the alert still shows inside the app and in its
//! Alerts panel. A real Android notification (NotificationManager) can be
//! bridged in later without touching the desktop sources.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Timeout {
    #[default]
    Default,
    Never,
    Milliseconds(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloseReason {
    Expired,
    Dismissed,
    CloseAction,
    #[default]
    Undefined,
}

#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for Error {}

#[derive(Default)]
pub struct Notification {
    summary: String,
    body: String,
    appname: String,
    icon: Option<String>,
}

impl Notification {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn summary(&mut self, summary: &str) -> &mut Self {
        self.summary = summary.to_owned();
        self
    }

    pub fn body(&mut self, body: &str) -> &mut Self {
        self.body = body.to_owned();
        self
    }

    pub fn appname(&mut self, appname: &str) -> &mut Self {
        self.appname = appname.to_owned();
        self
    }

    pub fn icon(&mut self, icon: &str) -> &mut Self {
        self.icon = Some(icon.to_owned());
        self
    }

    pub fn urgency(&mut self, _urgency: Urgency) -> &mut Self {
        self
    }

    pub fn timeout(&mut self, _timeout: Timeout) -> &mut Self {
        self
    }

    pub fn show(&self) -> Result<NotificationHandle, Error> {
        Ok(NotificationHandle)
    }
}

pub struct NotificationHandle;

impl NotificationHandle {
    pub fn id(&self) -> u32 {
        0
    }

    pub fn on_close<F>(self, _callback: F)
    where
        F: FnOnce(CloseReason) + Send + 'static,
    {
    }
}
