//! What is at the address bar's path (`Command::Locate`): one `stat` on the host's SFTP session,
//! symlinks followed, in a task of its own so listings, prompts and operations keep flowing. The
//! answer goes to the window that asked; nothing about the path is logged.

use std::collections::HashMap;

use dromon_core::{Error, HostId, RemotePath};
use dromon_sftp::Sftp;

use super::Sink;
use super::conn::{ConnCmd, ConnHandle};
use crate::state::{ServiceEvent, WindowId};

/// A locate from window `from`: the host's task asks its session; a host without one isn't
/// connected, and the answer is [`Error::ConnectionLost`] at once.
pub(super) fn route<S: Sink>(
    from: WindowId,
    host: HostId,
    path: RemotePath,
    conns: &HashMap<HostId, ConnHandle>,
    sink: &S,
) {
    let sent = conns.get(&host).is_some_and(|c| c.cmds.send(ConnCmd::Locate(from, path.clone())).is_ok());
    if !sent {
        sink.emit_to(from, ServiceEvent::Located { host, path, found: Err(Error::ConnectionLost) });
    }
}

/// Asks `sftp` what is at `path` for `window` (none: the session is down, and it fails at once).
pub fn locate<S: Sink>(window: WindowId, path: RemotePath, sftp: Option<Sftp>, host: &HostId, sink: &S) {
    let host = host.clone();
    let Some(sftp) = sftp else {
        return sink.emit_to(window, ServiceEvent::Located { host, path, found: Err(Error::ConnectionLost) });
    };
    let sink = sink.clone();
    tokio::spawn(async move {
        let found = sftp.stat(&path).await;
        sink.emit_to(window, ServiceEvent::Located { host, path, found });
    });
}
