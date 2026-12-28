//! The access control list of an entry in an open folder on macOS.

use std::ffi::CString;
use std::io;
use std::os::fd::BorrowedFd;

use nix::sys::stat::FileStat;
use weavon_alloc::macos_acl::{Account, read_attributes};

use super::{Principal, group_name, user_name};

// The attributes of `sys/attr.h`, in the order of the buffer.
const RETURNED: u32 = 0x8000_0000;
const DEVICE: u32 = 0x0000_0002;
const SECURITY: u32 = 0x0040_0000;
const INODE: u32 = 0x0200_0000;

/// Holds the longest list of macOS, which has 128 entries.
const MAX_BYTES: usize = 4096;

/// Returns each principal that the list of the entry `name` of `folder` lets
/// change the entry, or `None` when the entry is not the one of `stat`. One
/// call of the system gives the list and the inode number, so the list of a
/// different entry never counts as the list of this one.
pub(super) fn writers(
    folder: BorrowedFd<'_>,
    name: &[u8],
    stat: &FileStat,
) -> io::Result<Option<Vec<Principal>>> {
    let mut buffer = [0; MAX_BYTES];
    let attributes = RETURNED | DEVICE | SECURITY | INODE;
    read_attributes(folder, &CString::new(name)?, attributes, &mut buffer)?;
    let list = List::parse(&buffer).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            cold!("the entry has an access control list that Weavon cannot read"),
        )
    })?;
    let is_same = (list.device, list.inode) == (stat.st_dev, stat.st_ino);
    Ok(is_same.then(|| list.entries.iter().filter_map(writer).collect()))
}

struct List<'a> {
    device: i32,
    inode: u64,
    entries: &'a [[u8; 24]],
}

impl<'a> List<'a> {
    fn parse(buffer: &'a [u8]) -> Option<Self> {
        let size = number(&mut &*buffer)?;
        let mut rest = buffer.get(4..usize::try_from(size).ok()?)?;
        let returned = number(&mut rest)?;
        if returned & (DEVICE | INODE) != DEVICE | INODE {
            return None;
        }
        // The attributes of a volume, a folder, a file and a fork.
        take::<16>(&mut rest)?;
        let device = i32::from_ne_bytes(take(&mut rest)?);
        let mut security: &[u8] = &[];
        if returned & SECURITY != 0 {
            let start = rest;
            let [offset, length] = [number(&mut rest)?, number(&mut rest)?];
            let bytes = start.get(usize::try_from(offset).ok()?..)?;
            security = bytes.get(..usize::try_from(length).ok()?)?;
        }
        Some(List {
            device,
            inode: u64::from_ne_bytes(take(&mut rest)?),
            entries: entries(security)?,
        })
    }
}

/// Returns the entries of a `kauth_filesec` structure of `sys/kauth.h`.
fn entries(mut security: &[u8]) -> Option<&[[u8; 24]]> {
    const MAGIC: u32 = 0x012C_C16D;
    const NO_LIST: u32 = u32::MAX;
    if security.is_empty() {
        return Some(&[]);
    }
    let magic = number(&mut security)?;
    // The UUIDs of the owner and of the group.
    take::<32>(&mut security)?;
    let [count, _flags] = [number(&mut security)?, number(&mut security)?];
    match (magic, count) {
        (MAGIC, NO_LIST) => Some(&[]),
        (MAGIC, _) => security.as_chunks().0.get(..usize::try_from(count).ok()?),
        _ => None,
    }
}

fn writer(entry: &[u8; 24]) -> Option<Principal> {
    const KIND: u32 = 0xF;
    const ALLOW: u32 = 1;
    const ONLY_INHERIT: u32 = 1 << 8;
    const WRITE: u32 = 1 << 2;
    const DELETE: u32 = 1 << 4;
    const APPEND: u32 = 1 << 5;
    const DELETE_CHILD: u32 = 1 << 6;
    const WRITE_ATTRIBUTES: u32 = 1 << 8;
    const WRITE_EXTENDED_ATTRIBUTES: u32 = 1 << 10;
    const WRITE_SECURITY: u32 = 1 << 12;
    const CHANGE_OWNER: u32 = 1 << 13;
    const CHANGE: u32 = WRITE
        | DELETE
        | APPEND
        | DELETE_CHILD
        | WRITE_ATTRIBUTES
        | WRITE_EXTENDED_ATTRIBUTES
        | WRITE_SECURITY
        | CHANGE_OWNER;
    let mut rest = &entry[..];
    let uuid = take(&mut rest)?;
    let [flags, rights] = [number(&mut rest)?, number(&mut rest)?];
    let can_change = flags & KIND == ALLOW && flags & ONLY_INHERIT == 0 && rights & CHANGE != 0;
    can_change.then(|| match Account::from_uuid(&uuid) {
        Some(Account::User(id)) => Principal::User(user_name(id).into()),
        Some(Account::Group(id)) => Principal::Group(group_name(id).into()),
        None => Principal::User(uuid_text(&uuid).into()),
    })
}

fn uuid_text(uuid: &[u8; 16]) -> String {
    let mut out = String::with_capacity(36);
    for (index, &byte) in uuid.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        weavon_data::push_hex(&mut out, byte.into(), 2, false);
    }
    out
}

fn number(rest: &mut &[u8]) -> Option<u32> {
    take(rest).map(u32::from_ne_bytes)
}

fn take<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
    let (bytes, after) = rest.split_first_chunk()?;
    *rest = after;
    Some(*bytes)
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd as _;

    use super::*;

    #[test]
    fn a_list_counts_only_for_the_entry_with_its_inode_number() {
        let path = std::env::temp_dir().join(format!("weavon-acl-number-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        for (name, user) in [("one", "daemon"), ("other", "nobody")] {
            std::fs::write(path.join(name), "a").unwrap();
            let chmod = std::process::Command::new("/bin/chmod")
                .args(["+a", &format!("{user} allow write")])
                .arg(path.join(name))
                .status();
            assert!(chmod.unwrap().success());
        }
        let folder = std::fs::File::open(&path).unwrap();
        let [one, other] =
            ["one", "other"].map(|name| nix::sys::stat::lstat(&path.join(name)).unwrap());
        let read = |name: &[u8], stat| writers(folder.as_fd(), name, stat).unwrap();
        let found = [read(b"one", &one), read(b"one", &other)];
        let missing = writers(folder.as_fd(), b"missing", &one);
        std::fs::remove_dir_all(&path).unwrap();
        assert_eq!(found, [Some(vec![Principal::User("daemon".into())]), None]);
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    fn buffer(entries: u32, listed: u32) -> Vec<u8> {
        let mut security = 0x012C_C16D_u32.to_ne_bytes().to_vec();
        security.extend([0; 32]);
        security.extend(listed.to_ne_bytes());
        security.extend([0; 4]);
        for _ in 0..entries {
            security.extend([0x11; 16]);
            security.extend(1_u32.to_ne_bytes());
            security.extend((1_u32 << 2).to_ne_bytes());
        }
        let mut out = Vec::new();
        for word in [
            44 + security.len() as u32,
            RETURNED | DEVICE | SECURITY | INODE,
            0,
            0,
            0,
            0,
            7,
            16,
            security.len() as u32,
        ] {
            out.extend(word.to_ne_bytes());
        }
        out.extend(9_u64.to_ne_bytes());
        out.extend(security);
        out
    }

    #[test]
    fn the_longest_list_fits_and_an_unknown_account_keeps_its_uuid() {
        let full = buffer(128, 128);
        assert!(full.len() <= MAX_BYTES);
        let list = List::parse(&full).unwrap();
        assert_eq!((list.device, list.inode, list.entries.len()), (7, 9, 128));
        assert_eq!(
            writer(&list.entries[0]),
            Some(Principal::User(
                "11111111-1111-1111-1111-111111111111".into()
            ))
        );
        assert_eq!(List::parse(&buffer(0, u32::MAX)).unwrap().entries.len(), 0);
    }

    #[test]
    fn a_buffer_that_lacks_a_part_gives_no_list() {
        let full = buffer(2, 2);
        for size in 0..full.len() {
            assert!(List::parse(&full[..size]).is_none(), "{size} bytes");
        }
        assert!(List::parse(&buffer(2, 3)).is_none());
        for missing in [DEVICE, INODE] {
            let mut cut = full.clone();
            let returned = (RETURNED | DEVICE | SECURITY | INODE) & !missing;
            cut[4..8].copy_from_slice(&returned.to_ne_bytes());
            assert!(List::parse(&cut).is_none(), "{missing:#x}");
        }
    }
}
