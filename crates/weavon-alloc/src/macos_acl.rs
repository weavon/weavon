//! The macOS functions that read an access control list through an open folder.

use std::ffi::{CStr, c_char, c_int, c_ulong, c_void};
use std::io;
use std::os::fd::{AsRawFd as _, BorrowedFd};
use std::ptr;

#[repr(C)]
struct AttributeList {
    count: u16,
    reserved: u16,
    common: u32,
    volume: u32,
    folder: u32,
    file: u32,
    fork: u32,
}

// SAFETY: `sys/attr.h` and `membership.h` declare the functions with these
// types.
#[allow(unsafe_code, reason = "declares two functions of the macOS C library")]
unsafe extern "C" {
    unsafe fn getattrlistat(
        folder: c_int,
        name: *const c_char,
        attributes: *const AttributeList,
        buffer: *mut c_void,
        size: usize,
        options: c_ulong,
    ) -> c_int;
    unsafe fn mbr_uuid_to_id(uuid: *const [u8; 16], id: *mut u32, kind: *mut c_int) -> c_int;
}

/// Reads the attributes `common` of the entry `name` of `folder` into
/// `buffer`, in the format of `getattrlistat`(2). One call gives the
/// attributes of one entry, and it does not follow a link.
///
/// The buffer starts with the size of all the attributes, which is larger
/// than the buffer when they do not fit.
///
/// # Errors
///
/// The entry does not exist, or the system does not permit the read.
#[allow(unsafe_code, reason = "calls `getattrlistat`")]
pub fn read_attributes(
    folder: BorrowedFd<'_>,
    name: &CStr,
    common: u32,
    buffer: &mut [u8],
) -> io::Result<()> {
    const ATTRIBUTE_GROUPS: u16 = 5;
    const NO_FOLLOW: c_ulong = 0x1;
    const REPORT_FULL_SIZE: c_ulong = 0x4;
    let attributes = AttributeList {
        count: ATTRIBUTE_GROUPS,
        reserved: 0,
        common,
        volume: 0,
        folder: 0,
        file: 0,
        fork: 0,
    };
    // SAFETY: `folder` is open, `name` is a C string, and `attributes` is an
    // `attrlist`. The function writes at most `buffer.len()` bytes to
    // `buffer`, and it keeps no pointer.
    let result = unsafe {
        getattrlistat(
            folder.as_raw_fd(),
            name.as_ptr(),
            &raw const attributes,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            NO_FOLLOW | REPORT_FULL_SIZE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The user or the group of an entry of an access control list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    /// The number of a user.
    User(u32),
    /// The number of a group.
    Group(u32),
}

impl Account {
    /// Returns `None` when the system has no user and no group with `uuid`.
    #[allow(unsafe_code, reason = "calls `mbr_uuid_to_id`")]
    pub fn from_uuid(uuid: &[u8; 16]) -> Option<Self> {
        const USER: c_int = 0;
        const GROUP: c_int = 1;
        let (mut id, mut kind) = (0, -1);
        // SAFETY: `uuid` has the size of a `uuid_t`, the function writes one
        // number to each of `id` and `kind`, and it keeps no pointer.
        let result = unsafe { mbr_uuid_to_id(ptr::from_ref(uuid), &raw mut id, &raw mut kind) };
        match (result, kind) {
            (0, USER) => Some(Account::User(id)),
            (0, GROUP) => Some(Account::Group(id)),
            _ => None,
        }
    }
}
