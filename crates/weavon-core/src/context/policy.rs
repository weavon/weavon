//! A capability policy and a host that applies it (ADR 30).

use crate::shared::text_from;
use std::collections::BTreeSet;
use std::fs::File;
use std::io;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};

use weavon_ast::Text;

use crate::byte_source::ByteSource;
use crate::error::{Error, Result};
use crate::logging::LogMessage;

#[cfg(unix)]
mod pinned_folder;
#[cfg(unix)]
mod real_files;

use super::files::{is_plain_file_name, is_windows_device_name, not_found, read_open_file};
use super::open_folder::OpenFolder;
use super::{
    Accounts, ConfiguredNativeHost, EntryAccess, FetchRequest, FetchResponse, GuardedNativeHost,
    Host, NativeHost, PathKind, PathTimes, ProcessOutput, ProcessRequest, ScopedNativeHost,
    StandardStream, Timestamp,
};

/// The system access that a [`PolicyHost`] permits.
///
/// The policy denies all access by default. Use it for a server with many
/// users, for WebAssembly and for filters that are not trusted. Each
/// builder method adds one permission.
///
/// ```
/// use weavon_core::{CapabilityPolicy, Host, PolicyHost, PureHost};
///
/// let policy = CapabilityPolicy::deny_all()
///     .allow_read_root("/srv/input")
///     .allow_network_host("example.org");
/// let mut host = PolicyHost::new(PureHost::default(), policy);
/// assert!(host.read_file("/etc/passwd").is_err());
/// assert!(host.is_sandboxed());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityPolicy {
    /// The directories in which the host can read. A path is in a root when
    /// its canonical form starts with the canonical form of the root.
    pub read_roots: Vec<String>,
    /// Single files that the host can read, also outside `read_roots`.
    pub allowed_read_files: BTreeSet<String>,
    /// The directories in which the host can write. Empty denies each write.
    pub write_roots: Vec<String>,
    /// The environment variables that the host shows. Empty hides each one.
    pub allowed_env_vars: BTreeSet<String>,
    /// The host names of the URLs that the host can fetch, in lowercase.
    /// Empty denies each fetch.
    pub allow_network_hosts: BTreeSet<String>,
    /// `true` permits child processes.
    pub allow_processes: bool,
    /// The value of [`Host::is_sandboxed`].
    pub sandboxed: bool,
}

impl Default for CapabilityPolicy {
    fn default() -> Self {
        CapabilityPolicy::deny_all()
    }
}

impl CapabilityPolicy {
    /// Returns a policy that denies all system access, in sandbox mode.
    pub fn deny_all() -> Self {
        CapabilityPolicy {
            read_roots: Vec::new(),
            allowed_read_files: BTreeSet::new(),
            write_roots: Vec::new(),
            allowed_env_vars: BTreeSet::new(),
            allow_network_hosts: BTreeSet::new(),
            allow_processes: false,
            sandboxed: true,
        }
    }

    /// Permits reads in the directory `root` and below it.
    #[must_use]
    pub fn allow_read_root(mut self, root: impl Into<String>) -> Self {
        self.read_roots.push(root.into());
        self
    }

    /// Permits reads of the file `path`.
    #[must_use]
    pub fn allow_read_file(mut self, path: impl Into<String>) -> Self {
        self.allowed_read_files.insert(path.into());
        self
    }

    /// Permits writes in the directory `root` and below it.
    #[must_use]
    pub fn allow_write_root(mut self, root: impl Into<String>) -> Self {
        self.write_roots.push(root.into());
        self
    }

    /// Shows the environment variable `name`.
    #[must_use]
    pub fn allow_env(mut self, name: impl Into<String>) -> Self {
        self.allowed_env_vars.insert(name.into());
        self
    }

    /// Permits fetches of `http` and `https` URLs on the host `host`.
    ///
    /// The policy checks each URL of a fetch: the first one and the target
    /// of each redirect, which [`PolicyHost`] follows itself. An IP address
    /// matches in its canonical form, for example `::1` for `[0:0::1]`.
    #[must_use]
    pub fn allow_network_host(mut self, host: impl Into<String>) -> Self {
        self.allow_network_hosts
            .insert(host.into().to_ascii_lowercase());
        self
    }

    /// Permits or denies child processes.
    #[must_use]
    pub fn allow_processes(mut self, allow: bool) -> Self {
        self.allow_processes = allow;
        self
    }
}

/// A host that gives the access of a [`CapabilityPolicy`] to an inner
/// host, and denies all other access with [`io::ErrorKind::PermissionDenied`].
///
/// The host resolves each `.` and `..` part and each symbolic link of a
/// path before it compares the path with the roots, so that a path cannot
/// leave a root. A read or a write uses the canonical path of the check,
/// and a read accepts only a regular file, so that a FIFO or a device
/// cannot stop a read. After a read, the host checks the canonical path
/// again and refuses the bytes when it changed.
///
/// Another process can put a link or a different folder in the place of a
/// folder during an access. With [`NativeHost`], [`ConfiguredNativeHost`],
/// [`GuardedNativeHost`] or [`ScopedNativeHost`] as the inner host on Unix,
/// [`PolicyHost::new`] records the device and the inode number of the folder
/// of each root and each permitted file. Each access opens that folder again,
/// checks the numbers, opens each folder below it without a link, and then
/// uses the open folder and not a path. So no access reads, lists or changes
/// an entry outside the roots. A method that acts on a link itself, such as
/// [`Host::remove_file`], needs the link and its target in a root.
/// [`Host::entry_access`] is the exception. The system gives an access
/// control list only by path, and the host compares the owner, the group, the
/// kind and the mode with the open folder.
///
/// On Windows, a read refuses a link that takes the place of the file. The
/// host cannot prevent this race for another access on Windows, on other
/// systems, or for a different inner host.
#[derive(Debug)]
pub struct PolicyHost<H> {
    inner: H,
    policy: CapabilityPolicy,
    read_rules: Vec<Rule>,
    write_rules: Vec<Rule>,
}

/// A root folder that a program permits to more than one [`PolicyHost`].
///
/// A host that gets this root after a different folder took its path gives no
/// access to that folder. On Unix, the root is the folder with the device and
/// the inode number that [`PinnedRoot::new`] found, and each access through a
/// native host checks them again. On other systems, only the canonical path
/// of the root is compared.
///
/// ```
/// use weavon_core::{CapabilityPolicy, NativeHost, PinnedRoot, PolicyHost};
///
/// let root = PinnedRoot::new(&std::env::temp_dir())?;
/// let host = PolicyHost::new(NativeHost, CapabilityPolicy::deny_all());
/// let host = host.allow_pinned_read_root(&root);
/// assert_eq!(host.policy().read_roots.len(), 1);
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct PinnedRoot {
    path: PathBuf,
    #[cfg(unix)]
    folder: pinned_folder::PinnedFolder,
}

impl PinnedRoot {
    /// Records the canonical path and the identity of the folder `root`.
    ///
    /// # Errors
    ///
    /// The path does not name a folder, or a folder of the path does not open.
    pub fn new(root: &Path) -> io::Result<Self> {
        let path = super::files::host_canonical_path(root)?;
        #[cfg(unix)]
        let folder = pinned_folder::PinnedFolder::nearest_existing(&path)?;
        #[cfg(unix)]
        let is_folder = folder.path == path;
        #[cfg(not(unix))]
        let is_folder = path.is_dir();
        if !is_folder {
            return Err(io::Error::from(io::ErrorKind::NotADirectory));
        }
        Ok(PinnedRoot {
            path,
            #[cfg(unix)]
            folder,
        })
    }

    /// Makes the root that a different process recorded, from its
    /// [`PinnedRoot::path`] and its [`PinnedRoot::identity`].
    pub fn from_parts(path: PathBuf, identity: [u64; 2]) -> Self {
        #[cfg(not(unix))]
        let _ = identity;
        PinnedRoot {
            #[cfg(unix)]
            folder: pinned_folder::PinnedFolder {
                path: path.clone(),
                id: identity,
            },
            path,
        }
    }

    /// The canonical path of the root.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The device and the inode number of the root on Unix, and zeros on
    /// other systems.
    pub fn identity(&self) -> [u64; 2] {
        #[cfg(unix)]
        return self.folder.id;
        #[cfg(not(unix))]
        [0; 2]
    }

    /// Opens the folder at the canonical path `path`, which is the root or a
    /// folder below it.
    ///
    /// # Errors
    ///
    /// The root is not in its place, `path` is not in the root, or a part of
    /// `path` is a link or does not open.
    pub fn open_folder(&self, path: &Path) -> io::Result<OpenFolder> {
        let outside = || denied(&path.to_string_lossy(), "access");
        #[cfg(unix)]
        {
            let below = path.strip_prefix(&self.path).map_err(|_| outside())?;
            pinned_folder::open_folders(self.folder.open()?, below)
        }
        #[cfg(not(unix))]
        {
            if !self.is_in_place() {
                return Err(outside());
            }
            OpenFolder::open_in(&self.path, path)?.ok_or_else(outside)
        }
    }

    /// Checks that `folder` is still at the path where
    /// [`PinnedRoot::open_folder`] opened it.
    ///
    /// # Errors
    ///
    /// A link or a different folder is at that path or above it.
    pub fn check_place(&self, folder: &OpenFolder) -> io::Result<()> {
        let changed = || changed(&folder.path().to_string_lossy());
        let now = self
            .open_folder(folder.path())
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => changed(),
                _ => error,
            })?;
        #[cfg(unix)]
        let is_same = now.identity()? == folder.identity()?;
        #[cfg(not(unix))]
        let is_same = now.path() == folder.path();
        if is_same { Ok(()) } else { Err(changed()) }
    }

    fn is_in_place(&self) -> bool {
        #[cfg(unix)]
        return self.folder.open().is_ok();
        #[cfg(not(unix))]
        super::files::host_canonical_path(&self.path).is_ok_and(|path| path == self.path)
    }
}

#[derive(Debug)]
struct Rule {
    path: PathBuf,
    is_root: bool,
    #[cfg(unix)]
    folder: Option<pinned_folder::PinnedFolder>,
}

impl Rule {
    fn new(path: PathBuf, is_root: bool, has_real_files: bool) -> Self {
        #[cfg(not(unix))]
        let _ = has_real_files;
        Rule {
            #[cfg(unix)]
            folder: has_real_files
                .then(|| pinned_folder::PinnedFolder::nearest_existing(&path).ok())
                .flatten(),
            path,
            is_root,
        }
    }

    fn permits(&self, path: &Path) -> bool {
        path == self.path || (self.is_root && path.starts_with(&self.path))
    }
}

/// The kind of access that a path check is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    Write,
}

impl Access {
    fn name(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Write => "write",
        }
    }
}

impl<H: Host> PolicyHost<H> {
    /// Makes a host that applies `policy` to `inner`. The inner host
    /// resolves the roots of the policy one time, here.
    pub fn new(mut inner: H, policy: CapabilityPolicy) -> Self {
        let resolve_all = |inner: &mut dyn Host, paths: &mut dyn Iterator<Item = &String>| {
            paths
                .filter_map(|path| resolve(inner, path))
                .collect::<Vec<_>>()
        };
        let roots = resolve_all(inner.as_dyn(), &mut policy.read_roots.iter());
        let files = resolve_all(inner.as_dyn(), &mut policy.allowed_read_files.iter());
        let write_roots = resolve_all(inner.as_dyn(), &mut policy.write_roots.iter());
        let rules = |paths: Vec<PathBuf>, is_root| {
            let rule = move |path| Rule::new(path, is_root, uses_real_files::<H>());
            paths.into_iter().map(rule)
        };
        PolicyHost {
            read_rules: rules(roots, true).chain(rules(files, false)).collect(),
            write_rules: rules(write_roots, true).collect(),
            inner,
            policy,
        }
    }

    /// Permits reads in `root` and below it. Adds no permission when the root
    /// is not in its place at this call. [`PinnedRoot`] tells what is compared.
    #[must_use]
    pub fn allow_pinned_read_root(mut self, root: &PinnedRoot) -> Self {
        if let Some((path, rule)) = Self::pinned_rule(root) {
            self.policy.read_roots.push(path);
            self.read_rules.push(rule);
        }
        self
    }

    /// Permits writes in `root` and below it. Adds no permission when the root
    /// is not in its place at this call. [`PinnedRoot`] tells what is compared.
    #[must_use]
    pub fn allow_pinned_write_root(mut self, root: &PinnedRoot) -> Self {
        if let Some((path, rule)) = Self::pinned_rule(root) {
            self.policy.write_roots.push(path);
            self.write_rules.push(rule);
        }
        self
    }

    fn pinned_rule(root: &PinnedRoot) -> Option<(String, Rule)> {
        let rule = Rule {
            path: root.path.clone(),
            is_root: true,
            #[cfg(unix)]
            folder: Some(root.folder.clone()),
        };
        let text = root.path.to_string_lossy().into_owned();
        root.is_in_place().then_some((text, rule))
    }

    /// Returns the policy.
    pub fn policy(&self) -> &CapabilityPolicy {
        &self.policy
    }

    /// Returns the inner host.
    pub fn inner(&self) -> &H {
        &self.inner
    }

    /// Returns the inner host and drops the policy.
    pub fn into_inner(self) -> H {
        self.inner
    }

    /// Returns the canonical form of `path` as text when the policy
    /// permits the access.
    fn permitted(&mut self, path: &str, access: Access) -> io::Result<String> {
        let rules = match access {
            Access::Read => &self.read_rules,
            Access::Write => &self.write_rules,
        };
        let permits = |path: &Path| rules.iter().any(|rule| rule.permits(path));
        permitted_dyn(self.inner.as_dyn(), &permits, path, access)
    }

    fn check(&mut self, path: &str, access: Access) -> io::Result<()> {
        self.permitted(path, access).map(drop)
    }

    /// Refuses a path that is not a regular file. A host without file kinds
    /// passes.
    fn ensure_regular(&mut self, canonical: &str) -> io::Result<()> {
        ensure_regular_dyn(self.inner.as_dyn(), canonical)
    }

    fn read_checked<T>(
        &mut self,
        path: &str,
        read_file: impl FnOnce(File) -> io::Result<T>,
        read: impl FnOnce(&mut H, &str) -> io::Result<T>,
    ) -> io::Result<T> {
        let canonical = self.permitted(path, Access::Read)?;
        let bytes = if uses_real_files::<H>() {
            read_file(self.open_real_file(&canonical)?)?
        } else {
            self.ensure_regular(&canonical)?;
            read(&mut self.inner, &canonical)?
        };
        match self.permitted(path, Access::Read) {
            Ok(again) if again == canonical => Ok(bytes),
            _ => Err(changed(path)),
        }
    }

    #[cfg(unix)]
    fn real_files(&mut self) -> real_files::RealFiles<'_> {
        real_files::RealFiles {
            inner: self.inner.as_dyn(),
            read_rules: &self.read_rules,
            write_rules: &self.write_rules,
        }
    }

    #[cfg(unix)]
    fn open_real_file(&mut self, canonical: &str) -> io::Result<File> {
        self.real_files().open_regular_file(canonical)
    }

    #[cfg(not(unix))]
    fn open_real_file(&mut self, canonical: &str) -> io::Result<File> {
        self.ensure_regular(canonical)?;
        super::open_regular_nofollow(Path::new(canonical))
    }

    /// Checks a write that removes or moves `path`. The path must be below
    /// a write root, so a write root cannot remove or rename itself.
    fn check_below_write_root(&mut self, path: &str) -> io::Result<()> {
        check_below_write_root_dyn(self.inner.as_dyn(), &self.write_rules, path)
    }

    fn check_process(&self, program: &str) -> io::Result<()> {
        if self.policy.allow_processes {
            Ok(())
        } else {
            Err(denied(program, "process"))
        }
    }

    /// Rejects writes to directories, FIFOs, devices, sockets and symbolic
    /// links even when the policy grants write-only access (so metadata
    /// checks on the outer policy host are denied). Missing paths and hosts
    /// that do not support metadata probes proceed normally.
    fn ensure_writable_regular(&mut self, path: &str) -> io::Result<()> {
        ensure_writable_regular_dyn(self.inner.as_dyn(), path)
    }
}

/// Tells whether `H` is a native host. A host that wraps another one can
/// record or replace the bytes, so each access must go through it.
fn uses_real_files<H>() -> bool {
    use std::any::type_name;
    [
        type_name::<NativeHost>(),
        type_name::<ConfiguredNativeHost>(),
        type_name::<GuardedNativeHost>(),
        type_name::<ScopedNativeHost>(),
    ]
    .contains(&type_name::<H>())
}

#[cfg(any(unix, windows))]
fn open_file_source(file: File, max_bytes: u64) -> io::Result<Box<dyn ByteSource>> {
    let source = super::FileByteSource::from_file(file)?;
    if source.len() > max_bytes {
        return Err(super::files::too_large(max_bytes));
    }
    Ok(Box::new(source))
}

#[cfg(not(any(unix, windows)))]
fn open_file_source(file: File, max_bytes: u64) -> io::Result<Box<dyn ByteSource>> {
    let limit = usize::try_from(max_bytes).unwrap_or(usize::MAX);
    let bytes = read_open_file(file, Some(limit))?;
    Ok(Box::new(crate::byte_source::SliceSource(bytes)))
}

#[inline(never)]
fn permitted_dyn(
    inner: &mut dyn Host,
    permits: &dyn Fn(&Path) -> bool,
    path: &str,
    access: Access,
) -> io::Result<String> {
    resolve(inner, path)
        .filter(|resolved| permits(resolved))
        .and_then(|resolved| resolved.to_str().map(str::to_owned))
        .ok_or_else(|| denied(path, access.name()))
}

#[inline(never)]
fn ensure_regular_dyn(inner: &mut dyn Host, canonical: &str) -> io::Result<()> {
    let kind = match inner.is_regular_file(canonical) {
        Ok(true) => return Ok(()),
        Ok(false) => inner.path_kind(canonical, false),
        Err(error) => Err(error),
    };
    match kind {
        Ok(PathKind::Missing) => Err(not_found(canonical)),
        Ok(PathKind::Directory) => Err(io::Error::from(io::ErrorKind::IsADirectory)),
        Ok(_) => Err(not_a_regular_file(canonical)),
        Err(error) if error.kind() == io::ErrorKind::Unsupported => Ok(()),
        Err(error) => Err(error),
    }
}

#[inline(never)]
fn check_below_write_root_dyn(
    inner: &mut dyn Host,
    write_rules: &[Rule],
    path: &str,
) -> io::Result<()> {
    let below = resolve(inner, path).is_some_and(|resolved| {
        write_rules
            .iter()
            .any(|rule| resolved != rule.path && rule.permits(&resolved))
    });
    if below {
        Ok(())
    } else {
        Err(denied(path, "removal or rename"))
    }
}

#[inline(never)]
fn check_url(policy: &CapabilityPolicy, url: &str) -> Result<()> {
    let permitted = url_host(url).is_some_and(|host| {
        let host = canonical_host(&host);
        policy
            .allow_network_hosts
            .iter()
            .any(|allowed| canonical_host(allowed) == host)
    });
    if permitted {
        Ok(())
    } else {
        Err(Error::Http {
            url: text_from(url),
            message: text_from("the capability policy does not permit this fetch"),
        })
    }
}

#[inline(never)]
fn fetch_dyn(
    inner: &mut dyn Host,
    policy: &CapabilityPolicy,
    request: &FetchRequest<'_>,
    idle_timeout: Option<std::time::Duration>,
) -> Result<FetchResponse> {
    if !inner.supports_single_hop_fetch() {
        return Err(Error::Http {
            url: text_from(request.url),
            message: text_from("the capability policy cannot check the redirects of this host"),
        });
    }
    super::net::follow_redirects(
        request,
        |hop| inner.fetch_with_idle(hop, idle_timeout),
        |url| check_url(policy, url),
    )
}

#[inline(never)]
fn ensure_writable_regular_dyn(inner: &mut dyn Host, path: &str) -> io::Result<()> {
    match inner.path_kind(path, false) {
        Ok(PathKind::Missing) => Ok(()),
        Ok(PathKind::Directory) => Err(io::Error::from(io::ErrorKind::IsADirectory)),
        Ok(PathKind::File) => match inner.is_regular_file(path) {
            Ok(true) => Ok(()),
            Ok(false) => Err(io::Error::from(io::ErrorKind::InvalidInput)),
            Err(error) if matches!(error.kind(), io::ErrorKind::Unsupported) => Ok(()),
            Err(error) => Err(error),
        },
        Ok(PathKind::SymbolicLink) => Err(io::Error::from(io::ErrorKind::InvalidInput)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn not_a_regular_file(path: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        weavon_ast::join_text!(path, ": not a regular file"),
    )
}

fn changed(path: &str) -> io::Error {
    denied(path, "access to a changed path")
}

fn denied(subject: &str, what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        weavon_ast::join_text!(
            subject,
            ": the capability policy does not permit this ",
            what
        ),
    )
}

/// Returns the canonical form of `path`: absolute when the host has a
/// working directory, with each `.` and `..` part and each symbolic link
/// resolved by the host. A missing end of the path stays as text after the
/// canonical form of its nearest existing parent; a `..` part in that end
/// gives `None`. A path with a dangling symbolic link or a link loop
/// gives `None`. A host without real files gives the form without `.` and
/// `..`, or `None` for a relative path that leaves its start with `..`.
#[inline(never)]
fn resolve(host: &mut dyn Host, path: &str) -> Option<PathBuf> {
    let given = Path::new(path);
    let absolute = if given.is_absolute() {
        given.to_path_buf()
    } else {
        match host.working_directory() {
            Ok(directory) => Path::new(&directory).join(given),
            Err(_) => given.to_path_buf(),
        }
    };
    // The host resolves `..` after a link to the parent of the link
    // target, so the text form must not replace the host form here.
    let mut existing = absolute.as_path();
    let mut missing = Vec::new();
    loop {
        let text = existing.to_str()?;
        match host.canonical_path(if text.is_empty() { "." } else { text }) {
            Ok(canonical) => {
                let mut out = PathBuf::from(canonical);
                out.extend(missing.iter().rev());
                return Some(out);
            }
            Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                return normalize(&absolute);
            }
            Err(_) => {
                // A path that exists but has no canonical form is a dangling
                // symbolic link or a link loop. A write through it can
                // create a file outside the root, so the path has no form.
                if host
                    .path_kind(text, false)
                    .is_ok_and(|kind| kind != PathKind::Missing)
                {
                    return None;
                }
                let name = existing.file_name()?;
                if cfg!(windows) && name.to_str().is_some_and(is_windows_device_name) {
                    return None;
                }
                missing.push(name.to_owned());
                existing = existing.parent()?;
            }
        }
    }
}

/// Removes each `.` part and resolves each `..` part as text. Returns
/// `None` when a `..` part leaves the start of a relative path.
fn normalize(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    let mut depth = 0usize;
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    if path.has_root() {
                        continue;
                    }
                    return None;
                }
                out.pop();
                depth -= 1;
            }
            Component::Normal(name) => {
                out.push(name);
                depth += 1;
            }
            Component::RootDir | Component::Prefix(_) => out.push(component),
        }
    }
    Some(out)
}

/// Returns the canonical form of a host name: the standard text of an IP
/// address, or the lowercase name without a final dot.
fn canonical_host(host: &str) -> String {
    let host = host.trim_end_matches('.');
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    match bare.parse::<IpAddr>() {
        Ok(address) => address.to_string(),
        Err(_) => host.to_ascii_lowercase(),
    }
}

/// Returns the lowercase host name of an `http` or `https` URL, without
/// the user information and the port. An authority with `\`, an ASCII
/// control character or white space gives `None`, because a WHATWG URL
/// parser reads such an authority differently.
fn url_host(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains(|c: char| c == '\\' || c.is_ascii_control() || c.is_whitespace()) {
        return None;
    }
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        bracketed.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    let host = host.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// With a native host on Unix, ends the method with the result of the same
/// method of [`RealFiles`](real_files::RealFiles).
macro_rules! return_from_real_files {
    ($host:ident.$method:ident($($argument:expr),*)) => {
        #[cfg(unix)]
        if uses_real_files::<H>() {
            return $host.real_files().$method($($argument),*);
        }
    };
}

impl<H: Host> Host for PolicyHost<H> {
    fn is_sandboxed(&self) -> bool {
        self.policy.sandboxed
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.read_regular_file(path, None)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.read_regular_file(path, Some(max_bytes))
    }

    fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
        self.read_checked(
            path,
            |file| read_open_file(file, max_bytes),
            |inner, canonical| inner.read_regular_file(canonical, max_bytes),
        )
    }

    fn open_regular_file(&mut self, path: &str, max_bytes: u64) -> io::Result<Box<dyn ByteSource>> {
        self.read_checked(
            path,
            |file| open_file_source(file, max_bytes),
            |inner, canonical| inner.open_regular_file(canonical, max_bytes),
        )
    }

    fn read_font(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.read_checked(
            path,
            |file| read_open_file(file, Some(max_bytes)),
            |inner, canonical| inner.read_font(canonical, max_bytes),
        )
    }

    fn file_exists(&mut self, path: &str) -> bool {
        return_from_real_files!(self.file_exists(path));
        self.permitted(path, Access::Read)
            .is_ok_and(|canonical| self.inner.file_exists(&canonical))
    }

    /// Writes through the canonical path of the check. The parent of the
    /// path is in a write root, and a symbolic link at the path is refused.
    fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()> {
        return_from_real_files!(self.write_file(path, contents));
        let canonical = self.permitted(path, Access::Write)?;
        self.ensure_writable_regular(&canonical)?;
        self.inner.write_file(&canonical, contents)
    }

    fn write_media_file(
        &mut self,
        root_dir: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> io::Result<()> {
        return_from_real_files!(self.write_media_file(root_dir, rel_path, contents));
        super::files::validate_relative_media_path(rel_path)?;
        let full = Path::new(root_dir).join(rel_path);
        let full = full.to_str().unwrap_or(root_dir);
        self.check(full, Access::Write)?;
        self.ensure_writable_regular(full)?;
        self.inner.write_media_file(root_dir, rel_path, contents)
    }

    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(Text, Text)],
    ) -> Result<(Vec<u8>, Option<Text>)> {
        let response = self.fetch(&FetchRequest::new(url, headers))?;
        super::native::success_body(url, response)
    }

    fn supports_single_hop_fetch(&self) -> bool {
        true
    }

    /// Follows each redirect itself and checks each URL, so that a
    /// redirect cannot lead to a host outside the policy. The inner host
    /// gets each request with [`FetchRequest::max_redirects`] 0. An inner
    /// host that cannot give a redirect response without following it
    /// ([`Host::supports_single_hop_fetch`]) gets no request.
    fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
        self.fetch_with_idle(request, Some(FetchRequest::DEFAULT_IDLE_TIMEOUT))
    }

    fn fetch_with_idle(
        &mut self,
        request: &FetchRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> Result<FetchResponse> {
        fetch_dyn(self.inner.as_dyn(), &self.policy, request, idle_timeout)
    }

    fn current_time(&mut self) -> Timestamp {
        self.inner.current_time()
    }

    fn random_bytes(&mut self, count: usize) -> Vec<u8> {
        self.inner.random_bytes(count)
    }

    fn environment_variable(&mut self, name: &str) -> Option<Text> {
        if self.policy.allowed_env_vars.contains(name) {
            self.inner.environment_variable(name)
        } else {
            None
        }
    }

    fn show_log_message(&mut self, message: &LogMessage) {
        self.inner.show_log_message(message);
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        self.inner.show_process_stderr(bytes);
    }

    fn write_standard_stream(&mut self, stream: StandardStream, bytes: &[u8]) {
        self.inner.write_standard_stream(stream, bytes);
    }

    fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>> {
        return_from_real_files!(self.list_directory(path));
        self.check(path, Access::Read)?;
        self.inner.list_directory(path)
    }

    fn create_directory(&mut self, path: &str, parents: bool) -> io::Result<()> {
        return_from_real_files!(self.create_directory(path, parents));
        self.check(path, Access::Write)?;
        self.inner.create_directory(path, parents)
    }

    fn remove_file(&mut self, path: &str) -> io::Result<()> {
        return_from_real_files!(self.remove_file(path));
        self.check(path, Access::Write)?;
        self.inner.remove_file(path)
    }

    fn remove_directory(&mut self, path: &str, recursive: bool) -> io::Result<()> {
        return_from_real_files!(self.remove_directory(path, recursive));
        self.check_below_write_root(path)?;
        self.inner.remove_directory(path, recursive)
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        return_from_real_files!(self.rename(from, to));
        self.check_below_write_root(from)?;
        self.check(to, Access::Write)?;
        self.inner.rename(from, to)
    }

    fn copy_file(&mut self, from: &str, to: &str) -> io::Result<()> {
        return_from_real_files!(self.copy_file(from, to));
        let from = self.permitted(from, Access::Read)?;
        self.ensure_regular(&from)?;
        let canonical_to = self.permitted(to, Access::Write)?;
        // Check the raw destination before using its canonical target so a
        // final symbolic link inside the write root is rejected.
        self.ensure_writable_regular(to)?;
        self.ensure_writable_regular(&canonical_to)?;
        self.inner.copy_file(&from, &canonical_to)
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        return_from_real_files!(self.path_kind(path, follow_links));
        self.check(path, Access::Read)?;
        self.inner.path_kind(path, follow_links)
    }

    fn is_regular_file(&mut self, path: &str) -> io::Result<bool> {
        return_from_real_files!(self.is_regular_file(path));
        self.check(path, Access::Read)?;
        self.inner.is_regular_file(path)
    }

    fn path_times(&mut self, path: &str) -> io::Result<PathTimes> {
        return_from_real_files!(self.path_times(path));
        self.check(path, Access::Read)?;
        self.inner.path_times(path)
    }

    fn canonical_path(&mut self, path: &str) -> io::Result<Text> {
        return_from_real_files!(self.canonical_path(path));
        self.check(path, Access::Read)?;
        self.inner.canonical_path(path)
    }

    fn read_link(&mut self, path: &str) -> io::Result<Text> {
        return_from_real_files!(self.read_link(path));
        self.check(path, Access::Read)?;
        self.inner.read_link(path)
    }

    fn entry_access(&mut self, paths: &[&str]) -> io::Result<Vec<EntryAccess>> {
        return_from_real_files!(self.entry_access(paths));
        for path in paths {
            self.check(path, Access::Read)?;
        }
        self.inner.entry_access(paths)
    }

    fn accounts(&mut self) -> io::Result<Accounts> {
        if self.policy.sandboxed {
            return Err(denied("the accounts of the system", "query"));
        }
        self.inner.accounts()
    }

    fn user_id(&mut self) -> io::Result<u32> {
        if self.policy.sandboxed {
            return Err(denied("the user ID", "query"));
        }
        self.inner.user_id()
    }

    fn working_directory(&mut self) -> io::Result<Text> {
        self.inner.working_directory()
    }

    fn set_working_directory(&mut self, path: &str) -> io::Result<()> {
        Err(denied(path, "working directory change"))
    }

    fn environment(&mut self) -> io::Result<Vec<(Text, Text)>> {
        let mut variables = self.inner.environment()?;
        variables.retain(|(name, _)| self.policy.allowed_env_vars.contains(name.as_str()));
        Ok(variables)
    }

    fn set_environment_variable(&mut self, name: &str, value: Option<&str>) -> io::Result<()> {
        if !self.policy.allowed_env_vars.contains(name) {
            return Err(denied(name, "environment change"));
        }
        self.inner.set_environment_variable(name, value)
    }

    fn run_process(
        &mut self,
        program: &str,
        arguments: &[Text],
        input: &[u8],
    ) -> io::Result<ProcessOutput> {
        self.check_process(program)?;
        self.inner.run_process(program, arguments, input)
    }

    fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> io::Result<ProcessOutput> {
        self.check_process(request.program)?;
        self.inner.run_process_with(request)
    }

    fn run_process_until(
        &mut self,
        request: &ProcessRequest<'_>,
        deadline: Option<std::time::Instant>,
        cancel: Option<&crate::CancelToken>,
    ) -> io::Result<ProcessOutput> {
        self.check_process(request.program)?;
        self.inner.run_process_until(request, deadline, cancel)
    }

    fn create_temporary_directory(&mut self, parent: &str, template: &str) -> io::Result<Text> {
        if !is_plain_file_name(template) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                weavon_ast::join_text!(template, ": the template is not a plain file name"),
            ));
        }
        return_from_real_files!(self.create_temporary_directory(parent, template));
        let probe = Path::new(parent).join(template);
        self.check(probe.to_str().unwrap_or(parent), Access::Write)?;
        self.inner.create_temporary_directory(parent, template)
    }

    fn processor_time(&mut self) -> io::Result<std::time::Duration> {
        self.inner.processor_time()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::PureHost;

    /// A new empty directory for one test, in canonical form.
    pub(super) fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "weavon-policy-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    pub(super) fn text(path: &Path) -> String {
        path.to_str().unwrap().to_owned()
    }

    #[test]
    fn deny_all_blocks_reads_writes_environment_network_and_processes() {
        let dir = scratch("deny");
        let file = dir.join("a.txt");
        std::fs::write(&file, "a").unwrap();
        let mut host = PolicyHost::new(NativeHost, CapabilityPolicy::deny_all());
        assert!(host.is_sandboxed());
        fn denied<T>(result: io::Result<T>) -> bool {
            matches!(result, Err(error) if error.kind() == io::ErrorKind::PermissionDenied)
        }
        assert!(denied(host.read_file(&text(&file))));
        assert!(denied(host.read_file_limited(&text(&file), 10)));
        assert!(denied(host.open_regular_file(&text(&file), 10)));
        assert!(!host.file_exists(&text(&file)));
        assert!(denied(host.path_kind(&text(&file), true)));
        assert!(denied(host.is_regular_file(&text(&file))));
        assert!(denied(host.list_directory(&text(&dir))));
        assert!(denied(host.path_times(&text(&file))));
        assert!(denied(host.write_file(&text(&dir.join("b.txt")), b"b")));
        assert!(denied(host.write_media_file(&text(&dir), "m/b.png", b"b")));
        assert!(denied(host.create_directory(&text(&dir.join("d")), true)));
        assert!(denied(host.remove_file(&text(&file))));
        assert!(denied(host.remove_directory(&text(&dir), true)));
        assert!(denied(host.rename(&text(&file), &text(&dir.join("c")))));
        assert!(denied(host.copy_file(&text(&file), &text(&dir.join("c")))));
        assert!(denied(host.create_temporary_directory(&text(&dir), "t")));
        assert!(host.environment_variable("PATH").is_none());
        assert!(host.environment().unwrap().is_empty());
        assert!(denied(host.set_environment_variable("X", Some("1"))));
        assert!(matches!(
            host.fetch_url("https://example.org/a", &[]),
            Err(Error::Http { .. })
        ));
        assert!(denied(host.run_process("true", &[], b"")));
        assert!(std::fs::read(&file).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn allowed_roots_read_and_write_and_dot_dot_cannot_leave_them() {
        let dir = scratch("roots");
        let input = dir.join("in");
        let output = dir.join("out");
        std::fs::create_dir_all(input.join("sub")).unwrap();
        std::fs::create_dir_all(&output).unwrap();
        std::fs::write(input.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("secret.txt"), "s").unwrap();
        std::fs::write(dir.join("single.txt"), "1").unwrap();
        let policy = CapabilityPolicy::deny_all()
            .allow_read_root(text(&input))
            .allow_read_file(text(&dir.join("single.txt")))
            .allow_write_root(text(&output));
        let mut host = PolicyHost::new(NativeHost, policy);
        assert_eq!(host.read_file(&text(&input.join("a.txt"))).unwrap(), b"a");
        assert_eq!(
            host.read_file(&text(&input.join("sub/../a.txt"))).unwrap(),
            b"a"
        );
        assert_eq!(
            host.read_file(&text(&dir.join("single.txt"))).unwrap(),
            b"1"
        );
        assert!(host.list_directory(&text(&input)).is_ok());
        let escape = format!("{}/../secret.txt", text(&input));
        assert!(host.read_file(&escape).is_err());
        let deep = format!("{}/sub/../../secret.txt", text(&input));
        assert!(host.read_file(&deep).is_err());
        // A root does not match a longer name with the same start.
        std::fs::create_dir_all(dir.join("in2")).unwrap();
        std::fs::write(dir.join("in2/x.txt"), "x").unwrap();
        assert!(host.read_file(&text(&dir.join("in2/x.txt"))).is_err());
        // Writes: inside the write root only; a read root is not writable.
        host.write_file(&text(&output.join("new.txt")), b"n")
            .unwrap();
        host.create_directory(&text(&output.join("x/y")), true)
            .unwrap();
        host.write_media_file(&text(&output), "media/p.png", b"p")
            .unwrap();
        assert!(host.write_file(&text(&input.join("w.txt")), b"w").is_err());
        let out_escape = format!("{}/../in/w.txt", text(&output));
        assert!(host.write_file(&out_escape, b"w").is_err());
        assert!(
            host.copy_file(&text(&input.join("a.txt")), &text(&output.join("c.txt")))
                .is_ok()
        );
        assert!(
            host.rename(&text(&output.join("c.txt")), &text(&input.join("c.txt")))
                .is_err()
        );
        let temporary = host
            .create_temporary_directory(&text(&output), "t")
            .unwrap();
        assert!(Path::new(&temporary).starts_with(&output));
        assert!(
            host.create_temporary_directory(&text(&output), "../t")
                .is_err()
        );
        assert!(!input.join("w.txt").exists());
        // A write root cannot remove or rename itself.
        assert!(host.remove_directory(&text(&output), true).is_err());
        assert!(
            host.rename(&text(&output), &text(&output.join("moved")))
                .is_err()
        );
        assert!(output.is_dir());
        host.remove_directory(&text(&output.join("x")), true)
            .unwrap();
        assert!(!output.join("x").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_cannot_leave_a_root() {
        let dir = scratch("link");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(dir.join("secret.txt"), "s").unwrap();
        std::os::unix::fs::symlink(dir.join("secret.txt"), root.join("link.txt")).unwrap();
        std::os::unix::fs::symlink(&dir, root.join("up")).unwrap();
        let policy = CapabilityPolicy::deny_all()
            .allow_read_root(text(&root))
            .allow_write_root(text(&root));
        let mut host = PolicyHost::new(NativeHost, policy);
        assert!(host.read_file(&text(&root.join("link.txt"))).is_err());
        assert!(host.read_file(&text(&root.join("up/secret.txt"))).is_err());
        assert!(
            host.write_file(&text(&root.join("up/new.txt")), b"n")
                .is_err()
        );
        // `..` after a link goes to the parent of the link target.
        std::fs::create_dir_all(dir.join("other/deep")).unwrap();
        std::os::unix::fs::symlink(dir.join("other/deep"), root.join("d")).unwrap();
        std::fs::write(dir.join("other/x.txt"), "x").unwrap();
        assert!(host.read_file(&text(&root.join("d/../x.txt"))).is_err());
        assert!(
            host.write_file(&text(&root.join("d/../y.txt")), b"y")
                .is_err()
        );
        assert!(!dir.join("other/y.txt").exists());
        assert!(!dir.join("new.txt").exists());
        // A dangling link in the root cannot create its target outside.
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::os::unix::fs::symlink(dir.join("outside/new.txt"), root.join("dangling")).unwrap();
        assert!(
            host.write_file(&text(&root.join("dangling")), b"x")
                .is_err()
        );
        assert!(
            host.write_media_file(&text(&root), "dangling", b"x")
                .is_err()
        );
        // A link loop also has no canonical form.
        std::os::unix::fs::symlink(root.join("loop"), root.join("loop")).unwrap();
        assert!(host.write_file(&text(&root.join("loop")), b"x").is_err());
        assert!(!dir.join("outside/new.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    const RACE_BYTES: usize = 1 << 20;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[derive(Debug, Default)]
    struct Reads {
        inside: usize,
        outside: usize,
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn during_swaps(swap: impl Fn() + Sync, work: impl FnOnce()) {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Done<'a>(&'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let is_done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let pause = |nanos| {
                    let start = std::time::Instant::now();
                    while start.elapsed().as_nanos() < nanos {
                        std::hint::spin_loop();
                    }
                };
                let mut turn = 0;
                while !is_done.load(Ordering::Relaxed) {
                    turn += 1;
                    swap();
                    pause(turn * 7_919 % 20_000);
                    swap();
                    pause(turn * 15_013 % 50_000);
                }
            });
            let _done = Done(&is_done);
            work();
        });
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn read_during_swaps<H: Host>(
        host: &mut PolicyHost<H>,
        path: &Path,
        swap: impl Fn() + Sync,
    ) -> Reads {
        let path = text(path);
        let mut reads = Reads::default();
        during_swaps(swap, || {
            for round in 0..2500 {
                let bytes = match round % 4 {
                    0 => host.read_file(&path),
                    1 => host.read_file_limited(&path, RACE_BYTES),
                    2 => host.read_font(&path, RACE_BYTES),
                    _ => host
                        .open_regular_file(&path, RACE_BYTES as u64)
                        .and_then(|source| {
                            let mut bytes = vec![0; usize::try_from(source.len()).unwrap()];
                            source.read_exact_at(0, &mut bytes)?;
                            Ok(bytes)
                        }),
                };
                if let Ok(bytes) = bytes {
                    assert_eq!(bytes.len(), RACE_BYTES);
                    match bytes[0] {
                        b'i' => reads.inside += 1,
                        _ => reads.outside += 1,
                    }
                }
            }
        });
        reads
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_read_during_a_link_swap_gives_no_file_outside_the_root() {
        let dir = scratch("race");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::fs::write(dir.join("outside/a.md"), "o".repeat(RACE_BYTES)).unwrap();
        std::fs::write(root.join("sub/a.md"), "i".repeat(RACE_BYTES)).unwrap();
        std::fs::write(root.join("race.md"), "i".repeat(RACE_BYTES)).unwrap();
        std::os::unix::fs::symlink("../outside/a.md", root.join("file-link")).unwrap();
        std::os::unix::fs::symlink("../outside", root.join("folder-link")).unwrap();
        let file = root.join("race.md");
        let swap_file = || exchange(&file, &root.join("file-link"));
        let folder = root.join("sub");
        let swap_folder = || exchange(&folder, &root.join("folder-link"));
        let policy = || CapabilityPolicy::deny_all().allow_read_root(text(&root));
        let mut native = PolicyHost::new(NativeHost, policy());
        let mut scoped = PolicyHost::new(ScopedNativeHost::default(), policy());
        let in_folder = folder.join("a.md");
        let one_file = CapabilityPolicy::deny_all().allow_read_file(text(&in_folder));
        let mut one_file = PolicyHost::new(NativeHost, one_file);
        let results = [
            read_during_swaps(&mut native, &file, swap_file),
            read_during_swaps(&mut native, &in_folder, swap_folder),
            read_during_swaps(&mut scoped, &file, swap_file),
            read_during_swaps(&mut scoped, &in_folder, swap_folder),
            read_during_swaps(&mut one_file, &in_folder, swap_folder),
        ];
        println!("2500 reads each: {results:?}");
        assert!(results.iter().all(|reads| reads.inside > 0), "{results:?}");
        assert!(
            results.iter().all(|reads| reads.outside == 0),
            "{results:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn exchange(one: &Path, other: &Path) {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, one, CWD, other, RenameFlags::EXCHANGE).unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn ancestor_of_root_swap_gives_no_file_outside_the_root() {
        let dir = scratch("ancestor-race");
        let above = dir.join("above");
        let root = above.join("parent/root");
        let outside = dir.join("outside");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(outside.join("parent/root/sub")).unwrap();
        std::fs::write(root.join("sub/a.md"), "i".repeat(RACE_BYTES)).unwrap();
        std::fs::write(outside.join("parent/root/sub/a.md"), "o".repeat(RACE_BYTES)).unwrap();
        let link = dir.join("link");
        std::os::unix::fs::symlink("outside", &link).unwrap();
        let swap_link = || exchange(&above, &link);
        let swap_folder = || exchange(&above, &outside);
        let file = root.join("sub/a.md");
        let policy = || CapabilityPolicy::deny_all().allow_read_root(text(&root));
        let mut native = PolicyHost::new(NativeHost, policy());
        let mut scoped = PolicyHost::new(ScopedNativeHost::default(), policy());
        let one_file = CapabilityPolicy::deny_all().allow_read_file(text(&file));
        let mut one_file = PolicyHost::new(NativeHost, one_file);
        let results = [
            read_during_swaps(&mut native, &file, swap_link),
            read_during_swaps(&mut native, &file, swap_folder),
            read_during_swaps(&mut scoped, &file, swap_link),
            read_during_swaps(&mut scoped, &file, swap_folder),
            read_during_swaps(&mut one_file, &file, swap_link),
            read_during_swaps(&mut one_file, &file, swap_folder),
        ];
        println!("2500 reads each: {results:?}");
        assert!(results.iter().all(|reads| reads.inside > 0), "{results:?}");
        assert!(
            results.iter().all(|reads| reads.outside == 0),
            "{results:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_read_refuses_a_folder_that_took_the_place_of_a_permitted_folder() {
        let dir = scratch("replaced");
        for (folder, bytes) in [("above", "inside"), ("other", "outside")] {
            std::fs::create_dir_all(dir.join(folder).join("root")).unwrap();
            std::fs::write(dir.join(folder).join("root/a.md"), bytes).unwrap();
        }
        let root = dir.join("above/root");
        let file = text(&root.join("a.md"));
        let policies = [
            CapabilityPolicy::deny_all().allow_read_root(text(&root)),
            CapabilityPolicy::deny_all().allow_read_file(file.as_str()),
        ];
        for policy in policies {
            let mut host = PolicyHost::new(NativeHost, policy);
            for (one, other) in [("above", "other"), ("above/root", "other/root")] {
                let swap = || exchange(&dir.join(one), &dir.join(other));
                assert_eq!(host.read_file(&file).unwrap(), b"inside");
                swap();
                let read = host.read_file(&file);
                swap();
                assert_eq!(
                    read.map_err(|error| error.kind()),
                    Err(io::ErrorKind::PermissionDenied)
                );
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_new_host_gives_no_access_to_a_folder_that_replaced_a_pinned_root() {
        let dir = scratch("pinned");
        for folder in ["above", "other"] {
            std::fs::create_dir_all(dir.join(folder).join("root")).unwrap();
            std::fs::write(dir.join(folder).join("root/a.md"), folder).unwrap();
        }
        let link = dir.join("link");
        std::os::unix::fs::symlink("other", &link).unwrap();
        let above = dir.join("above");
        let root = above.join("root");
        let pinned = PinnedRoot::new(&root).unwrap();
        let sent = PinnedRoot::from_parts(pinned.path().to_path_buf(), pinned.identity());
        let host = |root: &PinnedRoot| {
            PolicyHost::new(NativeHost, CapabilityPolicy::deny_all())
                .allow_pinned_read_root(root)
                .allow_pinned_write_root(root)
        };
        let file = text(&root.join("a.md"));
        let new_file = text(&root.join("new.md"));
        for root in [&pinned, &sent] {
            for other in [&link, &dir.join("other")] {
                exchange(&above, other);
                let mut replaced = host(root);
                let list = replaced.list_directory(&text(pinned.path()));
                let results = [
                    replaced.read_file(&file).map(drop),
                    replaced.write_file(&new_file, b"n"),
                    list.map(drop),
                ];
                exchange(&above, other);
                for result in results {
                    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
                }
                assert_eq!(host(root).read_file(&file).unwrap(), b"above");
            }
        }
        assert!(!dir.join("other/root/new.md").exists());
        host(&pinned).write_file(&new_file, b"n").unwrap();
        assert_eq!(std::fs::read(&new_file).unwrap(), b"n");
        assert_eq!(
            PinnedRoot::new(Path::new(&file)).unwrap_err().kind(),
            io::ErrorKind::NotADirectory
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_root_can_be_a_file_or_a_folder_that_a_program_makes_later() {
        let dir = scratch("later");
        let file = dir.join("a.md");
        std::fs::write(&file, "a").unwrap();
        let policy = CapabilityPolicy::deny_all()
            .allow_read_root(text(&file))
            .allow_read_root(text(&dir.join("new/root")))
            .allow_read_file(text(&dir.join("one/b.md")));
        let mut host = PolicyHost::new(NativeHost, policy);
        assert_eq!(host.read_file(&text(&file)).unwrap(), b"a");
        for (folder, name) in [("new/root/sub", "c.md"), ("one", "b.md")] {
            let folder = dir.join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(name), name).unwrap();
            let read = host.read_file(&text(&folder.join(name)));
            assert_eq!(read.unwrap(), name.as_bytes());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_read_passes_a_folder_that_only_permits_a_search() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("search");
        let folder = root.join("sub");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.md"), "a").unwrap();
        let mode = |mode| std::fs::set_permissions(&folder, PermissionsExt::from_mode(mode));
        mode(0o111).unwrap();
        let policy = CapabilityPolicy::deny_all().allow_read_root(text(&root));
        let read = PolicyHost::new(NativeHost, policy).read_file(&text(&folder.join("a.md")));
        mode(0o755).unwrap();
        assert_eq!(read.unwrap(), b"a");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_pure_host_checks_the_normal_form_of_the_path() {
        let mut inner = PureHost::default();
        inner.files.insert("docs/a.md".into(), b"a".to_vec());
        inner.files.insert("secret.md".into(), b"s".to_vec());
        let mut host = PolicyHost::new(inner, CapabilityPolicy::deny_all().allow_read_root("docs"));
        assert_eq!(host.read_file("docs/a.md").unwrap(), b"a");
        // The inner host gets the normal form of the path.
        assert_eq!(host.read_file("./docs/x/../a.md").unwrap(), b"a");
        assert_eq!(
            host.read_file("docs/missing.md").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(host.read_file("secret.md").is_err());
        assert!(host.read_file("docs/../secret.md").is_err());
        assert!(host.read_file("../docs/a.md").is_err());
    }

    #[test]
    fn allowed_environment_variables_and_network_hosts_pass() {
        let mut inner = PureHost::default();
        inner.environment.insert("LANG".into(), "C".into());
        inner.environment.insert("SECRET".into(), "s".into());
        let policy = CapabilityPolicy::deny_all()
            .allow_env("LANG")
            .allow_network_host("Example.ORG");
        let mut host = PolicyHost::new(inner, policy);
        assert_eq!(host.environment_variable("LANG").as_deref(), Some("C"));
        assert_eq!(host.environment_variable("SECRET"), None);
        // The pure host has no network: an allowed host reaches the inner host.
        let message = |result: Result<_>| match result {
            Err(Error::Http { message, .. }) => message,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            message(host.fetch_url("https://user@example.org:8443/a?b", &[])),
            "network access is not available"
        );
        assert_eq!(
            message(host.fetch_url("https://example.org.evil.com/a", &[])),
            "the capability policy does not permit this fetch"
        );
        assert_eq!(
            message(host.fetch_url("file:///etc/passwd", &[])),
            "the capability policy does not permit this fetch"
        );
    }

    #[test]
    fn url_host_reads_the_authority() {
        assert_eq!(url_host("http://a.b/c").as_deref(), Some("a.b"));
        assert_eq!(url_host("HTTPS://U:P@A.B:1/").as_deref(), Some("a.b"));
        assert_eq!(url_host("http://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(url_host("http://a.b#x@c.d").as_deref(), Some("a.b"));
        assert_eq!(url_host("ftp://a.b/"), None);
        assert_eq!(url_host("http:///x"), None);
        assert_eq!(url_host("http://evil.example\\@allowed.example/"), None);
        assert_eq!(url_host("http://evil.example\t@allowed.example/"), None);
    }

    #[cfg(unix)]
    #[test]
    fn an_allowed_process_runs() {
        let mut host = PolicyHost::new(
            NativeHost,
            CapabilityPolicy::deny_all().allow_processes(true),
        );
        let output = host.run_process("true", &[], b"").unwrap();
        assert_eq!(output.exit_code, 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_read_refuses_a_fifo_and_a_folder_without_waiting() {
        let dir = scratch("fifo");
        let fifo = dir.join("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|status| status.success());
        let mut host = PolicyHost::new(
            NativeHost,
            CapabilityPolicy::deny_all().allow_read_root(text(&dir)),
        );
        if made {
            let started = std::time::Instant::now();
            for result in [
                host.read_file_limited(&text(&fifo), 10),
                host.read_file(&text(&fifo)),
            ] {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
            }
            assert!(host.copy_file(&text(&fifo), &text(&dir.join("c"))).is_err());
            if std::env::var_os("WEAVON_TIMING").is_some() {
                assert!(started.elapsed() < std::time::Duration::from_secs(5));
            }
        }
        assert_eq!(
            host.read_file_limited(&text(&dir), 10).unwrap_err().kind(),
            io::ErrorKind::IsADirectory
        );
        // A link in the root to a file in the root reads its target.
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::os::unix::fs::symlink(dir.join("a.txt"), dir.join("l.txt")).unwrap();
        assert_eq!(
            host.read_file_limited(&text(&dir.join("l.txt")), 4)
                .unwrap(),
            b"a"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_only_policy_root_still_rejects_non_regular_files() {
        struct NonRegularHost {
            wrote: bool,
        }
        impl Host for NonRegularHost {
            fn path_kind(&mut self, _path: &str, _follow_links: bool) -> io::Result<PathKind> {
                Ok(PathKind::File)
            }
            fn is_regular_file(&mut self, _path: &str) -> io::Result<bool> {
                Ok(false)
            }
            fn write_file(&mut self, _path: &str, _contents: &[u8]) -> io::Result<()> {
                self.wrote = true;
                Ok(())
            }
        }
        let policy = CapabilityPolicy::deny_all().allow_write_root("/out");
        let mut host = PolicyHost::new(NonRegularHost { wrote: false }, policy);
        // Metadata probe through the policy host is denied (write-only root).
        assert_eq!(
            host.path_kind("/out/pipe", true).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        // Writing must still reject the non-regular file before calling inner.write_file.
        assert_eq!(
            host.write_file("/out/pipe", b"hi").unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(!host.inner.wrote);
    }

    #[test]
    fn set_working_directory_is_denied_and_copy_file_validates_destination() {
        let dir = scratch("cwd-copy");
        let src = dir.join("src.txt");
        std::fs::write(&src, b"hello").unwrap();
        let policy = CapabilityPolicy::deny_all()
            .allow_read_root(text(&dir))
            .allow_write_root(text(&dir));
        let mut host = PolicyHost::new(NativeHost, policy);
        let cwd_before = std::env::current_dir().unwrap();
        assert_eq!(
            host.set_working_directory(&text(&dir)).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(std::env::current_dir().unwrap(), cwd_before);

        // Copying to a normal file inside the write root succeeds.
        let dst = dir.join("dst.txt");
        host.copy_file(&text(&src), &text(&dst)).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"hello");

        #[cfg(unix)]
        {
            // Copying onto a symlink inside the write root must be rejected
            // without overwriting its target.
            let target = dir.join("target.txt");
            std::fs::write(&target, b"keep").unwrap();
            let link = dir.join("link.txt");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert_eq!(
                host.copy_file(&text(&src), &text(&link))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput
            );
            assert_eq!(std::fs::read(&target).unwrap(), b"keep");
            // A non-regular destination like a directory must fail `ensure_writable_regular`.
            let subdir = dir.join("sub");
            std::fs::create_dir(&subdir).unwrap();
            assert_eq!(
                host.copy_file(&text(&src), &text(&subdir))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::IsADirectory
            );
            // Also verify `copy_file` refuses a non-regular target via a mock host.
            struct NonRegCopy {
                copied: bool,
                canonical_to: String,
            }
            impl Host for NonRegCopy {
                fn path_kind(&mut self, _path: &str, _follow_links: bool) -> io::Result<PathKind> {
                    Ok(PathKind::File)
                }
                fn is_regular_file(&mut self, path: &str) -> io::Result<bool> {
                    Ok(path.ends_with("src.txt"))
                }
                fn copy_file(&mut self, _from: &str, to: &str) -> io::Result<()> {
                    self.copied = true;
                    self.canonical_to = to.to_owned();
                    Ok(())
                }
            }
            let policy = CapabilityPolicy::deny_all()
                .allow_read_root("/work")
                .allow_write_root("/work");
            let mut mock = PolicyHost::new(
                NonRegCopy {
                    copied: false,
                    canonical_to: String::new(),
                },
                policy,
            );
            assert_eq!(
                mock.copy_file("/work/src.txt", "/work/sub/../fifo")
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput
            );
            assert!(!mock.inner.copied);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod swap_tests;

#[cfg(test)]
#[cfg(unix)]
mod native_parity_tests;

#[cfg(test)]
#[path = "policy_windows_tests.rs"]
mod windows_tests;
