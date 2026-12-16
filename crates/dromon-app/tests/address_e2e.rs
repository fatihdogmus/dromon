//! The address bar's `Command::Locate` end to end against the sshd fixture (`dromon-testkit`:
//! the Docker image, or the native sshd): the real service thread with its connection tasks, the
//! system `ssh`, and SFTP to the fixture. Commands go in through the service's channel as the UI
//! sends them; the `Located` events coming back are what the address bar acts on.
//!
//! Each test writes its own ssh config (one key-auth alias, `fx-key`, with a private
//! `known_hosts`) and works in its own scratch folder on the server: a folder, a file of known
//! size, and a link to the folder.
//!
//! When the backend can't run every test prints a skip line and passes
//! (`DROMON_REQUIRE_DOCKER=1` fails).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use dromon_app::service::{self, Config, Sink};
use dromon_app::state::{Backend, Command, ServiceEvent};
use dromon_core::{ConnStatus, Entry, EntryKind, Error, HostId, RemotePath};
use dromon_testkit::{Fixture, NULL_DEVICE, Role, copy_private_key};

const HELPER: &str = env!("CARGO_BIN_EXE_dromon");
const WAIT: Duration = Duration::from_secs(60);

fn host() -> HostId {
    HostId("fx-key".into())
}

#[derive(Clone)]
struct TestSink(mpsc::Sender<ServiceEvent>);

impl Sink for TestSink {
    fn emit(&self, ev: ServiceEvent) {
        let _ = self.0.send(ev);
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    backend: service::ChannelBackend,
    events: mpsc::Receiver<ServiceEvent>,
    /// This test's folder on the server.
    scratch: RemotePath,
    /// Every connection-log line (ssh's stderr among them) and prompt, for failure messages.
    log: Vec<String>,
}

impl Harness {
    /// The service with a fresh scratch folder holding `docs/`, `notes.txt` (6 bytes) and
    /// `link` → `docs`; connected when `connect`.
    fn new(name: &str, connect: bool) -> Option<Harness> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let fx = rt.block_on(dromon_testkit::fixture(name))?;
        let dir = tempfile::tempdir().unwrap();
        let config = write_ssh_config(fx, dir.path());
        let (tx, events) = mpsc::channel();
        let (backend, commands) = service::channel();
        let cfg = Config {
            ssh: dromon_ssh::ssh_program(),
            helper_exe: PathBuf::from(HELPER),
            verbose: false,
            config_file: Some(config),
            discover: None,
            hosts_file: None,
            hosts: vec![dromon_core::HostSpec::from_config_alias("fx-key")],
            without_env: vec!["SSH_AUTH_SOCK".into()],
            editing_root: None,
        };
        service::start(commands, TestSink(tx), cfg).expect("start the service thread");
        let scratch = fx.path(Role::Key, &format!("scratch/address-{name}-{}", std::process::id()));
        // `exec` runs as root: the files go to the user the app signs in as.
        let make = format!(
            "rm -rf '{d}' && mkdir -p '{d}/docs' && cd '{d}' && printf 'hello\\n' > notes.txt \
             && ln -s docs link && chown -R {owner} '{d}'",
            d = scratch.as_str(),
            owner = fx.owner(Role::Key),
        );
        fx.exec(&["sh", "-c", &make]).unwrap();
        let mut h = Harness { _dir: dir, backend, events, scratch, log: Vec::new() };
        if connect {
            h.backend.send(Command::Connect { host: host() });
            h.wait_for("the connection to open", |ev| matches!(ev, ServiceEvent::Opened { .. }).then_some(()));
        }
        Some(h)
    }

    /// The first event `pick` takes, skipping others.
    fn wait_for<T>(&mut self, what: &str, mut pick: impl FnMut(&ServiceEvent) -> Option<T>) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let ev = self
                .events
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("timed out waiting for {what}\nconnection log:\n{}", self.log.join("\n")));
            match &ev {
                ServiceEvent::Log { host, line } => self.log.push(format!("[{}] {line}", host.0)),
                ServiceEvent::Prompt(p) => self.log.push(format!("unexpected prompt: {p:?}")),
                ServiceEvent::Status { status: ConnStatus::Failed(why), .. } => {
                    panic!("the connection failed: {why}\nconnection log:\n{}", self.log.join("\n"))
                }
                _ => {}
            }
            if let Some(found) = pick(&ev) {
                return found;
            }
        }
    }

    /// What the service says is at the scratch folder's `name`.
    fn locate(&mut self, name: &str) -> Result<Entry, Error> {
        let path = self.scratch.join(name);
        self.backend.send(Command::Locate { host: host(), path: path.clone() });
        self.wait_for("the answer", |ev| match ev {
            ServiceEvent::Located { host: h, path: p, found } if *h == host() && *p == path => Some(found.clone()),
            _ => None,
        })
    }
}

fn write_ssh_config(fx: &Fixture, dir: &Path) -> PathBuf {
    let key = dir.join("id_ed25519");
    copy_private_key(&fx.key(), &key).unwrap();
    let mut config = String::new();
    writeln!(
        config,
        "Host fx-key\n    HostName {}\n    Port {}\n    User {}",
        fx.host(),
        fx.port(),
        fx.user(Role::Key)
    )
    .unwrap();
    writeln!(
        config,
        "    IdentityFile {}\n    IdentitiesOnly yes\n    PreferredAuthentications publickey",
        key.display()
    )
    .unwrap();
    writeln!(
        config,
        "    UserKnownHostsFile {}\n    GlobalKnownHostsFile {NULL_DEVICE}",
        dir.join("known_hosts").display()
    )
    .unwrap();
    writeln!(config, "    StrictHostKeyChecking accept-new\n    UpdateHostKeys no").unwrap();
    let path = dir.join("ssh_config");
    std::fs::write(&path, config).unwrap();
    path
}

#[test]
fn a_folder_a_file_and_a_link_to_a_folder_are_told_apart() {
    let Some(mut h) = Harness::new("address_kinds", true) else { return };
    let docs = h.locate("docs").unwrap();
    assert_eq!(docs.kind, EntryKind::Dir, "{docs:?}");
    let notes = h.locate("notes.txt").unwrap();
    assert_eq!((notes.kind, notes.size), (EntryKind::File, 6), "{notes:?}");
    let link = h.locate("link").unwrap();
    assert_eq!(link.kind, EntryKind::Dir, "a link is followed to what it names: {link:?}");
}

#[test]
fn nothing_there_says_so_and_without_a_connection_it_fails_at_once() {
    let Some(mut h) = Harness::new("address_missing", true) else { return };
    let missing = h.locate("gone.txt");
    assert!(matches!(missing, Err(Error::NotFound(_))), "{missing:?}");
    let Some(mut h) = Harness::new("address_offline", false) else { return };
    assert_eq!(h.locate("notes.txt"), Err(Error::ConnectionLost));
}
