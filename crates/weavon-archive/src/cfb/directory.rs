use super::header::{u16_at, u32_at, u64_at};
use super::{CfbEntry, CfbEntryKind, CfbError, CfbFault, CfbLimits, CfbVersion};

pub(super) const ENTRY_LEN: usize = 128;
const NO_STREAM: u32 = 0xFFFF_FFFF;
const NAME_FIELD_LEN: usize = 64;

struct Raw {
    entry: CfbEntry,
    left: u32,
    right: u32,
    child: u32,
}

enum Task {
    SiblingTree { id: u32, parent: usize },
    Emit { raw: Raw, parent: usize },
}

pub(super) fn walk(
    directory: &[u8],
    version: CfbVersion,
    limits: &CfbLimits,
) -> Result<Vec<CfbEntry>, CfbError> {
    let mut seen = vec![false; directory.len() / ENTRY_LEN];
    let root = parse(directory, version, 0, &mut seen)?;
    if root.entry.kind != CfbEntryKind::RootStorage {
        return Err(CfbFault::RootEntry.into());
    }
    let mut stack = Vec::new();
    if root.child != NO_STREAM {
        stack.push(Task::SiblingTree {
            id: root.child,
            parent: 0,
        });
    }
    let mut entries = vec![root.entry];
    let mut depths = vec![0];
    while let Some(task) = stack.pop() {
        match task {
            Task::SiblingTree { id, parent } => {
                let raw = parse(directory, version, id, &mut seen)?;
                if raw.entry.kind == CfbEntryKind::RootStorage {
                    return Err(CfbFault::EntryKind { id }.into());
                }
                let (left, right) = (raw.left, raw.right);
                if right != NO_STREAM {
                    stack.push(Task::SiblingTree { id: right, parent });
                }
                stack.push(Task::Emit { raw, parent });
                if left != NO_STREAM {
                    stack.push(Task::SiblingTree { id: left, parent });
                }
            }
            Task::Emit { raw, parent } => {
                if entries.len() >= limits.max_entries {
                    return Err(CfbError::TooManyEntries {
                        limit: limits.max_entries,
                    });
                }
                let Raw {
                    mut entry, child, ..
                } = raw;
                let depth = depths[parent] + 1;
                if depth > limits.max_depth {
                    return Err(CfbError::TooDeep {
                        limit: limits.max_depth,
                    });
                }
                entry.path = match entries[parent].path.as_str() {
                    "" => entry.name.clone(),
                    parent_path => format!("{parent_path}/{}", entry.name),
                };
                let is_storage = entry.kind == CfbEntryKind::Storage;
                entries.push(entry);
                depths.push(depth);
                if is_storage && child != NO_STREAM {
                    stack.push(Task::SiblingTree {
                        id: child,
                        parent: entries.len() - 1,
                    });
                }
            }
        }
    }
    Ok(entries)
}

fn parse(
    directory: &[u8],
    version: CfbVersion,
    id: u32,
    seen: &mut [bool],
) -> Result<Raw, CfbError> {
    let at = id as usize;
    let slot = seen.get_mut(at).ok_or(CfbFault::EntryOutOfRange { id })?;
    if *slot {
        return Err(CfbFault::EntryRevisited { id }.into());
    }
    *slot = true;
    let bytes = &directory[at * ENTRY_LEN..(at + 1) * ENTRY_LEN];
    let kind = match bytes[0x42] {
        1 => CfbEntryKind::Storage,
        2 => CfbEntryKind::Stream,
        5 => CfbEntryKind::RootStorage,
        _ => return Err(CfbFault::EntryKind { id }.into()),
    };
    let name = name(bytes).ok_or(CfbFault::EntryName { id })?;
    let mut clsid = [0; 16];
    clsid.copy_from_slice(&bytes[0x50..0x60]);
    let size = match version {
        CfbVersion::V3 => u64_at(bytes, 0x78) & 0xFFFF_FFFF,
        CfbVersion::V4 => u64_at(bytes, 0x78),
    };
    Ok(Raw {
        entry: CfbEntry {
            path: String::new(),
            name,
            kind,
            size,
            clsid,
            created_filetime: u64_at(bytes, 0x64),
            modified_filetime: u64_at(bytes, 0x6C),
            start_sector: u32_at(bytes, 0x74),
        },
        left: u32_at(bytes, 0x44),
        right: u32_at(bytes, 0x48),
        child: u32_at(bytes, 0x4C),
    })
}

fn name(bytes: &[u8]) -> Option<String> {
    let len = usize::from(u16_at(bytes, 0x40));
    if len % 2 != 0 || !(4..=NAME_FIELD_LEN).contains(&len) {
        return None;
    }
    let units: Vec<u16> = bytes[..len]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let (&terminator, units) = units.split_last()?;
    if terminator != 0 {
        return None;
    }
    let name = String::from_utf16_lossy(units);
    (!name.contains('/')).then_some(name)
}
