use std::io;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result};
use crate::shared::text_from;

use super::super::files::is_windows_device_name;
use super::super::{FetchRequest, FetchResponse, Host, PathKind};
use super::CapabilityPolicy;

#[inline(never)]
pub(super) fn check_url(policy: &CapabilityPolicy, url: &str) -> Result<()> {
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
            message: text_from(cold!("the capability policy does not permit this fetch")),
        })
    }
}

#[inline(never)]
pub(super) fn fetch_dyn(
    inner: &mut dyn Host,
    policy: &CapabilityPolicy,
    request: &FetchRequest<'_>,
    idle_timeout: Option<std::time::Duration>,
) -> Result<FetchResponse> {
    if !inner.supports_single_hop_fetch() {
        return Err(Error::Http {
            url: text_from(request.url),
            message: text_from(cold!(
                "the capability policy cannot check the redirects of this host"
            )),
        });
    }
    super::super::net::follow_redirects(
        request,
        |hop| inner.fetch_with_idle(hop, idle_timeout),
        |url| check_url(policy, url),
    )
}

#[inline(never)]
pub(super) fn resolve(host: &mut dyn Host, path: &str) -> Option<PathBuf> {
    let given = Path::new(path);
    let absolute = if given.is_absolute() {
        given.to_path_buf()
    } else {
        match host.working_directory() {
            Ok(directory) => Path::new(&directory).join(given),
            Err(_) => given.to_path_buf(),
        }
    };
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

pub(super) fn normalize(path: &Path) -> Option<PathBuf> {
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

pub(super) fn canonical_host(host: &str) -> String {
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

pub(super) fn url_host(url: &str) -> Option<String> {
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
