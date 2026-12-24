//! The fuel of character names such as `&eacute;`.

/// The measured fuel to make the table of all names. The first name that is not
/// in `NAMES_WITH_NO_TABLE` needs it.
pub(crate) const UNITS_PER_TABLE: u64 = 12_100_000;
const NAMES_WITH_NO_TABLE: [&[u8]; 6] = [b"amp", b"apos", b"gt", b"lt", b"nbsp", b"quot"];
/// The longest name with its semicolon.
pub(crate) const MAX_LEN: usize = 32;

/// Tells whether the bytes after `&` start with a name that needs the table.
pub(crate) fn needs_table(after: &[u8]) -> bool {
    let is_name = |byte: &&u8| byte.is_ascii_alphanumeric();
    let len = after.iter().take(MAX_LEN).take_while(is_name).count();
    let name = after.split_at_checked(len);
    name.is_some_and(|(name, after)| {
        !name.is_empty() && after.first() == Some(&b';') && !NAMES_WITH_NO_TABLE.contains(&name)
    })
}
