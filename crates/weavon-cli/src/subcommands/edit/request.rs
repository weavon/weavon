use super::{MAX_BYTES, WORDING, app, read};
use crate::Result;
use std::fs;
use std::path::{Path, PathBuf};
use weavon::error;
use weavon::shared::sha256_hex;

pub(super) struct Request {
    path: PathBuf,
    intent: String,
    #[cfg(unix)]
    _root: nix::fcntl::Flock<fs::File>,
}

impl Request {
    #[inline(never)]
    pub(super) fn new(id: &str, intent: String) -> Result<Self> {
        let root = std::env::current_dir()
            .map_err(app)?
            .canonicalize()
            .map_err(app)?;
        #[cfg(unix)]
        let (principal, handle) = {
            use std::os::unix::fs::MetadataExt;
            let file = fs::File::open(&root).map_err(app)?;
            let handle = nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusive)
                .map_err(|(_, e)| app(e))?;
            let m = handle.metadata().map_err(app)?;
            (
                format!("{}-{}-{}", nix::unistd::Uid::effective(), m.dev(), m.ino()),
                handle,
            )
        };
        #[cfg(not(unix))]
        let principal = std::env::var("USERPROFILE").map_err(app)?;
        let key = sha256_hex(format!("{principal}\0{}\0{id}", root.display()).as_bytes());
        Ok(Self {
            path: root.join(weavon_data::concat2(".weavon-request-", &key)),
            intent,
            #[cfg(unix)]
            _root: handle,
        })
    }

    #[inline(never)]
    pub(super) fn replay(
        &self,
        source: &str,
        target: &Path,
        replace: bool,
    ) -> Result<Option<Vec<u8>>> {
        let done = self.path.with_extension("done");
        let committed = done.try_exists().map_err(app)?;
        let record = if committed { &done } else { &self.path };
        if !record.try_exists().map_err(app)? {
            return Ok(None);
        }
        if super::super::publish::regular(record).is_none() {
            return Err(error::conflict().into());
        }
        let bytes = read(record, 256).map_err(|_| error::conflict())?;
        let text = std::str::from_utf8(&bytes).map_err(|_| error::conflict())?;
        let mut lines = text.lines();
        if lines.next() != Some(&self.intent) {
            return Err(error::conflict().into());
        }
        let before = lines.next().ok_or_else(error::conflict)?;
        let after = lines.next().ok_or_else(error::conflict)?;
        if source != before && !(replace && source == after) {
            return Err(error::conflict().into());
        }
        if target.try_exists().map_err(app)? {
            let saved = super::super::publish::stable_read(target, MAX_BYTES)
                .ok_or_else(error::conflict)?;
            if sha256_hex(&saved) == after {
                if !committed {
                    self.commit()?;
                }
                return Ok(Some(saved));
            }
            if !replace {
                return Err(error::conflict().into());
            }
        }
        if committed || source != before {
            return Err(error::conflict().into());
        }
        Ok(None)
    }

    #[inline(never)]
    pub(super) fn reserve(&self, before: &str, after: &str) -> Result<()> {
        let mut data = String::with_capacity(self.intent.len() + before.len() + after.len() + 3);
        for line in [self.intent.as_str(), before, after] {
            data.push_str(line);
            data.push('\n');
        }
        let temp = WORDING.stage(&self.path, data.as_bytes())?;
        if let Err(error) = fs::hard_link(&temp.0, &self.path)
            && (error.kind() != std::io::ErrorKind::AlreadyExists
                || read(&self.path, 256)? != data.as_bytes())
        {
            return Err(error::conflict().into());
        }
        WORDING.sync_parent(&self.path)
    }

    #[inline(never)]
    pub(super) fn commit(&self) -> Result<()> {
        let done = self.path.with_extension("done");
        if !done.try_exists().map_err(app)? {
            fs::rename(&self.path, &done).map_err(app)?;
        }
        WORDING.sync_parent(&done)
    }
}
