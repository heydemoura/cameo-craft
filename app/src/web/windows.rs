//! Another window is another tab. Each blank design takes the lowest free
//! number among the open tabs, as on the desktop.

use craft::egui;
use std::io;
use std::path::Path;

use crate::Studio;
use crate::sys::{self, fs::{File, TryLockError}};

pub(super) struct Slot(usize, #[expect(dead_code, reason = "holds the lease")] File);

#[derive(Default)]
pub(super) struct Windows {
    pub requested: bool,
}

impl Windows {
    pub fn number_designs(&mut self) {}

    pub fn number(&self) -> Option<Slot> {
        let dir = Path::new("/Data/Cameo Craft/windows");
        for number in 1.. {
            let file = File::options().read(true).write(true).create(true).truncate(false).open(dir.join(format!("{number}.lock"))).ok()?;
            match file.try_lock() {
                Ok(()) => return Some(Slot(number, file)),
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(_)) => return None,
            }
        }
        None
    }

    pub fn poll(&mut self, _: &egui::Context, light: bool) -> io::Result<()> {
        if std::mem::take(&mut self.requested) {
            sys::remember_mode(light);
            if !sys::new_window() { return Err(io::Error::other("The browser blocked it. Allow pop-ups for this page.")); }
        }
        Ok(())
    }
}

pub(super) fn untitled(slot: Option<&Slot>) -> String {
    match slot {
        Some(Slot(n, _)) if *n > 1 => format!("Untitled {n}"),
        _ => "Untitled".into(),
    }
}

impl Studio {
    /// Tell the page what it needs to know after every frame.
    pub(super) fn tend_page(&mut self) {
        sys::ready();
        if self.tabs.start { sys::title("Cameo Craft") } else { sys::title(&format!("{} — Cameo Craft", self.short_name())) }
        sys::unsaved(self.any_unsaved() || self.cutting);
        sys::remember_mode(self.env.mode == craft::theme::ModeChoice::Light);
        if let Some(problem) = sys::take_problem() { self.files.report(problem); }
    }
}
