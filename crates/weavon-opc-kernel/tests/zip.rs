//! The checks of the ZIP directory, the local headers and the content of an entry.

mod support;

use support::{BaseCodec, local_record, read_all, with};
use weavon_opc_kernel::{BudgetError, Codec, Error, Fuel, Result, Session, zip};

fn fuel() -> Fuel {
    Fuel::new(32 << 20, 100 << 20, 128)
}
fn session() -> Session<'static> {
    with(fuel())
}

fn read(b: &[u8]) -> Result<()> {
    read_all(b, &mut session()).map(drop)
}
fn small() -> Result<Vec<u8>> {
    zip::write([("x", b"abc".as_slice())], &mut session())
}

#[test]
fn known_crc_sorted_output_and_all_truncations() -> Result<()> {
    assert_eq!(BaseCodec::default().crc32(b"123456789"), 0xcbf43926);
    let items = [
        ("b", b"123456789".as_slice()),
        ("a", b"long long long long long"),
    ];
    let b = zip::write(items, &mut session())?;
    assert_eq!(zip::write(items.into_iter().rev(), &mut session())?, b);
    let files = read_all(&b, &mut session())?;
    assert_eq!(files[0].1, items[1].1);
    assert_eq!(files[1].1, items[0].1);
    for end in 0..b.len() {
        assert!(read(&b[..end]).is_err());
    }
    Ok(())
}
#[test]
fn descriptors_with_and_without_signature() -> Result<()> {
    for signed in [false, true] {
        let mut b = small()?;
        b[6] |= 8;
        b[34 + 8] |= 8;
        let mut descriptor = vec![];
        if signed {
            descriptor.extend_from_slice(b"PK\x07\x08");
        }
        descriptor.extend_from_slice(&b[14..26]);
        b[14..26].fill(0);
        let n = descriptor.len();
        b.splice(34..34, descriptor);
        let end = b.len();
        b[end - 6] = 34 + n as u8;
        read(&b)?;
        for i in 0..n {
            b[34 + i] ^= 1;
            assert_eq!(read(&b), Err(Error::Descriptor));
            b[34 + i] ^= 1;
        }
    }
    Ok(())
}
#[test]
fn local_and_directory_disagreements() -> Result<()> {
    let mut b = small()?;
    for i in [4, 6, 8, 14, 18, 22, 26, 28, 30, 34 + 42] {
        b[i] ^= 1;
        assert!(read(&b).is_err(), "{i}");
        b[i] ^= 1;
    }
    let mut b = zip::write(
        [("x", b"abc".as_slice()), ("y", b"abc".as_slice())],
        &mut session(),
    )?;
    b[68 + 47 + 42] = 0;
    assert_eq!(read(&b), Err(Error::EntryRange));
    Ok(())
}
#[test]
fn zip64_all_fields_and_oversized_claims() -> Result<()> {
    let b = small()?;
    let mut out = b[..31].to_vec();
    out[4] = 45;
    out[18..26].fill(255);
    out[28] = 20;
    out.extend_from_slice(&[1, 0, 16, 0]);
    for _ in 0..2 {
        out.extend_from_slice(&3u64.to_le_bytes());
    }
    out.extend_from_slice(b"abc");
    let offset = out.len();
    out.extend_from_slice(&b[34..34 + 47]);
    out[offset + 6] = 45;
    out[offset + 20..offset + 28].fill(255);
    out[offset + 42..offset + 46].fill(255);
    out[offset + 30] = 28;
    out.extend_from_slice(&[1, 0, 24, 0]);
    for n in [3u64, 3, 0] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    let end = out.len();
    out.extend_from_slice(b"PK\x06\x06");
    out.extend_from_slice(&44u64.to_le_bytes());
    out.extend_from_slice(&[45, 0, 45, 0]);
    for n in [0u64, 1, 1, 75, 54] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(b"PK\x06\x07\0\0\0\0");
    out.extend_from_slice(&(end as u64).to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    out.extend_from_slice(&[255; 12]);
    out.extend_from_slice(&[0; 2]);
    read(&out)?;
    for i in [
        35,
        43,
        offset + 51,
        offset + 59,
        offset + 67,
        end + 24,
        end + 32,
        end + 40,
        end + 48,
        end + 64,
    ] {
        let mut broken = out.clone();
        broken[i..i + 8].fill(255);
        assert!(read(&broken).is_err());
    }
    Ok(())
}
#[test]
fn dishonest_deflate_size_fails_with_room_left() -> Result<()> {
    let mut b = zip::write([("x", vec![1; 65536].as_slice())], &mut session())?;
    let cd = b.len() - 22 - 47;
    b[22..26].copy_from_slice(&1u32.to_le_bytes());
    b[cd + 24..cd + 28].copy_from_slice(&1u32.to_le_bytes());
    let mut s = with(Fuel::new(2000, 10000, 10));
    assert_eq!(read_all(&b, &mut s).map(drop), Err(Error::Size));
    assert!(s.fuel.bytes_left() > 1500);
    assert_eq!(
        read_all(&b, &mut with(Fuel::new(1024, 0, 1))).map(drop),
        Err(Error::Budget(BudgetError::StepsExhausted))
    );
    Ok(())
}

#[test]
fn zip64_count_writer_round_trips_at_the_sentinel() -> Result<()> {
    let names: Vec<_> = (0..65535).map(|i| format!("{i:05}")).collect();
    let b = zip::write(
        names.iter().map(|s| (s.as_str(), b"".as_slice())),
        &mut session(),
    )?;
    assert!(b[b.len() - 98..].starts_with(b"PK\x06\x06"));
    let entries = read_all(&b, &mut session())?;
    assert_eq!(entries.len(), 65535);
    assert_eq!(entries[65534].0, "65534");
    Ok(())
}

#[test]
fn zip64_descriptors_check_both_sizes() -> Result<()> {
    let b = small()?;
    let mut out = b[..31].to_vec();
    out[4] = 45;
    out[6] |= 8;
    out[14..18].fill(0);
    out[18..26].fill(255);
    out[28] = 20;
    out.extend_from_slice(&[1, 0, 16, 0]);
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(b"abc");
    out.extend_from_slice(b"PK\x07\x08");
    out.extend_from_slice(&b[14..18]);
    for _ in 0..2 {
        out.extend_from_slice(&3u64.to_le_bytes());
    }
    let start = out.len();
    out.extend_from_slice(&b[34..]);
    out[start + 6] = 45;
    out[start + 8] |= 8;
    let end = out.len();
    out[end - 6] = start as u8;
    read(&out)?;
    for i in [start - 16, start - 8] {
        out[i] ^= 1;
        assert_eq!(read(&out), Err(Error::Descriptor));
        out[i] ^= 1;
    }
    Ok(())
}

#[test]
fn inconsistent_modification_time_is_rejected_unless_central_time_is_unset() -> Result<()> {
    let mut b = small()?;
    b[10] = 1;
    read(&b)?;
    b[34 + 12] = 2;
    assert_eq!(read(&b), Err(Error::Header));
    Ok(())
}

#[test]
fn non_ascii_requires_utf8_flag() -> Result<()> {
    let mut b = zip::write([("café.bin", b"x".as_slice())], &mut session())?;
    let cd = 31 + "café.bin".len();
    b[7] = 0;
    b[cd + 9] = 0;
    assert_eq!(read(&b), Err(Error::UnsupportedZip));
    Ok(())
}

#[test]
fn indexed_read_charges_only_the_requested_payload() -> Result<()> {
    let bytes = zip::write(
        [("large", vec![0; 1 << 20].as_slice()), ("small", b"ok")],
        &mut session(),
    )?;
    let s = &mut with(Fuel::new(1 << 14, 1 << 22, 64));
    let index = zip::Index::open(&bytes, s)?;
    let names: Vec<_> = index.members().map(|m| m.name()).collect();
    assert_eq!(names, ["large", "small"]);
    let small = index.member("small").ok_or(Error::Zip)?;
    assert_eq!(small.read(s)?, b"ok");
    let large = index.member("large").ok_or(Error::Zip)?;
    assert_eq!(
        large.read(s),
        Err(Error::Budget(BudgetError::BytesExhausted))
    );
    Ok(())
}

#[test]
fn indexed_rewrite_keeps_a_large_unread_member() -> Result<()> {
    let data = vec![42; 1 << 20];
    let b = zip::write(
        [("change", b"one".as_slice()), ("untouched", &data)],
        &mut session(),
    )?;
    let s = &mut with(Fuel::new(128 << 10, 1 << 22, 32));
    let index = zip::Index::open(&b, s)?;
    let output = index.write_replacing(&[("change", b"updated")], s)?;
    let saved = zip::Index::open(&output, s)?;
    let changed = saved.member("change").ok_or(Error::Zip)?;
    assert_eq!(changed.read(s)?, b"updated");
    let s = &mut session();
    let old = index.member("untouched").ok_or(Error::Zip)?;
    let new = saved.member("untouched").ok_or(Error::Zip)?;
    assert_eq!(local_record(new, s)?, local_record(old, s)?);
    assert_eq!(new.read(s)?, data);
    Ok(())
}

#[test]
fn percent_aliases_cannot_bypass_name_validation() -> Result<()> {
    let data = b"a".as_slice();
    assert_eq!(
        zip::write([("é.bin", data), ("%C3%A9.bin", data)], &mut session()),
        Err(Error::DuplicateName)
    );
    for name in ["a%FF", "a%C2%80", "%C2%A0", "a%C3"] {
        assert_eq!(
            zip::write([(name, data)], &mut session()),
            Err(Error::PartName)
        );
    }
    Ok(())
}
