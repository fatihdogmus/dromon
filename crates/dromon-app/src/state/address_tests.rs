//! The address bar: its state machine, where a typed path leads, and what the server's answer
//! does, on the demo fixture (prod's home is /var/www/site) and on a recorder for answers that
//! come later or not at all.

use std::path::PathBuf;

use dromon_core::{ConnStatus, EntryKind};
use dromon_transfer::{JobKind, JobRequest};

use super::*;
use crate::fixture;
use crate::state::{Action, Recorder, ServiceEvent, Shortcut, TransferCommand};

const SITE: &str = "/var/www/site";

fn prod() -> HostId {
    HostId("prod".into())
}

fn p(s: &str) -> RemotePath {
    RemotePath::new(s)
}

/// The demo on prod's site.
fn on_prod() -> App {
    let mut s = fixture::app(fixture::demo());
    s.act(Action::SelectHost(prod()));
    s
}

fn bar(s: &mut App, a: AddressAction) -> Vec<Effect> {
    s.act(Action::Address(a))
}

/// Opens the field and types `text` into it (replacing the path), as its change handler does.
fn type_path(s: &mut App, text: &str) {
    bar(s, AddressAction::Open);
    s.ui.address.edit = TextEdit::new(text);
    s.ui.address.edit.focused = true;
    bar(s, AddressAction::Edited);
}

fn cwd(s: &App) -> String {
    s.conn().unwrap().cwd.to_string()
}

fn file(name: &str, size: u64) -> Entry {
    Entry { name: name.into(), kind: EntryKind::File, size, mtime: None, mode: None, owner: None, group: None }
}

/// The demo on prod's site; later commands go to the returned recorder, so answers come only
/// when the test applies them.
fn waiting() -> (App, Recorder) {
    let mut s = on_prod();
    s.downloads = PathBuf::from("/Users/me/Downloads");
    let rec = Recorder::default();
    s.backend = Box::new(rec.clone());
    (s, rec)
}

#[test]
fn the_state_machine_opens_all_selected_fails_and_closes() {
    let mut a = Address::default();
    for ev in [Event::Edited, Event::Failed("no".into()), Event::Check { host: prod(), path: p("/x") }] {
        step(&mut a, ev);
        assert_eq!(a.phase, Phase::Off, "closed: nothing but Open moves it");
    }
    step(&mut a, Event::Open(SITE.into()));
    assert_eq!(a.phase, Phase::Editing { error: None });
    assert!(a.focused(), "the field takes the keyboard");
    assert_eq!((a.edit.anchor, a.edit.focus), (0, SITE.len()), "all of it selected, so a paste replaces it");
    step(&mut a, Event::Check { host: prod(), path: p("/nope") });
    assert!(a.checking() && a.error().is_none());
    a.edit.focused = false;
    step(&mut a, Event::Failed("/nope doesn't exist".into()));
    assert_eq!(a.error(), Some("/nope doesn't exist"));
    assert!(a.focused(), "the keyboard stays to fix the path");
    assert_eq!(a.edit.text, SITE, "the text is kept");
    step(&mut a, Event::Edited);
    assert_eq!(a.phase, Phase::Editing { error: None }, "changing the text clears the error");
    step(&mut a, Event::Close);
    assert!(!a.is_open() && !a.focused() && a.edit.text.is_empty());
}

#[test]
fn paths_resolve_from_the_folder_and_home() {
    let (cwd, home) = (p("/var/www/site"), p("/home/deploy"));
    let r = |t: &str| resolve(t, &cwd, Some(&home)).map(|p| p.to_string());
    assert_eq!(r("/etc/nginx/").as_deref(), Some("/etc/nginx"));
    assert_eq!(r("assets").as_deref(), Some("/var/www/site/assets"));
    assert_eq!(r("../..").as_deref(), Some("/var"));
    assert_eq!(r("~").as_deref(), Some("/home/deploy"));
    assert_eq!(r("~/").as_deref(), Some("/home/deploy"));
    assert_eq!(r(" ~/logs/../www ").as_deref(), Some("/home/deploy/www"));
    assert_eq!(r("~root"), None, "another user's home isn't known");
    assert_eq!(r("  "), None);
    assert_eq!(resolve("~/x", &cwd, None), None, "no home yet");
}

#[test]
fn it_opens_on_the_folder_on_screen_and_only_while_connected() {
    let mut s = on_prod();
    s.act(Action::ToggleTransfers);
    s.act(Action::OpenFilter);
    s.shortcut(Shortcut::GoToPath, 0.0);
    assert!(!s.ui.address.is_open(), "⌘L is the filter field's own while it has the keyboard");
    s.act(Action::CloseFilter);
    s.shortcut(Shortcut::GoToPath, 0.0);
    assert!(s.ui.address.focused(), "⌘L opens it");
    assert_eq!(s.ui.address.edit.text, SITE);
    assert!(!s.transfers.open, "the popover closes");
    assert!(s.text_focused(), "its field counts as a text field");
    s.act(Action::Click { name: "index.html".into(), extend: false, toggle: false });
    s.shortcut(Shortcut::File(super::super::keys::FileKey::Delete), 0.0);
    assert!(s.ui.sheets.open().is_none(), "the list's keys don't run while it has the keyboard");
    bar(&mut s, AddressAction::Close);
    assert!(!s.ui.address.is_open() && !s.text_focused());
    // No host on screen, or one reconnecting: nothing to type a path on.
    let mut w = fixture::app(fixture::demo());
    bar(&mut w, AddressAction::Open);
    assert!(!w.ui.address.is_open());
    s.apply(ServiceEvent::Status { host: prod(), status: ConnStatus::Reconnecting { attempt: 1 } });
    bar(&mut s, AddressAction::Open);
    assert!(!s.ui.address.is_open());
}

#[test]
fn a_folder_path_opens_the_folder() {
    let mut s = on_prod();
    type_path(&mut s, "/var/www/site/releases/");
    let fx = bar(&mut s, AddressAction::Go);
    assert_eq!(cwd(&s), "/var/www/site/releases");
    assert!(!s.ui.address.is_open(), "the breadcrumbs are back");
    assert!(fx.contains(&Effect::ScrollTop) && fx.contains(&Effect::Blur), "{fx:?}");
    assert!(s.conn().unwrap().history.can_back(), "a visit: Back returns");
    // Relative to the folder on screen, and from home.
    type_path(&mut s, "../assets");
    bar(&mut s, AddressAction::Go);
    assert_eq!(cwd(&s), "/var/www/site/assets");
    type_path(&mut s, "~/releases/20261125-1348");
    bar(&mut s, AddressAction::Go);
    assert_eq!(cwd(&s), "/var/www/site/releases/20261125-1348");
    type_path(&mut s, "/");
    bar(&mut s, AddressAction::Go);
    assert_eq!(cwd(&s), "/", "the root is a folder too");
}

#[test]
fn a_file_path_shows_the_file_in_its_folder_and_downloads_it() {
    let mut s = on_prod();
    type_path(&mut s, "  /var/www/site/releases/20261125-1348/index.html ");
    bar(&mut s, AddressAction::Go);
    assert_eq!(cwd(&s), "/var/www/site/releases/20261125-1348", "its folder opens");
    let c = s.conn().unwrap();
    assert_eq!(c.selection.cursor(), Some("index.html"), "the file is selected");
    assert!(c.selection.contains("index.html"));
    assert!(!s.ui.address.is_open());
    let downloads: Vec<&str> =
        s.transfers.jobs.iter().filter(|j| j.kind == JobKind::Download).map(|j| j.title.as_str()).collect();
    assert_eq!(downloads, ["index.html"], "it downloads, as opening its row does");
}

#[test]
fn a_file_in_the_folder_on_screen_is_selected_there() {
    let (mut s, rec) = waiting();
    let back = s.conn().unwrap().history.can_back();
    type_path(&mut s, "robots.txt");
    bar(&mut s, AddressAction::Go);
    assert_eq!(rec.sent(), [Command::Locate { host: prod(), path: p("/var/www/site/robots.txt") }]);
    assert!(s.ui.address.checking(), "it waits for the server");
    s.apply(ServiceEvent::Located {
        host: prod(),
        path: p("/var/www/site/robots.txt"),
        found: Ok(file("robots.txt", 68)),
    });
    // The service's answer comes outside any action: its effects wait for the view.
    let fx = s.take_address_effects();
    assert_eq!(fx, [Effect::Reveal("robots.txt".into()), Effect::Blur]);
    assert_eq!(cwd(&s), SITE, "no navigation");
    assert_eq!(s.conn().unwrap().history.can_back(), back, "no history entry");
    assert_eq!(s.conn().unwrap().selection.cursor(), Some("robots.txt"));
    let started: Vec<JobRequest> = rec
        .sent()
        .into_iter()
        .filter_map(|c| match c {
            Command::Transfer(TransferCommand::Start(req)) => Some(req),
            _ => None,
        })
        .collect();
    let [JobRequest::Download { host, items, into }] = &started[..] else { panic!("{started:?}") };
    assert_eq!((host, into), (&prod(), &PathBuf::from("/Users/me/Downloads")));
    assert_eq!(items.len(), 1);
    assert_eq!((items[0].path.as_str(), items[0].size), ("/var/www/site/robots.txt", 68));
}

#[test]
fn a_path_that_leads_nowhere_keeps_the_field_and_says_why() {
    let mut s = on_prod();
    type_path(&mut s, "/var/www/site/missing.log");
    bar(&mut s, AddressAction::Go);
    assert_eq!(cwd(&s), SITE, "it stays where it was");
    assert_eq!(s.ui.address.error(), Some("/var/www/site/missing.log doesn't exist"));
    assert!(s.ui.address.focused());
    assert_eq!(s.ui.address.edit.text, "/var/www/site/missing.log", "kept, to fix");
    assert!(s.transfers.jobs.is_empty(), "nothing downloads");
    bar(&mut s, AddressAction::Edited);
    assert_eq!(s.ui.address.error(), None);
    // Another user's ~ isn't followed.
    type_path(&mut s, "~root/.ssh");
    bar(&mut s, AddressAction::Go);
    assert_eq!(s.ui.address.error(), Some("“~root/.ssh” isn't a path Dromon can follow: type it from / instead"));
}

#[test]
fn nothing_typed_or_the_folder_on_screen_just_closes_it() {
    let (mut s, rec) = waiting();
    for typed in ["", "   ", SITE, "."] {
        type_path(&mut s, typed);
        bar(&mut s, AddressAction::Go);
        assert!(!s.ui.address.is_open(), "{typed:?}");
    }
    assert!(rec.sent().is_empty(), "nothing asked: {:?}", rec.sent());
}

#[test]
fn only_the_answer_the_field_waits_for_counts() {
    let (mut s, rec) = waiting();
    type_path(&mut s, "/var/www/site/releases");
    bar(&mut s, AddressAction::Go);
    let on = |host: &str, path: &str| ServiceEvent::Located {
        host: HostId(host.into()),
        path: p(path),
        found: Ok(Entry { kind: EntryKind::Dir, ..file("x", 0) }),
    };
    let dir = |path: &str| on("prod", path);
    // Return again while it waits asks nothing more.
    bar(&mut s, AddressAction::Go);
    assert_eq!(rec.sent().len(), 1);
    // Another path's answer, or another host's, changes nothing.
    s.apply(dir("/var/www/site/assets"));
    s.apply(on("nas", "/var/www/site/releases"));
    assert!(s.ui.address.checking());
    // Escape while it waits: the answer that comes later is ignored.
    bar(&mut s, AddressAction::Close);
    s.apply(dir("/var/www/site/releases"));
    assert_eq!(cwd(&s), SITE);
    assert!(s.take_address_effects().is_empty());
    assert_eq!(rec.sent().len(), 1, "nothing listed");
    // Waited for: the folder opens, listed and scrolled to its top.
    type_path(&mut s, "/var/www/site/releases");
    bar(&mut s, AddressAction::Go);
    s.apply(dir("/var/www/site/releases"));
    assert_eq!(cwd(&s), "/var/www/site/releases");
    assert_eq!(rec.sent().last(), Some(&Command::List { host: prod(), path: p("/var/www/site/releases") }));
    assert_eq!(s.take_address_effects(), [Effect::ScrollTop, Effect::Blur]);
}

#[test]
fn a_lost_connection_says_so() {
    let (mut s, _rec) = waiting();
    type_path(&mut s, "/etc");
    bar(&mut s, AddressAction::Go);
    s.apply(ServiceEvent::Located { host: prod(), path: p("/etc"), found: Err(Error::ConnectionLost) });
    assert_eq!(s.ui.address.error(), Some("The connection was lost"));
    assert_eq!(cwd(&s), SITE);
}
