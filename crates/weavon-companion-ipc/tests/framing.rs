//! Wire sizes, incremental decoding and malformed frames.

use weavon_base::{BudgetError, Fuel, json::JsonError};
use weavon_companion_ipc::{
    EDITOR_MAX_BODY, Error, FrameDecoder, Result, decode_frame, encode_frame, frame::MAX_HEADER,
};

fn prefix(header: u32, body: u64) -> Vec<u8> {
    [
        header.to_le_bytes().as_slice(),
        body.to_le_bytes().as_slice(),
    ]
    .concat()
}

fn budget() -> Fuel {
    Fuel::new(1 << 20, 1 << 20, 10)
}

#[test]
fn a_short_stream_never_reserves_the_missing_body() -> Result<()> {
    let mut wire = prefix(2, EDITOR_MAX_BODY);
    wire.extend_from_slice(b"{}x");
    let mut f = Fuel::new(64 << 20, 64 << 20, 4);
    let mut decoder = FrameDecoder::new(EDITOR_MAX_BODY, &mut f);
    decoder.feed(&wire)?;
    assert_eq!(decoder.finish().err(), Some(Error::Truncated));
    assert!(f.bytes_left() > (63 << 20));
    Ok(())
}

#[test]
fn chunking_does_not_change_fuel_charges() -> Result<()> {
    let wire = encode_frame(br#"{"t":"done"}"#, &[0; 8193], 8193, &mut budget())?;
    let mut measured = budget();
    let mut d = FrameDecoder::new(8193, &mut measured);
    d.feed(&wire)?;
    assert_eq!(d.finish()?.into_wire(), wire);
    let bytes = (1 << 20) - measured.bytes_left();
    let steps = (1 << 20) - measured.steps_left();
    for size in [1, 7, 13, 4096] {
        let mut exact = Fuel::new(bytes, steps, 10);
        let mut decoder = FrameDecoder::new(8193, &mut exact);
        for part in wire.chunks(size) {
            decoder.feed(part)?;
        }
        assert_eq!(decoder.finish()?.into_wire(), wire);
        assert_eq!((exact.bytes_left(), exact.steps_left()), (0, 0));
    }
    for (bytes, steps, reason) in [
        (bytes - 1, steps, BudgetError::BytesExhausted),
        (bytes, steps - 1, BudgetError::StepsExhausted),
    ] {
        let mut f = Fuel::new(bytes, steps, 10);
        assert_eq!(
            FrameDecoder::new(8193, &mut f).feed(&wire),
            Err(Error::Budget(reason))
        );
    }
    Ok(())
}

#[test]
fn rejects_lengths_on_byte_twelve_without_allocating() -> Result<()> {
    for (h, b, grant, cause) in [
        (0, 0, 0, Error::HeaderLength),
        (4097, 0, 0, Error::HeaderLength),
        (1, EDITOR_MAX_BODY + 1, EDITOR_MAX_BODY, Error::BodyLimit),
        (1, u64::MAX, u64::MAX, Error::Overflow),
        (1, isize::MAX as u64, u64::MAX, Error::Overflow),
        (1, 11, 10, Error::BodyLimit),
    ] {
        let input = prefix(h, b);
        let mut f = Fuel::new(0, 0, 0);
        assert_eq!(decode_frame(&input, grant, &mut f).err(), Some(cause));
        let mut decoder = FrameDecoder::new(grant, &mut f);
        decoder.feed(&input[..11])?;
        assert_eq!(decoder.feed(&input[11..]), Err(cause));
        assert_eq!(decoder.finish().err(), Some(cause));
    }
    Ok(())
}

#[test]
fn every_cut_and_every_split() -> Result<()> {
    let wire = encode_frame(
        r#"{"t":"done","meta":"文"}"#.as_bytes(),
        b"\xff\0abc",
        5,
        &mut budget(),
    )?;
    for cut in 0..wire.len() {
        let mut f = budget();
        assert_eq!(
            decode_frame(&wire[..cut], 5, &mut f).err(),
            Some(Error::Truncated)
        );
        let mut partial = FrameDecoder::new(5, &mut f);
        partial.feed(&wire[..cut])?;
        assert_eq!(partial.finish().err(), Some(Error::Truncated));
        let mut d = FrameDecoder::new(5, &mut f);
        d.feed(&wire[..cut])?;
        d.feed(&[])?;
        d.feed(&wire[cut..])?;
        assert!(d.is_complete());
        assert_eq!(d.finish()?.into_wire(), wire);
    }
    let mut f = budget();
    let mut d = FrameDecoder::new(5, &mut f);
    for chunk in wire.chunks(1) {
        d.feed(chunk)?;
    }
    assert_eq!(d.finish()?.into_wire(), wire);
    Ok(())
}

#[test]
fn extra_bytes_poison_the_entire_frame() -> Result<()> {
    let mut f = budget();
    let mut wire = encode_frame(b"{}", b"", 0, &mut f)?;
    let mut d = FrameDecoder::new(0, &mut f);
    d.feed(&wire)?;
    assert!(d.is_complete());
    assert_eq!(d.feed(&[1]), Err(Error::TrailingData));
    assert!(!d.is_complete());
    assert_eq!(d.finish().err(), Some(Error::TrailingData));
    wire.push(1);
    assert_eq!(
        decode_frame(&wire, 0, &mut f).err(),
        Some(Error::TrailingData)
    );
    assert_eq!(
        FrameDecoder::new(0, &mut f).feed(&wire),
        Err(Error::TrailingData)
    );
    Ok(())
}

#[test]
fn encoding_and_both_decoders_reject_invalid_headers() {
    for header in [
        b"{}{}".as_slice(),
        b"{",
        b"\"\xff\"",
        b"NaN",
        br#"{"a":1,"\u0061":2}"#,
        br#"{"meta":{"a":1,"a":2}}"#,
    ] {
        let mut wire = prefix(header.len() as u32, 0);
        wire.extend_from_slice(header);
        let err = encode_frame(header, b"", 0, &mut budget()).err();
        assert!(matches!(err, Some(Error::Json(_))));
        assert_eq!(decode_frame(&wire, 0, &mut budget()).err(), err);
        assert_eq!(FrameDecoder::new(0, &mut budget()).feed(&wire).err(), err);
    }
    assert_eq!(
        encode_frame(br#"{"t":1,"t":2}"#, b"", 0, &mut budget()),
        Err(Error::Json(JsonError::DuplicateKey))
    );
}

#[test]
fn max_header_and_budget_checks() -> Result<()> {
    let mut header = [b' '; MAX_HEADER];
    header[0] = b'1';
    let mut f = budget();
    let wire = encode_frame(&header, b"abc", 3, &mut f)?;
    assert_eq!(decode_frame(&wire, 3, &mut f)?.header(), header);
    assert_eq!(
        encode_frame(&[b' '; MAX_HEADER + 1], b"", 0, &mut f),
        Err(Error::HeaderLength)
    );
    assert_eq!(encode_frame(b"", b"", 0, &mut f), Err(Error::HeaderLength));
    assert_eq!(
        encode_frame(b"{}", b"abc", 2, &mut f),
        Err(Error::BodyLimit)
    );
    let mut zero = Fuel::new(10000, 0, 1);
    let steps = Error::Budget(BudgetError::StepsExhausted);
    assert_eq!(encode_frame(b"{}", b"", 0, &mut zero), Err(steps));
    assert_eq!(decode_frame(&wire, 3, &mut zero).err(), Some(steps));
    assert_eq!(FrameDecoder::new(3, &mut zero).feed(&wire), Err(steps));
    assert_eq!(zero.bytes_left(), 10000);
    let mut tiny = Fuel::new(1, 10000, 4);
    assert_eq!(
        FrameDecoder::new(3, &mut tiny).feed(&wire[..12]),
        Err(Error::Budget(BudgetError::BytesExhausted))
    );
    assert_eq!(tiny.bytes_left(), 1);
    Ok(())
}
