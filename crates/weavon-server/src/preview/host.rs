use std::io;
use std::path::Path;

use weavon_ast::Text;
use weavon_core::byte_source::ByteSource;
use weavon_core::{
    CapabilityPolicy, ConfiguredNativeHost, Host, LogMessage, NetworkPolicy, PathKind, PathTimes,
    PinnedRoot, PolicyHost, StandardStream, Timestamp,
};

#[inline(never)]
pub(super) fn preview_host(root: Option<&PinnedRoot>) -> PolicyHost<ConfiguredNativeHost> {
    let mut policy = CapabilityPolicy::deny_all();
    policy.sandboxed = false;
    let host = PolicyHost::new(ConfiguredNativeHost::new(NetworkPolicy::Disabled), policy);
    match root {
        Some(pinned) => host.allow_pinned_read_root(pinned),
        None => host,
    }
}

pub(super) struct PreviewPdfHost {
    doc: PolicyHost<ConfiguredNativeHost>,
    fonts: PolicyHost<ConfiguredNativeHost>,
}

#[inline(never)]
pub(super) fn preview_pdf_host(root: Option<&PinnedRoot>) -> PreviewPdfHost {
    PreviewPdfHost {
        doc: preview_host(root),
        fonts: PolicyHost::new(
            ConfiguredNativeHost::new(NetworkPolicy::Disabled),
            system_font_policy(),
        ),
    }
}

impl PreviewPdfHost {
    #[cfg(test)]
    fn with_font_policy(root: Option<&PinnedRoot>, fonts: CapabilityPolicy) -> Self {
        PreviewPdfHost {
            doc: preview_host(root),
            fonts: PolicyHost::new(ConfiguredNativeHost::new(NetworkPolicy::Disabled), fonts),
        }
    }

    fn is_font_asset(&self, canonical: &str) -> bool {
        if self.fonts.policy().allowed_read_files.contains(canonical) {
            return true;
        }
        let Some(ext) = Path::new(canonical)
            .extension()
            .and_then(|ext| ext.to_str())
        else {
            return false;
        };
        if ext.eq_ignore_ascii_case("ttf")
            || ext.eq_ignore_ascii_case("otf")
            || ext.eq_ignore_ascii_case("ttc")
            || ext.eq_ignore_ascii_case("otc")
        {
            return true;
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        if ext.eq_ignore_ascii_case("conf") {
            return true;
        }
        false
    }
}

impl Host for PreviewPdfHost {
    fn is_sandboxed(&self) -> bool {
        self.doc.is_sandboxed()
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.doc.read_file(path)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.doc.read_file_limited(path, max_bytes)
    }

    fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
        self.doc.read_regular_file(path, max_bytes)
    }

    fn open_regular_file(&mut self, path: &str, max_bytes: u64) -> io::Result<Box<dyn ByteSource>> {
        self.doc.open_regular_file(path, max_bytes)
    }

    fn read_font(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        match self.doc.read_font(path, max_bytes) {
            Ok(bytes) => Ok(bytes),
            Err(err) => {
                let canonical = self.fonts.canonical_path(path).map_err(|_| err)?;
                if self.is_font_asset(&canonical) {
                    self.fonts.read_font(&canonical, max_bytes)
                } else {
                    Err(io::Error::from(io::ErrorKind::PermissionDenied))
                }
            }
        }
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.doc.file_exists(path)
    }

    fn current_time(&mut self) -> Timestamp {
        self.doc.current_time()
    }

    fn random_bytes(&mut self, count: usize) -> Vec<u8> {
        self.doc.random_bytes(count)
    }

    fn environment_variable(&mut self, name: &str) -> Option<Text> {
        self.fonts.environment_variable(name)
    }

    fn show_log_message(&mut self, message: &LogMessage) {
        self.doc.show_log_message(message);
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        self.doc.show_process_stderr(bytes);
    }

    fn write_standard_stream(&mut self, stream: StandardStream, bytes: &[u8]) {
        self.doc.write_standard_stream(stream, bytes);
    }

    fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>> {
        self.doc
            .list_directory(path)
            .or_else(|_| self.fonts.list_directory(path))
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        self.doc
            .path_kind(path, follow_links)
            .or_else(|_| self.fonts.path_kind(path, follow_links))
    }

    fn is_regular_file(&mut self, path: &str) -> io::Result<bool> {
        self.doc.is_regular_file(path)
    }

    fn path_times(&mut self, path: &str) -> io::Result<PathTimes> {
        self.doc
            .path_times(path)
            .or_else(|_| self.fonts.path_times(path))
    }

    fn canonical_path(&mut self, path: &str) -> io::Result<Text> {
        self.doc.canonical_path(path)
    }
}

fn allow_read_file_canonical(policy: CapabilityPolicy, path: &str) -> CapabilityPolicy {
    let policy = policy.allow_read_file(path);
    match std::fs::canonicalize(path) {
        Ok(canon) => policy.allow_read_file(canon.to_string_lossy().into_owned()),
        Err(_) => policy,
    }
}

#[inline(never)]
fn system_font_policy() -> CapabilityPolicy {
    let mut policy = CapabilityPolicy::deny_all();
    policy.sandboxed = false;
    policy = policy
        .allow_env("WEAVON_NO_SYSTEM_FONTS")
        .allow_env("WEAVON_FONT_CACHE");
    if let Ok(cache) = std::env::var("WEAVON_FONT_CACHE") {
        let trimmed = cache.trim();
        if !trimmed.is_empty() {
            policy = allow_read_file_canonical(policy, trimmed);
        }
    }
    #[cfg(target_os = "macos")]
    {
        policy = policy
            .allow_env("HOME")
            .allow_read_root("/System/Library/Fonts")
            .allow_read_root("/Library/Fonts")
            .allow_read_root(
                "/System/Library/PrivateFrameworks/FontServices.framework/Resources/Reserved",
            );
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            let home = home.trim_end_matches('/');
            policy = policy.allow_read_root(weavon_ast::join_text!(home, "/Library/Fonts"));
            let cache = weavon_ast::join_text!(home, "/Library/Caches/weavon/font-index-v3.bin");
            policy = allow_read_file_canonical(policy, &cache);
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        policy = policy
            .allow_env("HOME")
            .allow_env("XDG_DATA_HOME")
            .allow_env("XDG_CONFIG_HOME")
            .allow_env("XDG_CACHE_HOME")
            .allow_env("FONTCONFIG_FILE")
            .allow_read_root("/usr/share/fonts")
            .allow_read_root("/usr/local/share/fonts")
            .allow_read_root("/etc/fonts");
        if let Ok(file) = std::env::var("FONTCONFIG_FILE")
            && !file.is_empty()
        {
            policy = allow_read_file_canonical(policy, &file);
        }
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            policy =
                policy.allow_read_root(weavon_ast::join_text!(xdg.trim_end_matches('/'), "/fonts"));
        }
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            policy = policy.allow_read_root(weavon_ast::join_text!(
                xdg.trim_end_matches('/'),
                "/fontconfig"
            ));
        }
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
            && !xdg.is_empty()
        {
            let cache =
                weavon_ast::join_text!(xdg.trim_end_matches('/'), "/weavon/font-index-v3.bin");
            policy = allow_read_file_canonical(policy, &cache);
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            let home = home.trim_end_matches('/');
            policy = policy
                .allow_read_root(weavon_ast::join_text!(home, "/.local/share/fonts"))
                .allow_read_root(weavon_ast::join_text!(home, "/.fonts"))
                .allow_read_root(weavon_ast::join_text!(home, "/.config/fontconfig"));
            let fc = weavon_ast::join_text!(home, "/.fonts.conf");
            policy = allow_read_file_canonical(policy, &fc);
            let cache = weavon_ast::join_text!(home, "/.cache/weavon/font-index-v3.bin");
            policy = allow_read_file_canonical(policy, &cache);
        }
    }
    #[cfg(target_os = "windows")]
    {
        policy = policy
            .allow_env("WINDIR")
            .allow_env("LOCALAPPDATA")
            .allow_env("USERPROFILE");
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".to_owned());
        policy = policy.allow_read_root(weavon_ast::join_text!(
            windir.trim_end_matches(['/', '\\']),
            "/Fonts"
        ));
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.is_empty()
        {
            let base = local.trim_end_matches(['/', '\\']);
            policy =
                policy.allow_read_root(weavon_ast::join_text!(base, "/Microsoft/Windows/Fonts"));
            let cache = weavon_ast::join_text!(base, "/weavon/cache/font-index-v3.bin");
            policy = allow_read_file_canonical(policy, &cache);
        } else if let Ok(profile) = std::env::var("USERPROFILE")
            && !profile.is_empty()
        {
            policy = policy.allow_read_root(weavon_ast::join_text!(
                profile.trim_end_matches(['/', '\\']),
                "/AppData/Local/Microsoft/Windows/Fonts"
            ));
        }
    }
    policy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_pdf_host_separates_font_reads_from_document_reads() {
        let base = std::env::temp_dir().join(format!(
            "weavon-preview-pdf-host-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let docs = base.join("docs");
        let fonts = base.join("sysfonts");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(&fonts).unwrap();

        let outside = base.join("secret.txt");
        let doc_file = docs.join("doc.txt");
        let doc_font = docs.join("local.ttf");
        let sys_font = fonts.join("sample.ttf");
        let sys_nonfont = fonts.join("notes.txt");
        std::fs::write(&outside, b"OUTSIDE_SECRET").unwrap();
        std::fs::write(&doc_file, b"DOC_BODY").unwrap();
        std::fs::write(&doc_font, b"LOCAL_FONT").unwrap();
        std::fs::write(&sys_font, b"SYS_FONT").unwrap();
        std::fs::write(&sys_nonfont, b"SYS_NONFONT").unwrap();

        #[cfg(unix)]
        let sym_to_nonfont = fonts.join("sneaky.ttf");
        #[cfg(unix)]
        let sym_to_outside = fonts.join("escape.ttf");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&sys_nonfont, &sym_to_nonfont).unwrap();
            std::os::unix::fs::symlink(&outside, &sym_to_outside).unwrap();
        }

        let pinned = PinnedRoot::new(&docs).unwrap();
        let mut font_policy = CapabilityPolicy::deny_all();
        font_policy.sandboxed = false;
        font_policy = font_policy.allow_read_root(fonts.to_string_lossy().into_owned());
        let mut host = PreviewPdfHost::with_font_policy(Some(&pinned), font_policy);

        assert!(!host.is_sandboxed());
        assert_eq!(
            host.read_file(&doc_file.to_string_lossy()).unwrap(),
            b"DOC_BODY"
        );
        assert_eq!(
            host.read_font(&doc_font.to_string_lossy(), 1024).unwrap(),
            b"LOCAL_FONT"
        );
        assert_eq!(
            host.read_font(&sys_font.to_string_lossy(), 1024).unwrap(),
            b"SYS_FONT"
        );

        let sys_font_str = sys_font.to_string_lossy().into_owned();
        assert!(host.read_file(&sys_font_str).is_err());
        assert!(host.read_file_limited(&sys_font_str, 1024).is_err());
        assert!(host.read_regular_file(&sys_font_str, Some(1024)).is_err());
        assert!(host.open_regular_file(&sys_font_str, 1024).is_err());
        assert!(!host.file_exists(&sys_font_str));
        assert!(host.canonical_path(&sys_font_str).is_err());

        assert!(host.read_font(&outside.to_string_lossy(), 1024).is_err());
        assert!(
            host.read_font(&sys_nonfont.to_string_lossy(), 1024)
                .is_err()
        );
        #[cfg(unix)]
        {
            assert!(
                host.read_font(&sym_to_nonfont.to_string_lossy(), 1024)
                    .is_err()
            );
            assert!(
                host.read_font(&sym_to_outside.to_string_lossy(), 1024)
                    .is_err()
            );
        }

        assert!(host.write_file(&doc_file.to_string_lossy(), b"x").is_err());
        assert!(host.run_process("sh", &[], b"").is_err());
        assert!(host.fetch_url("https://example.com/", &[]).is_err());
        assert_eq!(host.environment_variable("PATH"), None);
        assert_eq!(host.environment_variable("AWS_SECRET_ACCESS_KEY"), None);

        let _ = std::fs::remove_dir_all(&base);
    }
}
