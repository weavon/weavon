use weavon_cos::{RedactOptions, RedactStats};

use crate::common::contains;
use crate::redact::{redacted, report, text_target};
use crate::redact_channels::{
    TERM, boxed, codestream, remaining, shown_texts, with_jpeg_2000, with_stream,
};

const GRAY: &[u8] = b"\x01\0\0\0\0\0\x11";
const SRGB: &[u8] = b"\x01\0\0\0\0\0\x10";

fn number(value: usize) -> [u8; 4] {
    (value as u32).to_be_bytes()
}

fn long_boxed(kind: &[u8], body: &[u8]) -> Vec<u8> {
    let len = (body.len() as u64 + 16).to_be_bytes();
    [b"\0\0\0\x01", kind, &len, body].concat()
}

fn open_boxed(kind: &[u8], body: &[u8]) -> Vec<u8> {
    [b"\0\0\0\0", kind, body].concat()
}

/// An ICC profile (ISO 15076-1) with a table and a text of each type.
fn profile(space: &[u8; 4], text: &str) -> Vec<u8> {
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let tags = [
        (b"A2B0", [&b"mft1\0\0\0\0"[..], &[7; 24]].concat()),
        (b"cprt", [b"text\0\0\0\0", text.as_bytes(), b"\0"].concat()),
        (
            b"desc",
            [
                b"desc\0\0\0\0",
                &number(text.len() + 1)[..],
                text.as_bytes(),
                &[0; 79],
            ]
            .concat(),
        ),
        (
            b"dmnd",
            [
                &b"mluc\0\0\0\0\0\0\0\x01\0\0\0\x0CenUS"[..],
                &number(wide.len()),
                &number(28),
                &wide,
            ]
            .concat(),
        ),
    ];
    let mut header = vec![0; 128];
    header[16..20].copy_from_slice(space);
    header[36..40].copy_from_slice(b"acsp");
    header[84..100].fill(9);
    let mut table = number(tags.len()).to_vec();
    let mut data = Vec::new();
    for (name, tag) in &tags {
        let start = header.len() + 4 + 12 * tags.len() + data.len();
        table.extend([&name[..], &number(start), &number(tag.len())].concat());
        data.extend(tag);
    }
    let len = header.len() + table.len() + data.len();
    header[..4].copy_from_slice(&number(len));
    [header, table, data].concat()
}

fn colr(method: u8, profile: &[u8]) -> Vec<u8> {
    [&[method, 0, 1][..], profile].concat()
}

fn size(components: u8) -> Vec<u8> {
    let body = [
        &b"\0\0\0\x01\0\0\0\x01\0"[..],
        &[components],
        b"\x07\x07\0\0",
    ]
    .concat();
    boxed(b"ihdr", &body)
}

fn image(header: &[u8]) -> Vec<u8> {
    let start = boxed(b"jP  ", b"\r\n\x87\n");
    let code = [&codestream(0)[..], b"\xFF\xD9"].concat();
    [&start[..], header, &boxed(b"jp2c", &code)].concat()
}

fn header(components: u8, color: &[u8]) -> Vec<u8> {
    [size(components), color.to_vec()].concat()
}

fn without_term(data: &[u8], image_metadata: bool) -> (Vec<u8>, RedactStats) {
    let mut options = RedactOptions::default();
    options.image_metadata = image_metadata;
    redacted(&with_jpeg_2000(data), &[text_target(TERM)], &options)
}

#[test]
fn a_color_profile_with_a_term_becomes_an_enumerated_color_space() {
    let best = |space: &[u8]| [&[1, 0, 1][..], &space[3..]].concat();
    for (space, components, enumerated) in [
        (b"GRAY", 1, GRAY),
        (b"GRAY", 2, GRAY),
        (b"RGB ", 3, SRGB),
        (b"RGB ", 4, SRGB),
    ] {
        let clean = colr(2, &profile(space, "Copyright"));
        let held = colr(2, &profile(space, TERM));
        let (new, other) = (best(enumerated), boxed(b"cdef", b"\0\0"));
        let after = |color: &[u8]| [header(components, color), other.clone()].concat();
        let expected = image(&boxed(b"jp2h", &after(&boxed(b"colr", &new))));
        for form in [boxed, long_boxed] {
            let before = image(&boxed(b"jp2h", &after(&form(b"colr", &held))));
            for image_metadata in [false, true] {
                let (out, stats) = without_term(&before, image_metadata);
                assert_eq!((stats.streams, stats.unchecked), (1, 0));
                assert!(contains(&out, &expected));
                assert!(report(&out, &[TERM]).clean);
                assert!(!remaining(&out, &[TERM]).holds_target);
                let data = image(&boxed(b"jp2h", &after(&form(b"colr", &clean))));
                let (out, stats) = without_term(&data, image_metadata);
                assert_eq!((stats.streams, stats.unchecked), (0, 0));
                assert!(contains(&out, &data));
            }
        }
    }
}

#[test]
fn a_new_color_box_changes_the_length_of_the_header_in_each_form() {
    let held = colr(2, &profile(b"RGB ", TERM));
    let clean = colr(2, &profile(b"RGB ", "Copyright"));
    let new = boxed(b"colr", b"\x01\0\x01\0\0\0\x10");
    let two = |color: Vec<u8>| [color, boxed(b"colr", &clean)].concat();
    for (before, after) in [
        (
            long_boxed(b"jp2h", &header(3, &boxed(b"colr", &held))),
            long_boxed(b"jp2h", &header(3, &new)),
        ),
        (
            boxed(b"jp2h", &header(3, &open_boxed(b"colr", &held))),
            boxed(b"jp2h", &header(3, &new)),
        ),
        (
            boxed(b"jp2h", &header(3, &two(boxed(b"colr", &held)))),
            boxed(b"jp2h", &header(3, &two(new.clone()))),
        ),
        (
            boxed(b"jp2h", &header(3, &boxed(b"colr", &held).repeat(2))),
            boxed(b"jp2h", &header(3, &new.repeat(2))),
        ),
        (
            boxed(b"jp2h", &header(3, &boxed(b"colr", &colr(3, &held[3..])))),
            boxed(b"jp2h", &header(3, &new)),
        ),
    ] {
        let (out, stats) = without_term(&image(&before), true);
        assert_eq!((stats.streams, stats.unchecked), (1, 0));
        assert!(contains(&out, &image(&after)));
        assert!(report(&out, &[TERM]).clean);
    }
    let start = boxed(b"jP  ", b"\r\n\x87\n");
    let code = boxed(b"jp2c", &[&codestream(0)[..], b"\xFF\xD9"].concat());
    let open = |color: Vec<u8>| {
        let header = [header(3, &color), code.clone()].concat();
        [start.clone(), open_boxed(b"jp2h", &header)].concat()
    };
    let (out, stats) = without_term(&open(boxed(b"colr", &held)), true);
    assert_eq!(stats.unchecked, 0);
    assert!(contains(&out, &open(new)));
}

#[test]
fn a_profile_with_no_enumerated_color_space_loses_only_its_texts() {
    for (space, components) in [(b"CMYK", 4), (b"Lab ", 3), (b"RGB ", 1)] {
        let color = |text: &str| boxed(b"colr", &colr(2, &profile(space, text)));
        let before = image(&boxed(b"jp2h", &header(components, &color(TERM))));
        let (out, stats) = without_term(&before, true);
        assert_eq!((stats.streams, stats.unchecked), (1, 0));
        assert!(report(&out, &[TERM]).clean);
        assert!(!remaining(&out, &[TERM]).holds_target);
        let table = [&b"mft1\0\0\0\0"[..], &[7; 24]].concat();
        let start = before.windows(4).position(|part| part == b"jP  ").unwrap();
        let place = |data: &[u8]| {
            let mut parts = data.windows(table.len());
            parts.position(|part| part == table).unwrap()
        };
        let moved = place(&out) - (place(&before) - start);
        let found = &out[moved - 4..][..before.len()];
        let tags = place(&before) + table.len();
        let code = before.len() - codestream(0).len() - 10;
        assert_eq!(found[code..], before[code..]);
        let id = before.windows(16).position(|part| part == [9; 16]).unwrap();
        assert_eq!(found[..id], before[..id]);
        assert_eq!(found[id + 16..tags], before[id + 16..tags]);
        for text in [
            &[b"text", &[0; TERM.len() + 5][..]].concat(),
            &[b"desc", &[0; TERM.len() + 87][..]].concat(),
            &[&b"mluc\0\0\0\0\0\0\0\0\0\0\0\x0C"[..], &[0; 12]].concat(),
        ] {
            assert!(contains(&found[tags..code], text));
        }
    }
}

#[test]
fn a_term_in_a_box_that_nothing_can_replace_stays_and_is_counted() {
    let text = TERM.as_bytes();
    let good = profile(b"RGB ", TERM);
    let mut wrong_tag = profile(b"CMYK", TERM);
    wrong_tag[132 + 12 + 8..][..4].fill(0xFF);
    let mut many_tags = profile(b"CMYK", TERM);
    many_tags[128..132].copy_from_slice(&number(1 << 20));
    let mut in_table = profile(b"CMYK", "Copyright");
    in_table.extend(text);
    let of = |components, color: &[u8]| image(&boxed(b"jp2h", &header(components, color)));
    let resolution = boxed(b"res ", &boxed(b"colr", &colr(2, &good)));
    for (place, data) in [
        (
            "an enumerated color",
            of(3, &boxed(b"colr", &[SRGB, text].concat())),
        ),
        ("a vendor color", of(3, &boxed(b"colr", &colr(4, &good)))),
        (
            "a profile with no header",
            of(3, &boxed(b"colr", &colr(2, text))),
        ),
        (
            "a tag with a wrong length",
            of(4, &boxed(b"colr", &colr(2, &wrong_tag))),
        ),
        (
            "too many tags",
            of(4, &boxed(b"colr", &colr(2, &many_tags))),
        ),
        ("a table", of(4, &boxed(b"colr", &colr(2, &in_table)))),
        ("a color outside the header", of(3, &resolution)),
        ("a palette", of(1, &boxed(b"pclr", text))),
        ("a size", image(&boxed(b"jp2h", &boxed(b"ihdr", text)))),
    ] {
        for image_metadata in [false, true] {
            let (out, stats) = without_term(&data, image_metadata);
            assert_eq!((stats.streams, stats.unchecked), (0, 1), "{place}");
            assert!(contains(&out, &data), "{place}");
            assert!(remaining(&out, &[TERM]).holds_target, "{place}");
        }
    }
    let start = boxed(b"jP  ", b"\r\n\x87\n");
    let code = boxed(b"jp2c", &[&codestream(0)[..], b"\xFF\xD9"].concat());
    let color = open_boxed(b"colr", &[colr(2, &good), code].concat());
    let swallowed = [start, open_boxed(b"jp2h", &header(3, &color))].concat();
    let (out, stats) = without_term(&swallowed, true);
    assert_eq!(stats.unchecked, 1, "a profile that holds the samples");
    assert!(contains(&out, &swallowed));
}

#[test]
fn each_name_of_a_color_profile_is_one_text_of_the_file() {
    let names = [
        "Copyright",
        "mail alice@secret.example",
        "sRGB\0",
        "Copyright",
    ];
    let wide = names.map(|name| {
        let units = name.encode_utf16().flat_map(u16::to_be_bytes);
        units.collect::<Vec<u8>>()
    });
    let mut records = Vec::new();
    let mut start = 16 + 12 * names.len();
    for name in &wide {
        records.extend([b"enUS", &number(name.len())[..], &number(start)].concat());
        start += name.len();
    }
    let tag = [
        &b"mluc\0\0\0\0"[..],
        &number(names.len()),
        &number(12),
        &records,
        &wide.concat(),
    ]
    .concat();
    let mut data = profile(b"RGB ", "ASCII name");
    let end = data.len();
    data.extend(&tag);
    // The two last tags name the same data.
    for index in [2, 3] {
        let entry = [&b"dmdd"[..], &number(end), &number(tag.len())].concat();
        data[132 + 12 * index..][..12].copy_from_slice(&entry);
    }
    let color = boxed(b"colr", &colr(2, &data));
    for file in [
        with_jpeg_2000(&image(&boxed(b"jp2h", &header(3, &color)))),
        with_stream("/Own 9 0 R", "/N 3", &data),
    ] {
        let texts = shown_texts(&file);
        let count = |name: &str| texts.iter().filter(|text| *text == name).count();
        assert_eq!(
            names.map(|name| count(name.trim_end_matches('\0'))),
            [2, 1, 1, 2]
        );
        let mails = texts.iter().filter(|text| text.contains("alice@"));
        assert_eq!(mails.count(), 1, "{texts:?}");
    }
}
