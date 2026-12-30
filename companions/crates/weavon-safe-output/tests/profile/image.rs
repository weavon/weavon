use crate::{accepts, support::*};
use weavon_safe_output::GrammarId::SafeImageV1;

fn png(depth: u8, color: u8, width: u8, before: &[(&[u8; 4], &[u8])], rows: &[u8]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let height = (rows.len() / (1 + row(depth, color, width))) as u8;
    chunk(
        &mut out,
        b"IHDR",
        &[0, 0, 0, width, 0, 0, 0, height, depth, color, 0, 0, 0],
    );
    for (tag, bytes) in before {
        chunk(&mut out, *tag, bytes);
    }
    chunk(&mut out, b"IDAT", &zlib(rows));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn row(depth: u8, color: u8, width: u8) -> usize {
    let samples = [1, 0, 3, 1, 2, 0, 4][usize::from(color)];
    (usize::from(width) * samples * usize::from(depth)).div_ceil(8)
}

const COLORS: [u8; 32] = [
    0, 0, 122, 38, 0, 0, 128, 132, 0, 0, 250, 0, 0, 0, 128, 232, 0, 0, 117, 48, 0, 0, 234, 96, 0,
    0, 58, 152, 0, 0, 23, 112,
];

#[test]
fn png_colour_chunks_have_one_meaning() {
    let gray = |before: &[(&[u8; 4], &[u8])]| accepts(SafeImageV1, &png(8, 0, 1, before, &[0, 7]));
    assert!(gray(&[]));
    assert!(gray(&[
        (b"sRGB", &[0]),
        (b"gAMA", &[0, 0, 177, 143]),
        (b"cHRM", &COLORS)
    ]));
    assert!(gray(&[(b"pHYs", &[0, 0, 11, 19, 0, 0, 11, 19, 1])]));
    assert!(gray(&[(b"tRNS", &[0, 7]), (b"bKGD", &[0, 255])]));
    for bad in [
        [(b"gAMA", &[0, 0, 0, 1][..])],
        [(b"gAMA", &[0, 1, 134, 160])],
        [(b"cHRM", &[0; 32])],
        [(b"pHYs", &[0, 0, 0, 0, 0, 0, 11, 19, 1])],
        [(b"pHYs", &[128, 0, 0, 0, 0, 0, 11, 19, 1])],
        [(b"pHYs", &[0, 0, 11, 19, 0, 0, 11, 19, 2])],
        [(b"tRNS", &[1, 0])],
        [(b"bKGD", &[1, 0])],
        [(b"sRGB", &[4])],
        [(b"PLTE", &[1, 2, 3])],
        [(b"tEXt", b"a\0b")],
    ] {
        assert!(!gray(&bad), "{bad:?}");
    }
    assert!(!gray(&[(b"sRGB", &[0]), (b"sRGB", &[0])]));
}

#[test]
fn png_samples_stay_inside_the_palette() {
    let palette: (&[u8; 4], &[u8]) = (b"PLTE", &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let indexed = |rows: &[u8]| accepts(SafeImageV1, &png(2, 3, 3, &[palette], rows));
    assert!(indexed(&[0, 0b0001_1000]));
    assert!(!indexed(&[0, 0b0001_1100]));
    assert!(!indexed(&[0, 0b0001_1001]));
    for (filter, second) in [
        (0, 0b0110_0000),
        (1, 0b0110_0000),
        (2, 0b0101_0000),
        (3, 0b0101_1000),
        (4, 0b0101_0000),
    ] {
        assert!(indexed(&[0, 0b0001_0000, filter, second]), "{filter}");
    }
    assert!(!indexed(&[0, 0b0110_0000, 2, 0b0110_0000]));
    assert!(!indexed(&[5, 0]));
}

fn huffman(out: &mut Vec<u8>, slot: u8, codes: &[&[u8]]) {
    let mut table = vec![slot];
    table.extend((0..16).map(|i| codes.get(i).map_or(0, |c| c.len() as u8)));
    table.extend(codes.concat());
    marker(out, 196, &table);
}

fn start(frame: u8, size: u8) -> Vec<u8> {
    let mut out = vec![255, 216];
    marker(&mut out, 219, &[&[0][..], &[1; 64]].concat());
    marker(&mut out, frame, &[8, 0, size, 0, size, 1, 1, 17, 0]);
    out
}

fn scan(out: &mut Vec<u8>, table: u8, spectrum: [u8; 3], bits: &[u8]) {
    marker(out, 218, &[&[1, 1, table][..], &spectrum].concat());
    out.extend(bits);
}

type Scan = (u8, [u8; 3], &'static [u8]);

const SCANS: [Scan; 4] = [
    (0, [0, 0, 1], &[0x7f]),
    (0, [0, 0, 16], &[0x7f]),
    (0, [1, 63, 1], &[0xaf]),
    (0, [1, 63, 16], &[0x7f]),
];

fn progressive(scans: &[Scan]) -> Vec<u8> {
    let mut out = start(194, 8);
    huffman(&mut out, 0, &[&[0]]);
    huffman(&mut out, 16, &[&[0], &[1]]);
    for (table, spectrum, bits) in scans {
        scan(&mut out, *table, *spectrum, bits);
    }
    out.extend([255, 217]);
    out
}

#[test]
fn progressive_scans_refine_every_coefficient_once() {
    assert!(accepts(SafeImageV1, &progressive(&SCANS)));
    let with = |i: usize, scan: Scan| {
        let mut scans = SCANS;
        scans[i] = scan;
        accepts(SafeImageV1, &progressive(&scans))
    };
    assert!(with(2, (0, [1, 63, 1], &[0x8f])));
    assert!(with(3, (0, [1, 63, 16], &[0x3f])));
    assert!(!with(3, (0, [1, 63, 16], &[0x7e])));
    assert!(!with(3, (0, [1, 63, 16], &[0x7f, 0xff, 0])));
    assert!(!with(1, (0, [0, 0, 32], &[0x7f])));
    assert!(!with(1, (0, [0, 0, 1], &[0x7f])));
    assert!(!with(2, (0, [1, 62, 1], &[0xaf])));
    assert!(!with(2, (0, [0, 63, 1], &[0xaf])));
    assert!(!with(0, (0, [1, 63, 1], &[0xaf])));
    for lost in 0..SCANS.len() {
        let mut scans = SCANS.to_vec();
        scans.remove(lost);
        assert!(!accepts(SafeImageV1, &progressive(&scans)), "{lost}");
    }
    let mut twice = SCANS.to_vec();
    twice.push(SCANS[3]);
    assert!(!accepts(SafeImageV1, &progressive(&twice)));
}

fn restarts(interval: u8, body: &[u8]) -> Vec<u8> {
    let mut out = start(192, 16);
    huffman(&mut out, 0, &[&[0]]);
    huffman(&mut out, 16, &[&[0]]);
    if interval > 0 {
        marker(&mut out, 221, &[0, interval]);
    }
    scan(&mut out, 0, [0, 63, 0], body);
    out.extend([255, 217]);
    out
}

#[test]
fn restart_markers_follow_the_interval() {
    let cases: [(u8, &[u8], bool); 11] = [
        (0, &[0], true),
        (0, &[1], false),
        (0, &[0b0000_0000, 255], false),
        (2, &[0x0f, 255, 208, 0x0f], true),
        (2, &[0x0f, 255, 209, 0x0f], false),
        (2, &[0x0f, 0x0f], false),
        (2, &[0x0f, 255, 208, 0x0f, 255, 209], false),
        (2, &[0x0f, 255, 255, 208, 0x0f], false),
        (3, &[0x03, 255, 208, 0x3f], true),
        (
            1,
            &[0x3f, 255, 208, 0x3f, 255, 209, 0x3f, 255, 210, 0x3f],
            true,
        ),
        (
            1,
            &[0x3f, 255, 208, 0x3f, 255, 209, 0x3f, 255, 208, 0x3f],
            false,
        ),
    ];
    for (interval, body, expected) in cases {
        let file = restarts(interval, body);
        assert_eq!(
            accepts(SafeImageV1, &file),
            expected,
            "{interval} {body:02x?}"
        );
    }
}

#[test]
fn unused_jpeg_tables_and_segments_are_refused() {
    let file = restarts(2, &[0x0f, 255, 208, 0x0f]);
    let end = file.len() - 2;
    let insert = |at: usize, tag: u8, bytes: &[u8]| {
        let mut out = file[..at].to_vec();
        marker(&mut out, tag, bytes);
        out.extend(&file[at..]);
        accepts(SafeImageV1, &out)
    };
    let table = [&[1][..], &[1; 64]].concat();
    for at in [2, end] {
        assert!(!insert(at, 219, &table));
        assert!(!insert(at, 221, &[0, 9]));
        assert!(!insert(at, 225, b"Exif"));
        assert!(!insert(at, 254, b"note"));
    }
}
