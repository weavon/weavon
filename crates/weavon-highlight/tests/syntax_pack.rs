//! The errors of the packer that `build.rs` uses.

#[path = "../syntax_pack.rs"]
#[expect(dead_code, reason = "`build.rs` uses more of the module")]
mod syntax_pack;

/// A syntax with one list and no context. The list includes the list `name` of
/// the same syntax.
fn with_included_list(name: &[u8]) -> Vec<u8> {
    let list = [&[1, 1, 1, 0, name.len() as u8], name].concat();
    [&[0, 0, 0, 1, 1, b'l'], list.as_slice(), &[0]].concat()
}

#[test]
fn an_included_list_has_no_control_character() {
    assert!(syntax_pack::parse_and_pack_syntax("", &with_included_list(b"other"), true).is_ok());
    for name in [&b"a\0b"[..], b"a\x1fb"] {
        assert!(syntax_pack::parse_and_pack_syntax("", &with_included_list(name), true).is_err());
    }
}

#[test]
fn a_number_has_a_limited_length() {
    let with_delimiters = |len: &[u8]| [&[0], len, &[0, 0, 0]].concat();
    assert!(syntax_pack::parse_and_pack_syntax("", &with_delimiters(&[0]), true).is_ok());
    for end in [&[2][..], &[0x7f], &[0x80, 0]] {
        let long = [&[0x80; 9], end].concat();
        assert!(syntax_pack::parse_and_pack_syntax("", &with_delimiters(&long), true).is_err());
    }
}
