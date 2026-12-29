//! Byte-for-byte cross-checks comparing `weavon-folio` frames against the Python reference prototype.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;

use weavon_folio::{
    COLS, COMPACT_COLS, Canvas, ColorDepth, Director, Folio, MoveId, SmallFace, Theme,
    draw_small_face,
};

type TestResult = Result<(), Box<dyn Error>>;

const PY_REF_ENV: &str = "WEAVON_FOLIO_PY_REF_DIR";

fn ref_tools_dir() -> Result<PathBuf, Box<dyn Error>> {
    let raw = std::env::var(PY_REF_ENV).map_err(|_| {
        format!(
            "{PY_REF_ENV} is not set; set it to the Python reference prototype directory before running ignored parity tests"
        )
    })?;
    let path = PathBuf::from(&raw);
    if !path.is_dir() {
        return Err(format!("{PY_REF_ENV} does not point to an existing directory: {raw}").into());
    }
    Ok(path)
}

fn run_python(ref_tools: &Path, script: &str) -> Result<String, Box<dyn Error>> {
    let output = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .arg(ref_tools)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "python3 failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[test]
#[ignore = "requires WEAVON_FOLIO_PY_REF_DIR pointing to the Python reference prototype"]
fn small_faces_match_python_reference_byte_for_byte() -> TestResult {
    let ref_tools = ref_tools_dir()?;
    let py_script = r#"
import sys
sys.path.insert(0, sys.argv[1])
from canvas import Canvas
from faces import FACES, face

for depth in (24, 256, 16):
    for name, steps in FACES.items():
        t = 0.0
        for sec, *_ in steps:
            c = Canvas(5, 1)
            face(c, 0, 0, name, t + 0.01)
            print(f"{depth}|{name}|{t:.4f}|{c.lines(depth)[0]}")
            t += sec
"#;
    let expected = run_python(&ref_tools, py_script)?;

    let mut actual = String::new();
    for (depth_num, depth) in [
        (24, ColorDepth::TrueColor),
        (256, ColorDepth::Color256),
        (16, ColorDepth::Color16),
    ] {
        for face in SmallFace::ALL {
            let mut t = 0.0_f64;
            let times: &[f64] = match face {
                SmallFace::Wait => &[1.6, 0.12, 0.7, 0.12],
                SmallFace::Work => &[0.5, 0.3, 0.4, 0.3],
                SmallFace::Done => &[0.18, 2.4, 0.6, 1.2],
                SmallFace::Warn => &[1.8, 0.12, 1.0],
                SmallFace::Fail => &[0.4, 2.4, 0.16],
                SmallFace::Wow => &[0.9, 0.12],
                SmallFace::Sleep => &[1.3, 1.3],
            };
            for &sec in times {
                let mut c = Canvas::new(5, 1);
                draw_small_face(&mut c, 0, 0, face, t + 0.01)?;
                actual.push_str(&format!(
                    "{depth_num}|{}|{t:.4}|{}\n",
                    face.name(),
                    c.lines(depth)[0]
                ));
                t += sec;
            }
        }
    }

    assert_eq!(actual, expected, "small face ANSI mismatch against Python");
    Ok(())
}

#[test]
#[ignore = "requires WEAVON_FOLIO_PY_REF_DIR pointing to the Python reference prototype"]
fn representative_moves_and_active_blinks_match_python_byte_for_byte() -> TestResult {
    let ref_tools = ref_tools_dir()?;
    let picks: [(&str, f64); 32] = [
        ("hello", 0.3),
        ("hello", 0.7),
        ("build", 0.3),
        ("build", 0.9),
        ("success", 0.4),
        ("success", 0.7),
        ("party", 0.55),
        ("warning", 0.45),
        ("error", 0.1),
        ("error", 0.5),
        ("error", 0.95),
        ("again", 0.4),
        ("again", 0.75),
        ("relief", 0.8),
        ("sleep", 0.7),
        ("purl", 0.4),
        ("purl", 0.65),
        ("chase", 0.3),
        ("hide", 0.5),
        ("tilt", 0.2),
        ("yawn", 0.4),
        ("shy", 0.3),
        ("love", 0.5),
        ("pull", 0.1),
        ("startle", 0.2),
        ("boop", 0.25),
        ("poke_eye", 0.3),
        ("guard", 0.5),
        ("tickle", 0.3),
        ("high_ten", 0.5),
        ("drop", 0.25),
        ("fold_ears", 0.3),
    ];

    let py_script = r#"
import sys
sys.path.insert(0, sys.argv[1])
from director import Director
from folio import Folio

PICKS = [
    ("hello", .3), ("hello", .7), ("build", .3), ("build", .9), ("success", .4), ("success", .7), ("party", .55),
    ("warning", .45), ("error", .1), ("error", .5), ("error", .95), ("again", .4), ("again", .75), ("relief", .8),
    ("sleep", .7), ("purl", .4), ("purl", .65), ("chase", .3), ("hide", .5), ("tilt", .2), ("yawn", .4),
    ("shy", .3), ("love", .5), ("pull", .1),
    ("startle", .2), ("boop", .25), ("poke_eye", .3), ("guard", .5), ("tickle", .3), ("high_ten", .5),
    ("drop", .25), ("fold_ears", .3),
]

out = []
for cols in (46, 32):
    for theme in ("dark", "light"):
        for name, share in PICKS:
            d = Director(Folio(cols))
            d.next_blink = 1e9
            d.start(name)
            frames = []
            while d.step():
                frames.append(d.f.frame(theme).ansi())
            idx = int(share * (len(frames) - 1))
            out.append(f"===PICK|{cols}|{theme}|{name}|{len(frames)}|{idx}===\n" + frames[idx])

for name in ("blink", "blink_twice", "tilt", "look_around"):
    d = Director(Folio(46))
    d.start(name)
    frames = []
    while d.step():
        frames.append(d.f.frame("dark").ansi())
    out.append(f"===BLINK|{name}|{len(frames)}===\n" + "".join(frames))

sys.stdout.write("".join(out))
"#;
    let expected = run_python(&ref_tools, py_script)?;

    let mut actual = String::new();
    for cols in [COLS, COMPACT_COLS] {
        for (theme_name, theme) in [("dark", Theme::Dark), ("light", Theme::Light)] {
            for (name, share) in picks {
                let id = MoveId::from_name(name).ok_or("unknown move name")?;
                let mut d = Director::new(Folio::new(cols), 7, Default::default());
                d.set_next_blink(1e9);
                d.start(id);
                let mut frames = Vec::new();
                while d.step(false) {
                    frames.push(d.folio.frame(theme)?.ansi());
                }
                let idx = (share * (frames.len() - 1) as f64) as usize;
                actual.push_str(&format!(
                    "===PICK|{cols}|{theme_name}|{name}|{}|{idx}===\n{}",
                    frames.len(),
                    frames[idx]
                ));
            }
        }
    }

    for name in ["blink", "blink_twice", "tilt", "look_around"] {
        let id = MoveId::from_name(name).ok_or("unknown move name")?;
        let mut d = Director::new(Folio::new(COLS), 7, Default::default());
        d.start(id);
        let mut frames = Vec::new();
        while d.step(false) {
            frames.push(d.folio.frame(Theme::Dark)?.ansi());
        }
        actual.push_str(&format!(
            "===BLINK|{name}|{}===\n{}",
            frames.len(),
            frames.concat()
        ));
    }

    assert_eq!(
        actual, expected,
        "representative frames or active-blink stream mismatched Python reference"
    );
    Ok(())
}

#[test]
#[ignore = "requires WEAVON_FOLIO_PY_REF_DIR pointing to the Python reference prototype"]
fn all_63_moves_full_stream_matches_python_reference() -> TestResult {
    let ref_tools = ref_tools_dir()?;
    let py_script = r#"
import sys
sys.path.insert(0, sys.argv[1])
from director import Director
from folio import Folio
from moves import MOVES

def fnv1a_64(data: bytes) -> int:
    h = 0xcbf29ce484222325
    mask = 0xffffffffffffffff
    for b in data:
        h = ((h ^ b) * 0x0100000001b3) & mask
    return h

for cols in (46, 32):
    for theme in ("dark", "light"):
        for name in MOVES:
            d = Director(Folio(cols))
            d.next_blink = 1e9
            d.start(name)
            chunks = []
            while d.step():
                chunks.append(d.f.frame(theme).ansi().encode())
            digest = fnv1a_64(b"".join(chunks))
            print(f"{cols}|{theme}|{name}|{len(chunks)}|{digest:016x}")
"#;
    let py_out = run_python(&ref_tools, py_script)?;
    let mut verified_moves = 0usize;
    let mut verified_frames = 0usize;

    for line in py_out.lines() {
        let parts: Vec<&str> = line.split('|').collect();
        let cols: usize = parts[0].parse()?;
        let theme_name = parts[1];
        let name = parts[2];
        let py_count: usize = parts[3].parse()?;
        let py_hash = parts[4];
        let theme = if theme_name == "dark" {
            Theme::Dark
        } else {
            Theme::Light
        };
        let id = MoveId::from_name(name).ok_or("known move")?;

        let mut d = Director::new(Folio::new(cols), 7, Default::default());
        d.set_next_blink(1e9);
        d.start(id);
        let mut concat = Vec::new();
        let mut count = 0usize;
        while d.step(false) {
            concat.extend_from_slice(d.folio.frame(theme)?.ansi().as_bytes());
            count += 1;
        }
        assert_eq!(
            count, py_count,
            "frame count mismatch on {cols}/{theme_name}/{name}"
        );
        let rs_hash = format!("{:016x}", fnv1a_64(&concat));
        assert_eq!(
            rs_hash, py_hash,
            "byte-stream mismatch across all {py_count} frames of {cols}/{theme_name}/{name}"
        );
        verified_moves += 1;
        verified_frames += count;
    }
    assert_eq!(verified_moves, 63 * 4);
    assert!(verified_frames > 40_000);
    Ok(())
}
