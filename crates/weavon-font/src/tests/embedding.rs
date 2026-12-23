//! Tests of the `OS/2` embedding permissions.

use super::*;

fn font_with_fs_type(version: u16, fs_type: u16) -> Vec<u8> {
    let mut os2 = vec![0u8; 78];
    os2[0..2].copy_from_slice(&version.to_be_bytes());
    os2[8..10].copy_from_slice(&fs_type.to_be_bytes());
    font(&[square()], Vec::new(), vec![(*b"OS/2", os2)])
}

fn rights(version: u16, fs_type: u16) -> EmbeddingRights {
    let bytes = font_with_fs_type(version, fs_type);
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    face.embedding_rights()
}

#[test]
fn each_permission_gives_its_embedding_method() {
    use EmbeddingMethod::{Outlines, Subset, WholeFont};
    use EmbeddingPermission::{Editable, Installable, PreviewAndPrint, Restricted};
    for (fs_type, permission, no_subsetting, bitmap_only, method) in [
        (0x0000, Installable, false, false, Subset),
        (0x0002, Restricted, false, false, Outlines),
        (0x0004, PreviewAndPrint, false, false, Subset),
        (0x0008, Editable, false, false, Subset),
        (0x0100, Installable, true, false, WholeFont),
        (0x0104, PreviewAndPrint, true, false, WholeFont),
        (0x0102, Restricted, true, false, Outlines),
        (0x0200, Installable, false, true, Outlines),
        (0x0308, Editable, true, true, Outlines),
    ] {
        let r = rights(4, fs_type);
        assert_eq!(
            (r.permission, r.no_subsetting, r.bitmap_only, r.method()),
            (permission, no_subsetting, bitmap_only, method),
            "fsType {fs_type:#06x}"
        );
    }
}

#[test]
fn the_least_restrictive_permission_applies() {
    use EmbeddingPermission::{Editable, PreviewAndPrint};
    assert_eq!(rights(2, 0x0006).permission, PreviewAndPrint);
    assert_eq!(rights(2, 0x000C).permission, Editable);
    assert_eq!(rights(2, 0x000E).permission, Editable);
}

#[test]
fn old_table_versions_define_only_the_permission_bits() {
    for version in [0, 1] {
        let r = rights(version, 0x0304);
        assert_eq!(r.permission, EmbeddingPermission::PreviewAndPrint);
        assert!(!r.no_subsetting && !r.bitmap_only);
        assert_eq!(r.method(), EmbeddingMethod::Subset);
    }
}

#[test]
fn a_font_without_a_usable_os2_table_is_installable() {
    for extra in [vec![], vec![(*b"OS/2", vec![0, 4, 0, 0, 0, 0, 0, 0, 0])]] {
        let bytes = font(&[square()], Vec::new(), extra);
        let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
        assert_eq!(face.embedding_rights(), EmbeddingRights::default());
        assert_eq!(face.embedding_rights().method(), EmbeddingMethod::Subset);
    }
}
