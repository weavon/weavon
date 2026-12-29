use super::{InstalledHost, Peer, pack_loader};
use crate::{BoxError, Result};
use std::path::Path;
use weavon::pack::FsPackStore;
use weavon_companion_ipc::protocol::missing_companion;

pub(crate) fn host(peer: Peer) -> Result<InstalledHost> {
    let roots = pack_loader::trusted_roots().map_err(|_| missing(peer, ""))?;
    Ok(InstalledHost::new(pack_loader::packs_dir(), roots))
}

pub(crate) fn missing(peer: Peer, context: &str) -> BoxError {
    let reason = missing_companion(peer, pack_loader::trusted_roots().is_ok());
    let advice = reason.guidance.or(reason.fix).unwrap_or_default();
    let message = format!(
        "{}: {context}A verified {} companion is required. {advice}",
        reason.code,
        peer.name()
    );
    weavon::error::missing_companion(&message, reason.fix.and_then(|s| s.strip_prefix("Fix: ")))
        .into()
}

fn peer(name: &str) -> Result<Peer> {
    match name {
        "press" => Ok(Peer::Press),
        "proof" => Ok(Peer::Proof),
        _ => Err(crate::opt_err("Choose press or proof.")),
    }
}

pub(crate) fn pack_command(args: &[String], doctor: bool) -> Result<i32> {
    let usage = "Usage: weavon pack install press|proof [--from DIR]\n       weavon pack import DIR\n       weavon pack list\n       weavon pack verify press|proof\n       weavon doctor pack\n";
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        crate::write_stdout(usage.as_bytes())?;
        return Ok(0);
    }
    let selected = match args {
        [] if doctor => None,
        [action, path] if !doctor && action == "import" => {
            return crate::subcommands::check::invoice::import(Path::new(path));
        }
        [action] if !doctor && action == "list" => None,
        [action, name] if !doctor && action == "verify" => Some(peer(name)?),
        [action, name, rest @ ..] if !doctor && action == "install" => {
            let path = match rest {
                [] => ".",
                [flag, path] if flag == "--from" => path,
                _ => return Err(crate::opt_err(usage)),
            };
            let peer = peer(name)?;
            host(peer)?
                .install_from(peer, Path::new(path))
                .map_err(|error| crate::app_err(&error.to_string()))?;
            Some(peer)
        }
        _ => return Err(crate::opt_err(usage)),
    };
    if doctor && pack_loader::trusted_roots().is_err() {
        return Err(weavon::error::missing_companion(
            "E_PACK_ROOT_MISSING: Set WEAVON_PACK_ROOT_KEY to the trusted pack signing key.",
            None,
        )
        .into());
    }
    let host = host(selected.unwrap_or(Peer::Press))?;
    let peers = match selected {
        Some(peer) => vec![peer],
        None => FsPackStore::new(&host.dir)
            .installed_names()
            .map_err(|error| crate::app_err(&error.to_string()))?
            .iter()
            .filter_map(|name| peer(name.as_str()).ok())
            .collect(),
    };
    let mut output = String::new();
    if doctor {
        output.push_str("The pack root is configured.\n");
    }
    for peer in peers {
        let checked = host.verified(peer).map_err(|_| missing(peer, ""))?;
        checked.session().map_err(|_| missing(peer, ""))?;
        output.push_str(&format!(
            "{} {} generation {} {}\n",
            peer.name(),
            checked.version,
            checked.generation,
            checked.executable_sha256
        ));
    }
    crate::write_stdout(output.as_bytes())?;
    Ok(0)
}
