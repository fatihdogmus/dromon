//! The address bar driven headless through the real view and `on_key`, on the demo fixture: the
//! current folder's crumb and ⌘L open it, a pasted path replaces the one shown, Return goes to a
//! folder or a file's folder, a path that leads nowhere says so under the field, and Escape or
//! Tab puts the breadcrumbs back.

use rune::{ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

use crate::state::App;
use crate::{app, scenes};

const SIZE: (f32, f32) = (1080.0, 680.0);

fn runtime() -> Runtime<App> {
    let mut rt = app().headless_runtime(SIZE, Env::new(true, 1.0));
    rt.update(|s, _| *s = scenes::base());
    settle(&mut rt);
    rt
}

fn settle(rt: &mut Runtime<App>) {
    for _ in 0..4 {
        rt.frame(0.25);
    }
}

fn click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key:?}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

/// ⌘ on macOS, Ctrl elsewhere, as the platform reports the primary modifier.
fn primary() -> Mods {
    let mac = cfg!(target_os = "macos");
    Mods { cmd: true, logo: mac, ctrl: !mac, ..Mods::default() }
}

fn key(rt: &mut Runtime<App>, k: Key, mods: Mods) {
    rt.key(KeyEvent { key: k, mods });
    settle(rt);
}

fn element(rt: &Runtime<App>, k: &str) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(k) && !e.exiting)
}

fn shown(rt: &Runtime<App>, k: &str) -> bool {
    element(rt, k).is_some()
}

fn cwd(rt: &Runtime<App>) -> String {
    rt.state.conn().map(|c| c.cwd.to_string()).unwrap_or_default()
}

/// prod on screen, at its site: crumbs prod › var › www › site.
fn on_prod() -> Runtime<App> {
    let mut rt = runtime();
    click(&mut rt, "host-prod");
    assert_eq!(cwd(&rt), "/var/www/site");
    rt
}

#[test]
fn the_current_crumb_opens_the_field_and_a_pasted_folder_path_goes_there() {
    let mut rt = on_prod();
    let crumb = element(&rt, "crumb-3").expect("the current folder's crumb");
    assert_eq!((crumb.role, crumb.label.as_deref()), ("button", Some("site")));
    click(&mut rt, "crumb-3");
    assert!(shown(&rt, "tb-address") && !shown(&rt, "crumb-0"), "the field in the breadcrumbs' place");
    assert_eq!(rt.presented_focus_key(), Some("tb-address-input"));
    assert_eq!(rt.state.ui.address.edit.text, "/var/www/site");
    // All of it selected: a paste replaces it.
    rt.paste("/var/www/site/releases/20261125-1348");
    settle(&mut rt);
    assert_eq!(rt.state.ui.address.edit.text, "/var/www/site/releases/20261125-1348");
    key(&mut rt, Key::Enter, Mods::default());
    assert_eq!(cwd(&rt), "/var/www/site/releases/20261125-1348");
    assert!(!shown(&rt, "tb-address") && shown(&rt, "crumb-5"), "the breadcrumbs are back");
    assert!(rt.find("rows/index.html").is_some(), "the folder is listed");
    assert_ne!(rt.presented_focus_key(), Some("tb-address-input"));
}

#[test]
fn a_file_path_selects_the_file_in_its_folder_and_downloads_it() {
    let mut rt = on_prod();
    click(&mut rt, "rows/releases");
    key(&mut rt, Key::Command('l'), primary());
    assert_eq!(rt.presented_focus_key(), Some("tb-address-input"), "⌘L opens it");
    key(&mut rt, Key::Text("~/robots.txt".into()), Mods::default());
    key(&mut rt, Key::Enter, Mods::default());
    assert_eq!(cwd(&rt), "/var/www/site");
    let c = rt.state.conn().unwrap();
    assert_eq!(c.selection.cursor(), Some("robots.txt"));
    assert!(c.selection.contains("robots.txt"), "selected");
    assert_eq!(rt.state.transfers.jobs.len(), 1, "it downloads");
    assert_eq!(rt.state.transfers.jobs[0].title, "robots.txt");
}

#[test]
fn a_path_that_leads_nowhere_says_so_and_escape_puts_the_breadcrumbs_back() {
    let mut rt = on_prod();
    key(&mut rt, Key::Command('l'), primary());
    key(&mut rt, Key::Text("/var/www/site/missing.log".into()), Mods::default());
    key(&mut rt, Key::Enter, Mods::default());
    assert_eq!(cwd(&rt), "/var/www/site", "it stays where it was");
    let error = element(&rt, "tb-address-error").expect("the error under the field");
    assert_eq!((error.role, error.label.as_deref()), ("alert", Some("/var/www/site/missing.log doesn't exist")));
    assert_eq!(rt.presented_focus_key(), Some("tb-address-input"), "the keyboard stays, to fix the path");
    // Typing clears it.
    key(&mut rt, Key::Backspace, Mods::default());
    assert!(!shown(&rt, "tb-address-error"));
    key(&mut rt, Key::Escape, Mods::default());
    assert!(!shown(&rt, "tb-address") && shown(&rt, "crumb-3"));
    assert!(!rt.state.text_focused(), "the list's keys work again");
}

#[test]
fn tab_out_of_the_field_puts_the_breadcrumbs_back() {
    let mut rt = on_prod();
    key(&mut rt, Key::Command('l'), primary());
    assert!(shown(&rt, "tb-address"));
    key(&mut rt, Key::Tab, Mods::default());
    assert!(!shown(&rt, "tb-address") && shown(&rt, "crumb-3"));
    assert!(!rt.state.ui.address.is_open());
}
