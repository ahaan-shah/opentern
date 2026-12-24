//! The routine backup (issue #71): everything saved to a folder the user
//! picks, daily, weekly or monthly, as an ordinary `.opentern` export. A
//! folder that OneDrive, Google Drive or Dropbox syncs keeps a copy off the
//! computer, without Opentern talking to any of them. The work is
//! `opentern_core::transfer::routine_backup`; this is its timer and its part
//! of Settings → Export and import. These settings stay on this computer
//! (no export item carries them).

use crate::app::App;
use crate::i18n::{msg, nt, tr, trf, trm};
use crate::icons::ph;
use crate::theme::{self, Theme};
use crate::tip::Tip;
use crate::widgets;
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{Align2, Sense, Ui, vec2};
use jiff::civil::Date;
use opentern_core::transfer::{self, Every};
use std::path::PathBuf;

pub const ON_KEY: &str = "routine_backup";
pub const FOLDER_KEY: &str = "routine_backup_dir";
pub const EVERY_KEY: &str = "routine_backup_every";

/// The first look after launch waits this long (seconds), out of the
/// start's way.
const FIRST_LOOK: f64 = 15.0;
/// How often a running app looks whether a backup is due.
const LOOK_EVERY: f64 = 3600.0;

#[derive(Default)]
pub struct Routine {
    pub on: bool,
    pub folder: Option<PathBuf>,
    pub every: Every,
    /// The day of this computer's latest backup in the folder, once looked.
    pub last: Option<Date>,
    pub error: Option<String>,
    job: Option<Receiver<Result<Option<Date>, String>>>,
    /// When to look next (`egui` input time).
    next: Option<f64>,
    picking: Option<Receiver<Option<PathBuf>>>,
}

impl Routine {
    pub fn load(store: &opentern_core::Store) -> Routine {
        Routine {
            on: store.value(ON_KEY).as_deref() == Some("on"),
            folder: store.value(FOLDER_KEY).filter(|v| !v.is_empty()).map(PathBuf::from),
            every: Every::from_key(&store.value(EVERY_KEY).unwrap_or_default()),
            ..Routine::default()
        }
    }

    pub fn running(&self) -> bool {
        self.job.is_some()
    }

    /// Saves the settings and looks again at once.
    fn save(&mut self, store: &mut opentern_core::Store) {
        let _ = store.set_value(ON_KEY, if self.on { "on" } else { "off" });
        let folder = self
            .folder
            .as_ref()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let _ = store.set_value(FOLDER_KEY, &folder);
        let _ = store.set_value(EVERY_KEY, self.every.key());
        self.error = None;
        self.next = Some(0.0);
    }
}

impl App {
    /// Takes in a finished backup and starts the next one when it's due.
    pub(crate) fn poll_backup(&mut self, ctx: &egui::Context) {
        let b = &mut self.backup;
        if let Some(rx) = &b.job {
            match rx.try_recv() {
                Ok(r) => {
                    b.job = None;
                    match r {
                        Ok(last) => {
                            b.last = last;
                            b.error = None;
                        }
                        Err(e) => {
                            // Once per run of failures, not every hour.
                            let first = b.error.is_none();
                            b.error = Some(e.clone());
                            if first {
                                self.notify(ph::WARNING, nt!("Couldn't back up"), &trm(&e), None);
                            }
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => b.job = None,
                Err(TryRecvError::Empty) => return,
            }
        }
        let b = &mut self.backup;
        let Some(folder) = b.folder.clone().filter(|_| b.on) else {
            return;
        };
        let now = ctx.input(|i| i.time);
        let next = *b.next.get_or_insert(now + FIRST_LOOK);
        if now < next {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(next - now));
            return;
        }
        b.next = Some(now + LOOK_EVERY);
        let today = jiff::Zoned::now().date();
        // Known not due: nothing to do, no disk touched.
        if b.error.is_none() && b.last.is_some_and(|l| !b.every.due(l, today)) {
            return;
        }
        let every = b.every;
        let (tx, rx) = bounded(1);
        b.job = Some(rx);
        // What's only in memory goes in too.
        self.save_for_transfer();
        let (dir, ctx) = (self.store.dir().to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            let device = opentern_core::handoff::device_name();
            let r = transfer::routine_backup(&dir, &folder, every, &device, today);
            if let Err(e) = &r {
                crate::diag::note("Routine backup failed", &e.to_string());
            }
            let _ = tx.send(r.map_err(|e| msg!("Couldn't back up: {e}")));
            ctx.request_repaint();
        });
    }

    /// Settings → Export and import → Backup.
    pub(crate) fn backup_page(&mut self, ui: &mut Ui, t: &Theme) {
        if let Some(rx) = &self.backup.picking {
            match rx.try_recv() {
                Ok(Some(dir)) => {
                    self.backup.picking = None;
                    self.backup.folder = Some(dir);
                    self.backup.on = true;
                    self.backup.last = None;
                    self.backup.save(&mut self.store);
                }
                Ok(None) | Err(TryRecvError::Disconnected) => self.backup.picking = None,
                Err(TryRecvError::Empty) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(200)),
            }
        }
        let mut on = self.backup.on;
        let resp = widgets::checkbox(ui, &mut on, tr("Back up automatically")).tip(tr(
            "Saves everything to a folder you choose. Pick one OneDrive, Google Drive or Dropbox syncs to keep a copy online.",
        ));
        if resp.changed() {
            if on && self.backup.folder.is_none() {
                self.pick_backup_folder();
            } else {
                self.backup.on = on;
                self.backup.save(&mut self.store);
            }
        }
        if !self.backup.on {
            return;
        }
        let Some(folder) = self.backup.folder.clone() else {
            return;
        };
        ui.add_space(14.0);
        match crate::settings::folder_card(ui, t, ph::FOLDER_SIMPLE, tr("Backup folder"), &folder, "backup", false) {
            Some(crate::settings::FolderPress::Change) => self.pick_backup_folder(),
            Some(crate::settings::FolderPress::Open) if folder.is_dir() => {
                crate::app::open_path(&folder.join("."));
            }
            _ => {}
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            let (r, _) = ui.allocate_exact_size(vec2(140.0, 30.0), Sense::hover());
            ui.painter().text(
                r.left_center(),
                Align2::LEFT_CENTER,
                tr("How often"),
                theme::regular(13.0),
                t.text,
            );
            let opts = [
                (Every::Daily, tr("Daily")),
                (Every::Weekly, tr("Weekly")),
                (Every::Monthly, tr("Monthly")),
            ];
            let mut every = self.backup.every;
            if widgets::segmented(ui, t, &mut every, &opts) {
                self.backup.every = every;
                self.backup.save(&mut self.store);
            }
        });
        ui.add_space(12.0);
        if let Some(e) = self.backup.error.clone() {
            crate::transfer::line(ui, t, trm(&e));
        } else if self.backup.running() {
            crate::transfer::line(ui, t, tr("Backing up"));
        } else if let Some(day) = self.backup.last
            && let Ok(z) = day.to_zoned(jiff::tz::TimeZone::system())
        {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    egui::RichText::new(ph::CHECK_CIRCLE)
                        .font(theme::regular(16.0))
                        .color(t.accent),
                );
                let when = crate::i18n::date(&z, "%-d %b %Y");
                crate::transfer::line(ui, t, trf!("Last backup {when}"));
            });
        }
    }

    fn pick_backup_folder(&mut self) {
        if self.backup.picking.is_some() || crate::app::headless() {
            return;
        }
        let start = self
            .backup
            .folder
            .clone()
            .filter(|f| f.is_dir())
            .or_else(|| {
                std::env::var_os("HOME")
                    .or_else(|| std::env::var_os("USERPROFILE"))
                    .map(PathBuf::from)
            })
            .unwrap_or_default();
        self.backup.picking = Some(crate::settings::pick_folder(tr("Choose a backup folder"), &start));
    }

    /// Points the backup at `folder` and turns it on (tests and stills).
    #[cfg(test)]
    pub(crate) fn set_backup_folder(&mut self, folder: PathBuf, every: Every) {
        self.backup.folder = Some(folder);
        self.backup.every = every;
        self.backup.on = true;
        self.backup.last = None;
        self.backup.save(&mut self.store);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Driver;

    #[test]
    fn turning_it_on_backs_up_at_once_and_remembers_the_settings() {
        let mut d = Driver::new("routine-backup");
        let folder = d.app.store.dir().join("synced");
        std::fs::create_dir_all(&folder).unwrap();
        d.app.set_backup_folder(folder.clone(), Every::Monthly);
        d.wait(|a| a.backup.last.is_some() && !a.backup.running());
        let files: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().collect();
        assert_eq!(files.len(), 1, "one backup");
        transfer::verify(&files[0].path()).unwrap();
        let again = Routine::load(&d.app.store);
        assert!(again.on);
        assert_eq!(again.folder.as_deref(), Some(folder.as_path()));
        assert_eq!(again.every, Every::Monthly);
        // A folder that's gone is reported, not made.
        let gone = d.app.store.dir().join("unplugged");
        d.app.set_backup_folder(gone.clone(), Every::Daily);
        d.wait(|a| a.backup.error.is_some());
        assert!(!gone.exists());
    }
}
