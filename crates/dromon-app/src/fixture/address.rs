//! What is at the address bar's path on a fixture (`Command::Locate`), as a `stat` would say: the
//! entry its folder lists there, or a folder the fixture lists itself (the root, a folder whose
//! parent the fixture leaves out), else why it can't be.

use dromon_core::{Entry, EntryKind, Error, HostId, RemotePath};

use super::backend::Core;
use crate::state::ServiceEvent;

impl Core {
    /// A locate from window `Core::from`, answered at once.
    pub(super) fn locate(&mut self, host: HostId, path: RemotePath, out: &mut Vec<ServiceEvent>) {
        let found = if self.up(&host) { self.stat(&host, &path) } else { Err(Error::ConnectionLost) };
        out.push(ServiceEvent::Located { host, path, found });
    }

    fn stat(&self, host: &HostId, path: &RemotePath) -> Result<Entry, Error> {
        let tree = &self.transfers.tree;
        if let Some(entry) = tree.entry_at(host, path) {
            return Ok(entry);
        }
        tree.list(host, path)?;
        let name = path.file_name().unwrap_or("/").to_owned();
        Ok(Entry { name, kind: EntryKind::Dir, size: 0, mtime: None, mode: None, owner: None, group: None })
    }
}
