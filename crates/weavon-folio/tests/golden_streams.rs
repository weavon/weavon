//! Self-contained deterministic golden hash tests for `weavon-folio`.

use std::collections::BTreeSet;
use std::error::Error;

use weavon_folio::{
    COLS, COMPACT_COLS, ColorDepth, Director, Folio, MoveGroup, MoveId, SmallFace, Theme,
    render_small_face_line, set_ending,
};

type TestResult = Result<(), Box<dyn Error>>;

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn is_braille(ch: char) -> bool {
    ('\u{2800}'..='\u{28FF}').contains(&ch)
}

fn small_face_steps(face: SmallFace) -> &'static [f64] {
    match face {
        SmallFace::Wait => &[1.6, 0.12, 0.7, 0.12],
        SmallFace::Work => &[0.5, 0.3, 0.4, 0.3],
        SmallFace::Done => &[0.18, 2.4, 0.6, 1.2],
        SmallFace::Warn => &[1.8, 0.12, 1.0],
        SmallFace::Fail => &[0.4, 2.4, 0.16],
        SmallFace::Wow => &[0.9, 0.12],
        SmallFace::Sleep => &[1.3, 1.3],
    }
}

fn assert_depth_sgr(rendered: &str, depth: ColorDepth) {
    match depth {
        ColorDepth::TrueColor => {
            assert!(
                rendered.contains("38;2;") && rendered.contains("48;2;"),
                "TrueColor output missing 24-bit SGR codes"
            );
        }
        ColorDepth::Color256 => {
            assert!(
                rendered.contains("38;5;") && rendered.contains("48;5;"),
                "Color256 output missing 256-colour SGR codes"
            );
            assert!(
                !rendered.contains("38;2;") && !rendered.contains("48;2;"),
                "Color256 output leaked 24-bit SGR codes"
            );
        }
        ColorDepth::Color16 => {
            assert!(
                !rendered.contains("38;2;")
                    && !rendered.contains("48;2;")
                    && !rendered.contains("38;5;")
                    && !rendered.contains("48;5;"),
                "Color16 output leaked extended SGR codes"
            );
            assert!(
                rendered.contains("\x1b[0;"),
                "Color16 output missing ANSI SGR reset/style sequence"
            );
        }
    }
}

fn hash_standalone_small_face(face: SmallFace, depth: ColorDepth) -> u64 {
    let mut stream = Vec::new();
    let mut t = 0.0_f64;
    for &sec in small_face_steps(face) {
        let line = render_small_face_line(face, t + 0.01, depth);
        assert!(!line.is_empty(), "empty line for {face:?}/{depth:?}");
        assert!(
            line.ends_with("\x1b[0m"),
            "missing SGR reset on {face:?}/{depth:?}"
        );
        assert!(
            !line.chars().any(is_braille),
            "braille character in {face:?}/{depth:?}"
        );
        assert_depth_sgr(&line, depth);
        stream.extend_from_slice(line.as_bytes());
        stream.push(b'\n');
        t += sec;
    }
    fnv1a_64(&stream)
}

fn hash_themed_small_face_frame(
    face: SmallFace,
    theme: Theme,
    depth: ColorDepth,
) -> Result<u64, Box<dyn Error>> {
    let mut stream = Vec::new();
    for sample_time in [0.01_f64, 0.55] {
        let mut folio = Folio::new(COLS);
        set_ending(&mut folio, face, face.name(), "ok", "");
        if let Some(active) = folio.small.as_mut() {
            active.time = sample_time;
        }
        let canvas = folio.frame(theme)?;
        let joined = format!("{}\n", canvas.lines(depth).join("\n"));
        assert!(
            !joined.chars().any(is_braille),
            "braille character in themed small face {face:?}/{theme:?}/{depth:?}"
        );
        assert_depth_sgr(&joined, depth);
        stream.extend_from_slice(joined.as_bytes());
    }
    Ok(fnv1a_64(&stream))
}

fn hash_move_stream(
    id: MoveId,
    cols: usize,
    theme: Theme,
    depth: ColorDepth,
    disable_blink: bool,
) -> Result<(usize, u64), Box<dyn Error>> {
    let mut director = Director::new(Folio::new(cols), 7, Default::default());
    if disable_blink {
        director.set_next_blink(1e9);
    }
    director.start(id);
    let mut stream = Vec::new();
    let mut frames = 0usize;
    while director.step(false) {
        let canvas = director.folio.frame(theme)?;
        let rendered = if depth == ColorDepth::TrueColor {
            canvas.ansi()
        } else {
            let mut out = canvas.lines(depth).join("\n");
            out.push('\n');
            out
        };
        assert!(
            rendered.ends_with('\n'),
            "frame missing trailing newline on {id:?}/{cols}/{theme:?}/{depth:?}"
        );
        assert!(
            !rendered.chars().any(is_braille),
            "braille character in {id:?}/{cols}/{theme:?}/{depth:?}"
        );
        stream.extend_from_slice(rendered.as_bytes());
        frames += 1;
    }
    assert!(frames > 0, "zero frames emitted for {id:?}");
    Ok((frames, fnv1a_64(&stream)))
}

#[test]
fn small_faces_match_pinned_hashes_across_themes_and_depths() -> TestResult {
    let standalone_golden: [(SmallFace, u64, u64, u64); 7] = [
        (
            SmallFace::Wait,
            0x95bde556bc9b2125,
            0xab3abcb0d20ce03d,
            0xba486c06f8a828d5,
        ),
        (
            SmallFace::Work,
            0xd05cd2c8c13b00a9,
            0xd4c9219c70707009,
            0x6f055d2b98cdf961,
        ),
        (
            SmallFace::Done,
            0x3661368c3eacab32,
            0x041ab3f079a642be,
            0xbd8934acac117c98,
        ),
        (
            SmallFace::Warn,
            0xe184622dd0190888,
            0x2c0a887e030fd23a,
            0x6192f94ac3d5908d,
        ),
        (
            SmallFace::Fail,
            0x5a36eff80ee487cc,
            0x8035a4f6e4f3cb46,
            0xf3a1ab132732069b,
        ),
        (
            SmallFace::Wow,
            0x5d5e80e7849e362d,
            0x50497cea40b79a89,
            0x5a3ffc3d8e411505,
        ),
        (
            SmallFace::Sleep,
            0xf3cbbd6f003e0636,
            0x132f9db038b6d076,
            0xfdc5102ddc984350,
        ),
    ];

    assert_eq!(standalone_golden.len(), SmallFace::ALL.len());
    for (idx, &(face, exp_24, exp_256, exp_16)) in standalone_golden.iter().enumerate() {
        assert_eq!(face, SmallFace::ALL[idx]);
        let h24 = hash_standalone_small_face(face, ColorDepth::TrueColor);
        let h256 = hash_standalone_small_face(face, ColorDepth::Color256);
        let h16 = hash_standalone_small_face(face, ColorDepth::Color16);
        assert_eq!(h24, exp_24, "standalone TrueColor mismatch for {face:?}");
        assert_eq!(h256, exp_256, "standalone Color256 mismatch for {face:?}");
        assert_eq!(h16, exp_16, "standalone Color16 mismatch for {face:?}");
        assert_ne!(h24, h256, "TrueColor and Color256 collided for {face:?}");
        assert_ne!(h256, h16, "Color256 and Color16 collided for {face:?}");
        assert_ne!(h24, h16, "TrueColor and Color16 collided for {face:?}");
    }

    let themed_golden: [(SmallFace, Theme, u64, u64, u64); 14] = [
        (
            SmallFace::Wait,
            Theme::Dark,
            0x9238577cc32aba45,
            0x37d90b4acaa9ec39,
            0x0f22b3ed71948241,
        ),
        (
            SmallFace::Wait,
            Theme::Light,
            0x7b136e23bb70bf5d,
            0x9679f840df89a6c5,
            0x196c0172cbe333a5,
        ),
        (
            SmallFace::Work,
            Theme::Dark,
            0x9aaae21a9230c048,
            0xd9fc266e7d1242c8,
            0xbe7a876880a3a18c,
        ),
        (
            SmallFace::Work,
            Theme::Light,
            0xb825958073acb9f0,
            0x9bcd907bb711f5e8,
            0x04d33ef8cfea142c,
        ),
        (
            SmallFace::Done,
            Theme::Dark,
            0x1dcce0141bccce04,
            0x47858caaaed53e44,
            0xe52fc6e531b65188,
        ),
        (
            SmallFace::Done,
            Theme::Light,
            0x4654663c1751c0ec,
            0x1b605ad0a2e1310c,
            0xac3496d31548dc48,
        ),
        (
            SmallFace::Warn,
            Theme::Dark,
            0xf7306cf351972419,
            0x56cccf15c8371059,
            0x76f221b0d226c5e5,
        ),
        (
            SmallFace::Warn,
            Theme::Light,
            0xdb64e0486e14b8c9,
            0x478e9a14c292b871,
            0x57505ecfee69e771,
        ),
        (
            SmallFace::Fail,
            Theme::Dark,
            0xaeee1b842eb656ca,
            0x75d04e517c654c8e,
            0xe8606a0d28598690,
        ),
        (
            SmallFace::Fail,
            Theme::Light,
            0xb2cb1ebbcad23528,
            0x2aeaf387dd183268,
            0xa57b8a39e0ca0bdc,
        ),
        (
            SmallFace::Wow,
            Theme::Dark,
            0xe51d4b08b91baa17,
            0x22b1dddfcb5b4277,
            0x5aefcda8457cd525,
        ),
        (
            SmallFace::Wow,
            Theme::Light,
            0xcc0d884168cdc245,
            0x09c2255e34b7a44d,
            0x8c4cf55c596c01e9,
        ),
        (
            SmallFace::Sleep,
            Theme::Dark,
            0xeaff05aea034de75,
            0x0b93ff9be2f50b5d,
            0x7408ffc51c162f41,
        ),
        (
            SmallFace::Sleep,
            Theme::Light,
            0x78ae67a90ee0a75d,
            0x6c94bfce1b666a19,
            0xff88894d600fedd9,
        ),
    ];

    for pair in themed_golden.as_chunks::<2>().0 {
        let (face_d, theme_d, d24, d256, d16) = pair[0];
        let (face_l, theme_l, l24, l256, l16) = pair[1];
        assert_eq!(face_d, face_l);
        assert_eq!(theme_d, Theme::Dark);
        assert_eq!(theme_l, Theme::Light);

        let actual_d24 = hash_themed_small_face_frame(face_d, Theme::Dark, ColorDepth::TrueColor)?;
        let actual_d256 = hash_themed_small_face_frame(face_d, Theme::Dark, ColorDepth::Color256)?;
        let actual_d16 = hash_themed_small_face_frame(face_d, Theme::Dark, ColorDepth::Color16)?;
        assert_eq!(actual_d24, d24, "Dark TrueColor mismatch for {face_d:?}");
        assert_eq!(actual_d256, d256, "Dark Color256 mismatch for {face_d:?}");
        assert_eq!(actual_d16, d16, "Dark Color16 mismatch for {face_d:?}");

        let actual_l24 = hash_themed_small_face_frame(face_l, Theme::Light, ColorDepth::TrueColor)?;
        let actual_l256 = hash_themed_small_face_frame(face_l, Theme::Light, ColorDepth::Color256)?;
        let actual_l16 = hash_themed_small_face_frame(face_l, Theme::Light, ColorDepth::Color16)?;
        assert_eq!(actual_l24, l24, "Light TrueColor mismatch for {face_l:?}");
        assert_eq!(actual_l256, l256, "Light Color256 mismatch for {face_l:?}");
        assert_eq!(actual_l16, l16, "Light Color16 mismatch for {face_l:?}");

        assert_ne!(
            actual_d24, actual_l24,
            "Dark and Light matched for {face_d:?}"
        );
        assert_ne!(
            actual_d256, actual_l256,
            "Dark and Light matched (256) for {face_d:?}"
        );
        assert_ne!(
            actual_d16, actual_l16,
            "Dark and Light matched (16) for {face_d:?}"
        );
    }

    Ok(())
}

#[test]
fn representative_move_streams_match_pinned_hashes() -> TestResult {
    let golden_moves: [(MoveId, usize, Theme, usize, u64); 56] = [
        (MoveId::Blink, COLS, Theme::Dark, 42, 0x5b12b0c5057ac6c6),
        (MoveId::Blink, COLS, Theme::Light, 42, 0x723ab2ecb32b40ec),
        (
            MoveId::Blink,
            COMPACT_COLS,
            Theme::Dark,
            42,
            0x24f2ab124e47efb6,
        ),
        (
            MoveId::Blink,
            COMPACT_COLS,
            Theme::Light,
            42,
            0xf9a8aad468c9b05c,
        ),
        (
            MoveId::LookAround,
            COLS,
            Theme::Dark,
            171,
            0x1fda7c639308a78b,
        ),
        (
            MoveId::LookAround,
            COLS,
            Theme::Light,
            171,
            0xf3b2cac63b1c1493,
        ),
        (
            MoveId::LookAround,
            COMPACT_COLS,
            Theme::Dark,
            171,
            0x614f9a7ee8c6641b,
        ),
        (
            MoveId::LookAround,
            COMPACT_COLS,
            Theme::Light,
            171,
            0x4e461037a519baf3,
        ),
        (MoveId::Tilt, COLS, Theme::Dark, 162, 0xe0ff880241a4305a),
        (MoveId::Tilt, COLS, Theme::Light, 162, 0x879202c119455901),
        (
            MoveId::Tilt,
            COMPACT_COLS,
            Theme::Dark,
            162,
            0x6bbd14bae03f7f02,
        ),
        (
            MoveId::Tilt,
            COMPACT_COLS,
            Theme::Light,
            162,
            0xa2b122753baf3761,
        ),
        (MoveId::Hide, COLS, Theme::Dark, 324, 0xc73720d6947af404),
        (MoveId::Hide, COLS, Theme::Light, 324, 0x207b31fc093a3f16),
        (
            MoveId::Hide,
            COMPACT_COLS,
            Theme::Dark,
            324,
            0xe0f83336eb988910,
        ),
        (
            MoveId::Hide,
            COMPACT_COLS,
            Theme::Light,
            324,
            0x592fcb8c0d0c595c,
        ),
        (MoveId::Purl, COLS, Theme::Dark, 314, 0x79cde27b906b125d),
        (MoveId::Purl, COLS, Theme::Light, 314, 0x6062559d3fde6deb),
        (
            MoveId::Purl,
            COMPACT_COLS,
            Theme::Dark,
            314,
            0x2c7fc576de1311f7,
        ),
        (
            MoveId::Purl,
            COMPACT_COLS,
            Theme::Light,
            314,
            0x01ac0d530580845d,
        ),
        (MoveId::Slide, COLS, Theme::Dark, 189, 0xbff0cb256af0a12b),
        (MoveId::Slide, COLS, Theme::Light, 189, 0x54e96b9cb4da4355),
        (
            MoveId::Slide,
            COMPACT_COLS,
            Theme::Dark,
            189,
            0x903fc61b198cf21d,
        ),
        (
            MoveId::Slide,
            COMPACT_COLS,
            Theme::Light,
            189,
            0x369e7b74ea8d9bc1,
        ),
        (MoveId::Chase, COLS, Theme::Dark, 256, 0x2dafe273db47e88e),
        (MoveId::Chase, COLS, Theme::Light, 256, 0xd546ffe6e661556e),
        (
            MoveId::Chase,
            COMPACT_COLS,
            Theme::Dark,
            256,
            0x0a9fdea42d0a1050,
        ),
        (
            MoveId::Chase,
            COMPACT_COLS,
            Theme::Light,
            256,
            0xd48bedf5e4b76396,
        ),
        (MoveId::Hello, COLS, Theme::Dark, 163, 0x2b3222d5d796f580),
        (MoveId::Hello, COLS, Theme::Light, 163, 0xf03e501896544393),
        (
            MoveId::Hello,
            COMPACT_COLS,
            Theme::Dark,
            163,
            0x8925cdc77943b730,
        ),
        (
            MoveId::Hello,
            COMPACT_COLS,
            Theme::Light,
            163,
            0x38bdb1c5fb80bf9b,
        ),
        (MoveId::Success, COLS, Theme::Dark, 226, 0xe360735cb350f8fa),
        (MoveId::Success, COLS, Theme::Light, 226, 0x25bcaa4e29d0333a),
        (
            MoveId::Success,
            COMPACT_COLS,
            Theme::Dark,
            226,
            0x7bcd75179e186d72,
        ),
        (
            MoveId::Success,
            COMPACT_COLS,
            Theme::Light,
            226,
            0xd092353e75dbd1c2,
        ),
        (MoveId::Error, COLS, Theme::Dark, 255, 0xdd1284ffe583c68c),
        (MoveId::Error, COLS, Theme::Light, 255, 0x3a010feefe694013),
        (
            MoveId::Error,
            COMPACT_COLS,
            Theme::Dark,
            255,
            0xddabf34854660d88,
        ),
        (
            MoveId::Error,
            COMPACT_COLS,
            Theme::Light,
            255,
            0x69df6d4babebde5b,
        ),
        (MoveId::Sleep, COLS, Theme::Dark, 621, 0x484c6a423a78ae36),
        (MoveId::Sleep, COLS, Theme::Light, 621, 0xcc2a03def377cdd1),
        (
            MoveId::Sleep,
            COMPACT_COLS,
            Theme::Dark,
            621,
            0xcaffd57d6aa0059e,
        ),
        (
            MoveId::Sleep,
            COMPACT_COLS,
            Theme::Light,
            621,
            0x02e395e3f3bc4359,
        ),
        (MoveId::Startle, COLS, Theme::Dark, 162, 0xc08845d1e292808b),
        (MoveId::Startle, COLS, Theme::Light, 162, 0x14113a36be5904ee),
        (
            MoveId::Startle,
            COMPACT_COLS,
            Theme::Dark,
            162,
            0x5345b0b268adc9b3,
        ),
        (
            MoveId::Startle,
            COMPACT_COLS,
            Theme::Light,
            162,
            0x6ca207609f917da6,
        ),
        (MoveId::Pop, COLS, Theme::Dark, 84, 0xc51182188efdc073),
        (MoveId::Pop, COLS, Theme::Light, 84, 0x3cb9e84a6d142e5d),
        (
            MoveId::Pop,
            COMPACT_COLS,
            Theme::Dark,
            84,
            0x443c521cdbfcea7b,
        ),
        (
            MoveId::Pop,
            COMPACT_COLS,
            Theme::Light,
            84,
            0x182138a0e2e6bcbd,
        ),
        (MoveId::Drop, COLS, Theme::Dark, 84, 0x5322fd5fae72d8b1),
        (MoveId::Drop, COLS, Theme::Light, 84, 0x28b17ddf7eaea7da),
        (
            MoveId::Drop,
            COMPACT_COLS,
            Theme::Dark,
            84,
            0x2e7ff15f2fce1ac1,
        ),
        (
            MoveId::Drop,
            COMPACT_COLS,
            Theme::Light,
            84,
            0x3cbc6258a3e7c432,
        ),
    ];

    let mut covered_groups = BTreeSet::new();
    for group in golden_moves.as_chunks::<4>().0 {
        let mut hashes = BTreeSet::new();
        let expected_frames = group[0].3;
        for &(id, cols, theme, exp_frames, exp_hash) in group {
            covered_groups.insert(id.group().as_str());
            assert_eq!(exp_frames, expected_frames);
            let (frames, hash) = hash_move_stream(id, cols, theme, ColorDepth::TrueColor, true)?;
            assert_eq!(
                frames, exp_frames,
                "frame count mismatch on {id:?}/{cols}/{theme:?}"
            );
            assert_eq!(
                hash, exp_hash,
                "stream hash mismatch on {id:?}/{cols}/{theme:?}"
            );
            hashes.insert(hash);
        }
        assert_eq!(
            hashes.len(),
            4,
            "expected distinct hashes across widths and themes for {:?}",
            group[0].0
        );
    }

    for required in [
        MoveGroup::Alone,
        MoveGroup::WithTheThread,
        MoveGroup::AtWork,
        MoveGroup::HowItEnds,
        MoveGroup::WithYou,
    ] {
        assert!(
            covered_groups.contains(required.as_str()),
            "missing MoveGroup::{required:?} in golden move coverage"
        );
    }

    Ok(())
}

#[test]
fn depth_downgrade_and_active_blink_streams_match_pinned_hashes() -> TestResult {
    let depth_golden: [(MoveId, usize, Theme, ColorDepth, usize, u64); 12] = [
        (
            MoveId::Purl,
            COLS,
            Theme::Dark,
            ColorDepth::Color256,
            314,
            0xe8f135c439d399c5,
        ),
        (
            MoveId::Purl,
            COLS,
            Theme::Dark,
            ColorDepth::Color16,
            314,
            0xef12e69a70e7f44c,
        ),
        (
            MoveId::Purl,
            COLS,
            Theme::Light,
            ColorDepth::Color256,
            314,
            0x95b61f38f222849d,
        ),
        (
            MoveId::Purl,
            COLS,
            Theme::Light,
            ColorDepth::Color16,
            314,
            0x0728b346f8fb9dc8,
        ),
        (
            MoveId::Sleep,
            COLS,
            Theme::Dark,
            ColorDepth::Color256,
            621,
            0xb8f00f235eb084d4,
        ),
        (
            MoveId::Sleep,
            COLS,
            Theme::Dark,
            ColorDepth::Color16,
            621,
            0xc9b29e87d7f36134,
        ),
        (
            MoveId::Sleep,
            COLS,
            Theme::Light,
            ColorDepth::Color256,
            621,
            0xf8bcec4d8b22217b,
        ),
        (
            MoveId::Sleep,
            COLS,
            Theme::Light,
            ColorDepth::Color16,
            621,
            0xd240d22519218cee,
        ),
        (
            MoveId::Startle,
            COLS,
            Theme::Dark,
            ColorDepth::Color256,
            162,
            0x7cae11e8fd47481f,
        ),
        (
            MoveId::Startle,
            COLS,
            Theme::Dark,
            ColorDepth::Color16,
            162,
            0x092b2691854298c4,
        ),
        (
            MoveId::Startle,
            COLS,
            Theme::Light,
            ColorDepth::Color256,
            162,
            0xc90124fb549f2676,
        ),
        (
            MoveId::Startle,
            COLS,
            Theme::Light,
            ColorDepth::Color16,
            162,
            0x93d6b3017791f4b5,
        ),
    ];

    for &(id, cols, theme, depth, exp_frames, exp_hash) in &depth_golden {
        let (frames, hash) = hash_move_stream(id, cols, theme, depth, true)?;
        assert_eq!(
            frames, exp_frames,
            "frame count mismatch on {id:?}/{cols}/{theme:?}/{depth:?}"
        );
        assert_eq!(
            hash, exp_hash,
            "stream hash mismatch on {id:?}/{cols}/{theme:?}/{depth:?}"
        );
    }

    let active_blink_golden: [(MoveId, usize, u64); 4] = [
        (MoveId::Blink, 42, 0x5b12b0c5057ac6c6),
        (MoveId::BlinkTwice, 57, 0x7661b749385a8c19),
        (MoveId::Tilt, 162, 0x381415b6f43b84ae),
        (MoveId::LookAround, 171, 0xc1af95add7f84e03),
    ];

    for &(id, exp_frames, exp_hash) in &active_blink_golden {
        let (frames, hash) = hash_move_stream(id, COLS, Theme::Dark, ColorDepth::TrueColor, false)?;
        assert_eq!(
            frames, exp_frames,
            "active-blink frame count mismatch on {id:?}"
        );
        assert_eq!(hash, exp_hash, "active-blink hash mismatch on {id:?}");
    }

    Ok(())
}
