//! The update window: the notice at opening and Help › Check for updates.

use craft::egui::Ui;
use craft::theme::variant::Tone;
use craft::ui::buttons::Link;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Gap, Pad, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::{Progress, Shade, Spinner, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::notices::Notice;
use craft::ui::sections::{DialogRole, FooterButton};

use super::{Found, Phase};
use crate::about;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Download and install.
    Update,
    /// Open the release in the browser.
    Page,
    Restart,
    /// Ask GitHub again.
    Check,
    /// Skip, cancel or close.
    Leave,
}

/// Shows whatever phase it is given. The window's updater owns the work.
pub(crate) struct UpdateDialog {
    pub(super) phase: Phase,
    pub(super) found: Option<Found>,
    /// Why this copy can't replace itself.
    pub(super) blocked: Option<String>,
    /// Keep the notice away when the app opens.
    pub(super) quiet: bool,
    /// Picked while the dialog stays open.
    pub(super) picked: Option<Choice>,
    pub(super) open: bool,
}

fn megabytes(bytes: u64) -> String {
    format!("{:.0} MB", (bytes as f64 / 1e6).max(1.0))
}

impl UpdateDialog {
    /// The title and buttons of a phase, the main one first.
    pub(super) fn face(&self) -> (String, Vec<(&'static str, Choice)>) {
        let version = self.found.as_ref().map_or("", |found| found.version.as_str());
        let blocked = self.blocked.is_some();
        match &self.phase {
            Phase::Checking => ("Checking for updates".into(), vec![("Cancel", Choice::Leave)]),
            Phase::Current => (format!("{} is up to date", about::APP_NAME), vec![("Close", Choice::Leave)]),
            Phase::Unreachable(_) => ("Couldn’t check for updates".into(), vec![("Try again", Choice::Check), ("Close", Choice::Leave)]),
            Phase::Unconfirmed(version) => (format!("Couldn’t confirm {} {version}", about::APP_NAME), vec![("Try again", Choice::Check), ("Close", Choice::Leave)]),
            Phase::Offer if blocked => (format!("{} {version} is available", about::APP_NAME), vec![("Open download page", Choice::Page), ("Skip for now", Choice::Leave)]),
            Phase::Offer => (format!("{} {version} is available", about::APP_NAME), vec![("Update now", Choice::Update), ("Skip for now", Choice::Leave)]),
            Phase::Downloading { .. } => (format!("Updating to {version}"), vec![("Cancel", Choice::Leave)]),
            Phase::Installing => (format!("Updating to {version}"), vec![]),
            Phase::Ready => (format!("{} {version} is ready", about::APP_NAME), vec![("Restart now", Choice::Restart), ("Later", Choice::Leave)]),
            Phase::Failed(_) => ("The update didn’t finish".into(), vec![("Try again", Choice::Update), ("Open download page", Choice::Page), ("Close", Choice::Leave)]),
        }
    }

    fn body(&mut self, ui: &mut Ui) {
        Stack::new().id_salt("update").fill_width().pad(Pad::None).gap(Gap::Section).show(ui, |ui, _| match &self.phase {
            Phase::Checking => busy(ui, "Asking GitHub for the latest version…"),
            Phase::Current => { Text::new(format!("You have {}, the latest version.", about::VERSION)).show(ui); }
            Phase::Unreachable(why) => { Notice::new(Tone::Warn, why.clone()).show(ui); }
            Phase::Unconfirmed(version) => {
                Notice::new(Tone::Warn, format!("Version {version} couldn’t be confirmed as the original, so it wasn’t downloaded. A new release can take a while to be ready. Try again later.")).show(ui);
                Text::new(format!("You still have {}.", about::VERSION)).shade(Shade::Muted).show(ui);
            }
            Phase::Offer => {
                let Some(found) = &self.found else { return };
                Stack::new().id_salt("what").fill_width().pad(Pad::None).gap(Gap::Row).show(ui, |ui, _| {
                    Text::new(format!("You have {}.", about::VERSION)).shade(Shade::Muted).show(ui);
                    if !found.summary.is_empty() { Text::new(found.summary.clone()).show(ui); }
                    Link::new(format!("What’s new in {}", found.version)).url(found.page.clone()).show(ui);
                });
                if let Some(why) = &self.blocked { Notice::new(Tone::Warn, why.clone()).show(ui); }
                Checkbox::new(Bind::bound(&mut self.quiet)).label("Don’t show this notice when Cameo Craft opens").show(ui);
            }
            Phase::Downloading { done, total } => {
                let part = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                Progress::new(part).label("Download").sizing(Sizing::FillWidth).show(ui);
                Text::new(if *total > 0 { format!("Downloading, {} of {}", megabytes(*done), megabytes(*total)) } else { "Starting the download…".into() })
                    .shade(Shade::Muted).show(ui);
            }
            Phase::Installing => busy(ui, "Checking and installing…"),
            Phase::Ready => { Text::new("Restart to use it. You’ll be asked about unsaved designs first, and saved projects open again.").show(ui); }
            Phase::Failed(why) => {
                Notice::new(Tone::Warn, why.clone()).show(ui);
                Text::new(format!("You still have {}.", about::VERSION)).shade(Shade::Muted).show(ui);
            }
        });
    }
}

fn busy(ui: &mut Ui, words: &'static str) {
    Row::new().show(ui, |ui, _| {
        Spinner::new().show(ui);
        Text::new(words).show(ui);
    });
}

impl StackDialog for UpdateDialog {
    /// The choice, and whether to keep the notice away from now on.
    type Result = (Choice, bool);

    fn id(&self) -> DialogId {
        dialog_id("cameo.update")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<(Choice, bool)>> {
        let (title, choices) = self.face();
        let buttons: Vec<_> = choices.iter().enumerate().map(|(at, (label, choice))| {
            let role = match (at, choice) {
                (_, Choice::Leave) => DialogRole::Cancel,
                (0, _) => DialogRole::Accept,
                _ => DialogRole::Other,
            };
            // The work goes on in the same window.
            FooterButton::new(*label, role).stays_open(matches!(choice, Choice::Update | Choice::Check))
        }).collect();
        let mut open = self.open;
        let shown = Dialog::prompt(title).buttons(buttons).close_on_enter(choices.len() > 1).opened(Bind::bound(&mut open)).show(ui, |ui, _| self.body(ui));
        self.open = open;
        let picked = shown.output.picked.and_then(|at| choices.get(at)).map(|(_, choice)| *choice);
        if shown.output.closed.is_none() {
            self.picked = self.picked.or(picked);
            return None;
        }
        Some(DialogResult::Ok((picked.unwrap_or(Choice::Leave), self.quiet)))
    }
}
