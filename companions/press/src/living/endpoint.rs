use super::{Access, Error, Job, LegacyTexPdfExport, MAX_BODY, handle_bound, open};
use crate::wire::{self, check, field, number, shape, string, text};
use std::{path::Path, time::Duration};
use weavon_base::{Fuel, json::JsonRef};

pub(crate) const OPS: &[&str] = &[
    "living.link",
    "living.list",
    "living.remove",
    "living.update",
    "living.undo",
];

pub(crate) fn settings(config: JsonRef<'_>) -> wire::Result<(&Path, Access<'_>)> {
    let root = Path::new(string(config, "root")?);
    check(root.is_absolute())?;
    let reviewer = string(config, "reviewer")?;
    let approval = config.get("approval").map(text).transpose()?;
    shape(config, 2 + usize::from(approval.is_some()))?;
    check(super::valid_reviewer(reviewer))?;
    Ok((root, Access { reviewer, approval }))
}

fn response(error: Error) -> wire::Error {
    match error {
        Error::Limit
        | Error::Storage(weavon_change_set::Error::Budget(_))
        | Error::Graph(weavon_living::Error::Budget(_)) => wire::Error::Limit,
        Error::Unsupported | Error::Unlinked => wire::Error::Unsupported,
        _ => wire::Error::Invalid,
    }
}

pub(crate) fn dispatch(j: wire::Job<'_, '_>, f: &mut Fuel) -> wire::Result<Vec<u8>> {
    let config = field(j.config.ok_or(wire::Error::Unsupported)?, "living")?;
    let (root, access) = settings(config)?;
    let mut nonce = None;
    let mut tree = None;
    let mut target = None;
    if j.host_mode {
        check(Path::new(string(j.meta, "project_dir")?) == root)?;
        if j.op != "living.list" {
            check(string(j.meta, "reviewer")? == access.reviewer)?;
        }
        match j.op {
            "living.list" => shape(j.meta, 1)?,
            "living.link" => {
                shape(j.meta, 3)?;
                nonce = Some(string(j.meta, "project_nonce")?);
            }
            "living.remove" => shape(j.meta, 2)?,
            "living.update" => {
                let approved = j.meta.get("approval").map(text).transpose()?;
                shape(j.meta, 3 + usize::from(approved.is_some()))?;
                check(approved == access.approval)?;
                tree = Some(wire::digest(j.meta, "workspace_tree_sha256")?);
            }
            "living.undo" => {
                if j.meta.get("target_generation").is_some() {
                    target = Some(number(j.meta, "target_generation")?);
                }
                shape(j.meta, 2 + usize::from(target.is_some()))?;
                check(j.body.len == 0)?;
            }
            _ => return Err(wire::Error::Unsupported),
        }
    } else {
        shape(j.meta, 0)?;
    }
    let body = if let Some(generation) = target {
        format!(r#"{{"generation":{generation}}}"#).into_bytes()
    } else {
        j.body.read_capped(MAX_BODY)?
    };
    let mut store = open(root, f).map_err(response)?;
    let job = Job {
        op: j.op,
        body: &body,
        max_out: j.grant.max_out.min(32 << 20) as usize,
        deadline: j.started + Duration::from_millis(j.grant.ms.min(60_000)),
    };
    let pin = super::Binding {
        nonce,
        tree,
        summary: j.host_mode,
    };
    handle_bound(&mut store, &access, job, &mut LegacyTexPdfExport, pin, f).map_err(response)
}
