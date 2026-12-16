//! The toolbar's address bar, as in Explorer: a click on the current folder's crumb, ⌘L or the
//! palette's "Go to path…" turns the breadcrumbs into a field holding the folder on screen's
//! path, all of it selected, so a path pasted or typed replaces it. Return goes where the text
//! leads ([`resolve`]: `/…` as it is, `~` and `~/…` from the session's home, anything else from
//! the folder on screen). What is there is only known on the server, so the field waits for
//! `Command::Locate`'s answer ([`Phase::Checking`]):
//!
//! - a folder opens, as a crumb's does;
//! - a file shows in its folder, selected, and downloads, as opening its row does;
//! - nothing there (or a path that can't be read) keeps the field with the text, and says why
//!   under it until the text changes.
//!
//! Escape, or the keyboard leaving the field, puts the breadcrumbs back. Its phases are
//! [`Phase`], moved by the pure [`step`].

use dromon_core::{Entry, Error, HostId, RemotePath};
use dromon_transfer::RemoteItem;
use rune::TextEdit;

use super::{App, Command, Effect, Nav};

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;

/// Where the address bar is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// The breadcrumbs show.
    #[default]
    Off,
    /// The field is up; `error` says why the last path led nowhere.
    Editing { error: Option<String> },
    /// Return was pressed: the server is asked what is at `path` on `host`.
    Checking { host: HostId, path: RemotePath },
}

/// The address bar's state: its phase, the field, and what the server's answer asked of the
/// view ([`App::take_address_effects`]).
#[derive(Clone, Debug)]
pub struct Address {
    pub phase: Phase,
    pub edit: TextEdit,
    pending: Vec<Effect>,
}

impl Default for Address {
    fn default() -> Self {
        Address { phase: Phase::Off, edit: TextEdit::new(""), pending: Vec::new() }
    }
}

impl Address {
    pub fn is_open(&self) -> bool {
        self.phase != Phase::Off
    }

    /// Whether its field has the keyboard.
    pub fn focused(&self) -> bool {
        self.is_open() && self.edit.focused
    }

    /// Why the last path led nowhere, while the field still shows it.
    pub fn error(&self) -> Option<&str> {
        match &self.phase {
            Phase::Editing { error } => error.as_deref(),
            _ => None,
        }
    }

    /// Whether the server is being asked about the path.
    pub fn checking(&self) -> bool {
        matches!(self.phase, Phase::Checking { .. })
    }
}

/// What moves the address bar from phase to phase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The field opens with `text`, all selected, focused.
    Open(String),
    /// The field's text changed: the error goes.
    Edited,
    /// The server is asked about `path` on `host`.
    Check { host: HostId, path: RemotePath },
    /// The path led nowhere: the field stays, with its text, saying why.
    Failed(String),
    /// The breadcrumbs come back.
    Close,
}

/// The address bar's state machine.
pub fn step(a: &mut Address, ev: Event) {
    match ev {
        Event::Open(text) => {
            let mut edit = TextEdit::new(text.clone());
            edit.set_selection(0, text.len());
            edit.focused = true;
            a.edit = edit;
            a.phase = Phase::Editing { error: None };
        }
        _ if !a.is_open() => {}
        Event::Edited => {
            if let Phase::Editing { error } = &mut a.phase {
                *error = None;
            }
        }
        Event::Check { host, path } => a.phase = Phase::Checking { host, path },
        Event::Failed(why) => {
            a.phase = Phase::Editing { error: Some(why) };
            a.edit.focused = true;
        }
        Event::Close => {
            a.phase = Phase::Off;
            a.edit = TextEdit::new("");
        }
    }
}

/// The address bar's actions (`Action::Address`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddressAction {
    /// A click on the current folder's crumb, ⌘L, the palette's "Go to path…": the field, on
    /// the folder on screen's path.
    Open,
    /// The field's text changed.
    Edited,
    /// Return: go where the text leads.
    Go,
    /// Escape, or the keyboard left the field.
    Close,
}

/// Where a typed path leads from `cwd`: `/…` as it is, `~` and `~/…` from `home`, anything else
/// relative to `cwd` (`..` included). `None` for nothing typed, `~` without a known home, or
/// another user's `~name`.
pub fn resolve(typed: &str, cwd: &RemotePath, home: Option<&RemotePath>) -> Option<RemotePath> {
    let t = typed.trim();
    if t.is_empty() {
        return None;
    }
    if t == "~" {
        return home.cloned();
    }
    if let Some(rest) = t.strip_prefix("~/") {
        return home.map(|h| h.join(rest));
    }
    if t.starts_with('~') {
        return None;
    }
    Some(cwd.join(t))
}

/// One line naming a `Located` answer: its host and what was there, never the path.
pub fn trace_line(host: &HostId, found: &Result<Entry, Error>) -> String {
    let what = match found {
        Ok(e) if e.kind.is_dir_like() => "folder",
        Ok(_) => "file",
        Err(_) => "failed",
    };
    format!("Located host={host} found={what}")
}

impl App {
    /// The address bar's actions of [`App::act`].
    pub(super) fn address_action(&mut self, action: AddressAction) {
        match action {
            AddressAction::Open => {
                let Some(path) = self.conn().filter(|c| c.interactive()).map(|c| c.cwd.to_string()) else { return };
                // As the palette opens: the drawn menu and popovers close, the filter lets go.
                self.files.menu = None;
                self.transfers.open = false;
                self.ui.filter_edit.focused = false;
                self.ui.type_select.reset();
                step(&mut self.ui.address, Event::Open(path));
            }
            AddressAction::Edited => step(&mut self.ui.address, Event::Edited),
            AddressAction::Go => self.address_go(),
            AddressAction::Close => step(&mut self.ui.address, Event::Close),
        }
    }

    /// Where the field's text leads, while it's up on a connected host: `Ok(None)` for nothing
    /// typed, `Err` with why for a text that isn't a path here.
    pub(super) fn address_target(&self) -> Result<Option<RemotePath>, String> {
        let Some(c) = self.conn().filter(|c| c.interactive()) else { return Err(Error::ConnectionLost.to_string()) };
        let typed = self.ui.address.edit.text.trim();
        if typed.is_empty() {
            return Ok(None);
        }
        match resolve(typed, &c.cwd, c.home.as_ref()) {
            Some(path) => Ok(Some(path)),
            None => Err(format!("“{typed}” isn't a path Dromon can follow: type it from / instead")),
        }
    }

    /// Return in the field: nothing typed, or the folder on screen, puts the breadcrumbs back;
    /// another path is asked about.
    fn address_go(&mut self) {
        if !matches!(self.ui.address.phase, Phase::Editing { .. }) {
            return;
        }
        let path = match self.address_target() {
            Ok(Some(path)) => path,
            Ok(None) => return step(&mut self.ui.address, Event::Close),
            Err(why) => return step(&mut self.ui.address, Event::Failed(why)),
        };
        let Some(c) = self.conn() else { return };
        if path == c.cwd {
            return step(&mut self.ui.address, Event::Close);
        }
        let host = c.host.clone();
        step(&mut self.ui.address, Event::Check { host: host.clone(), path: path.clone() });
        self.send(Command::Locate { host, path });
    }

    /// The server's answer about `path` on `host`: only the one the field waits for counts.
    pub(super) fn located(&mut self, host: HostId, path: RemotePath, found: Result<Entry, Error>) {
        let asked = matches!(&self.ui.address.phase, Phase::Checking { host: h, path: p } if *h == host && *p == path);
        if !asked {
            return;
        }
        let entry = match found {
            Ok(entry) => entry,
            Err(error) => return step(&mut self.ui.address, Event::Failed(error.to_string())),
        };
        step(&mut self.ui.address, Event::Close);
        let mut fx = Vec::new();
        if entry.kind.is_dir_like() {
            self.navigate_selecting(path, Nav::Visit, None, &mut fx);
        } else {
            let item = RemoteItem { path: path.clone(), kind: entry.kind, size: entry.size };
            self.reveal_remote(host.clone(), path, &mut fx);
            self.download_items(host, vec![item]);
            fx.push(Effect::Blur);
        }
        self.ui.address.pending.extend(fx);
    }

    /// What the server's answer asked of the view since it last looked (scroll the list, hand
    /// it the keyboard, show the file's row): [`App::act`] returns it with its own, and
    /// `RuneSink` carries it out after each event.
    pub fn take_address_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.ui.address.pending)
    }
}
