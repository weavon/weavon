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

const PACK_USAGE: &str = "Usage: weavon pack install press|proof [--from DIR]\n       weavon pack import DIR\n       weavon pack list\n       weavon pack verify press|proof\n       weavon doctor pack\n\nOptions:\n      --from DIR   Install a signed companion pack from DIR.\n  -h, --help       Show this text.\n";

pub(crate) fn pack_command(args: &[String], doctor: bool, json: crate::JsonMode) -> Result<i32> {
    let usage = PACK_USAGE;
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        if json == crate::JsonMode::Output {
            return crate::help::json(Some("pack"));
        }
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
    let mut verified = Vec::with_capacity(peers.len());
    for peer in peers {
        let checked = host.verified(peer).map_err(|_| missing(peer, ""))?;
        checked.session().map_err(|_| missing(peer, ""))?;
        verified.push((peer, checked));
    }
    if json == crate::JsonMode::Output {
        let mut writer = weavon::ast::json::JsonWriter::new();
        writer.object(|w| {
            if doctor {
                w.field_bool("pack_root_configured", true);
            }
            w.field("packs", |w| {
                w.array(|w| {
                    for (peer, checked) in &verified {
                        w.item(|w| {
                            w.object(|w| {
                                w.field_str("name", peer.name())
                                    .field_str("version", &checked.version)
                                    .field_u64("generation", checked.generation)
                                    .field_str(
                                        "executable_sha256",
                                        &checked.executable_sha256.to_string(),
                                    );
                            });
                        });
                    }
                });
            });
        });
        let mut output = writer.into_string();
        output.push('\n');
        crate::write_stdout(output.as_bytes())?;
        return Ok(0);
    }
    let mut output = String::new();
    if doctor {
        output.push_str("The pack root is configured.\n");
    }
    for (peer, checked) in verified {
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
