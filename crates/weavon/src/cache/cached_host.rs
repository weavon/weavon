//! The host that reads files through a shared [`BatchCache`].

use std::io;
use std::path::Path;
use std::sync::Arc;

use weavon_ast::Text;
use weavon_core::{
    CapabilityPolicy, ConfiguredNativeHost, FetchRequest, FetchResponse, Host, NetworkPolicy,
    PolicyHost, Result,
};

use super::{BatchCache, FileKey};

/// A host that reads files through a shared [`BatchCache`] and forwards
/// each other call to an inner host without a change.
///
/// The cache reads the real file system. So when the inner host is in
/// sandbox mode, each read goes to the inner host, and the cache is not
/// used. A relative path is relative to the working directory of the inner
/// host, such as a [`weavon_core::ScopedNativeHost`]. A path that is not a
/// regular file goes to the inner host.
#[derive(Debug)]
pub struct CachedHost<H> {
    pub(super) inner: H,
    cache: Arc<BatchCache>,
    reads: Option<PolicyHost<ConfiguredNativeHost>>,
}

impl<H: Host> CachedHost<H> {
    /// Makes a host that reads files through `cache`.
    pub fn new(inner: H, cache: Arc<BatchCache>) -> Self {
        CachedHost {
            inner,
            cache,
            reads: None,
        }
    }

    /// Limits each file read to the read roots and the read files of `policy`,
    /// and to the temporary directories that the host makes. These reads use
    /// the working directory of the process, and not the cache or the inner
    /// host. The policy does not limit [`Host::read_font`].
    #[must_use]
    pub fn with_read_policy(mut self, policy: CapabilityPolicy) -> Self {
        let native = ConfiguredNativeHost::new(NetworkPolicy::Disabled);
        self.reads = Some(PolicyHost::new(native, policy));
        self
    }

    /// Returns the absolute form of `path` against the working directory
    /// of the inner host, or `None` when the cache must not read it.
    fn cached_path(&mut self, path: &str) -> Option<String> {
        if self.inner.is_sandboxed() {
            return None;
        }
        if Path::new(path).is_relative() {
            let directory = self.inner.working_directory().ok()?;
            return Path::new(&directory).join(path).to_str().map(str::to_owned);
        }
        Some(path.to_owned())
    }
}

impl<H: Host> Host for CachedHost<H> {
    weavon_core::forward_host! { self => self.inner;
        is_sandboxed
        read_font
        write_file
        write_media_file
        fetch_url
        supports_single_hop_fetch
        fetch_with_idle
        current_time
        random_bytes
        environment_variable
        show_log_message
        show_process_stderr
        write_standard_stream
        list_directory
        create_directory
        remove_file
        remove_directory
        rename
        copy_file
        path_kind
        is_regular_file
        path_times
        canonical_path
        read_link
        entry_access
        accounts
        user_id
        working_directory
        set_working_directory
        environment
        set_environment_variable
        run_process
        run_process_with
        run_process_until
        processor_time
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        if let Some(reads) = &mut self.reads {
            return reads.read_file(path);
        }
        match self.cached_path(path) {
            Some(full) if FileKey::of(&full).is_ok() => {
                self.cache.read_shared(&full).map(|bytes| bytes.to_vec())
            }
            _ => self.inner.read_file(path),
        }
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        if let Some(reads) = &mut self.reads {
            return reads.read_file_limited(path, max_bytes);
        }
        let Some(full) = self.cached_path(path) else {
            return self.inner.read_file_limited(path, max_bytes);
        };
        match FileKey::of(&full) {
            Ok(key) if key.len <= max_bytes as u64 => self
                .cache
                .read_shared_bounded(Path::new(&full), Some(max_bytes))
                .map(|bytes| bytes.to_vec()),
            _ => self.inner.read_file_limited(path, max_bytes),
        }
    }

    fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
        if let Some(reads) = &mut self.reads {
            return reads.read_regular_file(path, max_bytes);
        }
        let Some(full) = self.cached_path(path) else {
            return self.inner.read_regular_file(path, max_bytes);
        };
        match FileKey::of(&full) {
            Ok(key) if max_bytes.is_none_or(|max| key.len <= max as u64) => self
                .cache
                .read_shared_bounded(Path::new(&full), max_bytes)
                .map(|bytes| bytes.to_vec()),
            _ => self.inner.read_regular_file(path, max_bytes),
        }
    }

    fn file_exists(&mut self, path: &str) -> bool {
        match &mut self.reads {
            Some(reads) => reads.file_exists(path),
            None => self.inner.file_exists(path),
        }
    }

    // The default of `Host::fetch` calls `fetch_url`, which follows each
    // redirect in the inner host. A `PolicyHost` around this host must see
    // each hop, so the call goes to the `fetch` of the inner host.
    fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
        self.inner.fetch(request)
    }

    fn create_temporary_directory(&mut self, parent: &str, template: &str) -> io::Result<Text> {
        let directory = self.inner.create_temporary_directory(parent, template)?;
        if let Some(reads) = self.reads.take() {
            let policy = reads.policy().clone().allow_read_root(&*directory);
            self.reads = Some(PolicyHost::new(reads.into_inner(), policy));
        }
        Ok(directory)
    }
}

pub(super) fn check_file_size(path: &Path, len: u64, max_bytes: Option<usize>) -> io::Result<()> {
    match max_bytes {
        Some(max) if len > max as u64 => Err(file_too_large(path, max)),
        _ => Ok(()),
    }
}

fn file_too_large(path: &Path, max_bytes: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        say!(
            "{}: the file is larger than {} bytes",
            path.display(),
            max_bytes
        ),
    )
}

pub(super) fn read_bounded(
    mut reader: impl io::Read,
    path: &Path,
    max_bytes: Option<usize>,
) -> io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    match max_bytes {
        Some(max) => {
            let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
            reader.take(limit).read_to_end(&mut bytes)?;
            if bytes.len() > max {
                return Err(file_too_large(path, max));
            }
        }
        None => {
            reader.read_to_end(&mut bytes)?;
        }
    }
    Ok(bytes)
}

pub(super) fn read_file_bounded(path: &Path, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    if meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            say!("{}: is a directory", path.display()),
        ));
    }
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            say!("{}: not a regular file", path.display()),
        ));
    }
    read_bounded(file, path, max_bytes)
}

#[cfg(test)]
mod tests {
    use std::panic::{RefUnwindSafe, UnwindSafe};

    use super::CachedHost;

    fn assert_auto_traits<T: Send + Sync + UnwindSafe + RefUnwindSafe>() {}

    #[test]
    fn cached_host_preserves_send_sync_and_unwind_safety() {
        fn check_generic<H: Send + Sync + UnwindSafe + RefUnwindSafe>() {
            assert_auto_traits::<CachedHost<H>>();
        }
        check_generic::<weavon_core::PureHost>();
    }
}
