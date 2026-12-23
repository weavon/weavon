//! Compares `shape_harfrust` with the program `hb-shape` of HarfBuzz on the
//! fonts of the system.
//!
//! The variable `WEAVON_HB_SHAPE` names the program. Without it, the test
//! looks for the program of Homebrew, and it compares nothing when the program
//! is not there.
#![cfg(feature = "shaper-harfrust")]
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

mod common;

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ttf_parser::Tag;
use weavon_font::{
    Direction, FaceData, FontFeature, FontLimits, FontStack, ShapeOptions, VariationSetting,
    is_cluster_visible, shape_harfrust,
};

struct Sample {
    script: &'static str,
    language: &'static str,
    features: &'static [(&'static str, u32)],
    variations: &'static [(&'static str, f64)],
    text: &'static str,
}

const fn sample(script: &'static str, language: &'static str, text: &'static str) -> Sample {
    Sample {
        script,
        language,
        features: &[],
        variations: &[],
        text,
    }
}

const fn with_features(features: &'static [(&'static str, u32)], sample: Sample) -> Sample {
    Sample { features, ..sample }
}

const fn with_variations(variations: &'static [(&'static str, f64)], sample: Sample) -> Sample {
    Sample {
        variations,
        ..sample
    }
}

const LATIN: &str = "office affine fjord AVATAR To. Wo, Yes 1234";

const SAMPLES: &[Sample] = &[
    sample("Latn", "en", LATIN),
    sample("Latn", "vi", "Tiếng Việt e\u{301} o\u{302}\u{323} q\u{307}"),
    sample("Latn", "tr", "ISTANBUL fi fı şehir"),
    with_features(
        &[("smcp", 1), ("onum", 1)],
        sample("Latn", "en", "Small Caps 0123456789 office"),
    ),
    with_features(&[("liga", 0)], sample("Latn", "en", LATIN)),
    with_features(&[("kern", 0)], sample("Latn", "en", LATIN)),
    with_features(
        &[("frac", 1), ("dlig", 1)],
        sample("Latn", "en", "1/2 3/4 act star Thirsty"),
    ),
    with_variations(&[("wght", 650.0)], sample("Latn", "en", LATIN)),
    with_variations(
        &[("wght", 350.0), ("wdth", 87.5)],
        sample("Latn", "en", LATIN),
    ),
    with_variations(&[("opsz", 31.0)], sample("Latn", "en", LATIN)),
    sample("Grek", "el", "Ελληνικά ἀρχὴ ᾧ άέή"),
    sample("Cyrl", "ru", "Съешь ещё этих мягких булок ы\u{301}"),
    sample("Cyrl", "sr", "Његош и ђурђевак"),
    sample("Arab", "ar", "السلام عليكم ورحمة الله لا إله"),
    sample("Arab", "ar", "بِسْمِ اللَّهِ الرَّحْمَٰنِ الرَّحِيمِ"),
    sample("Arab", "fa", "می\u{200c}خواهم کتاب\u{200c}ها را بخوانم"),
    sample("Arab", "ur", "یہ ایک نمونہ ہے گھر کے پیچھے"),
    with_variations(&[("wght", 650.0)], sample("Arab", "ar", "السَّلَامُ عَلَيْكُم")),
    sample("Hebr", "he", "שלום עולם (בדיקה) 123"),
    sample("Hebr", "he", "בְּרֵאשִׁית בָּרָא אֱלֹהִים"),
    sample("Deva", "hi", "हिन्दी क्षत्रिय ज्ञान श्री र्क्ष कर्त्ता द्ध्य"),
    sample("Deva", "mr", "ऱ्याची किंमत विद्यार्थी"),
    sample("Beng", "bn", "বাংলা ক্ষমতা স্ত্রী র্কো কৌশল"),
    sample("Taml", "ta", "தமிழ் க்ஷ ஸ்ரீ கொ கௌ யானை"),
    sample("Telu", "te", "తెలుగు క్షేత్రం స్త్రీ"),
    sample("Knda", "kn", "ಕನ್ನಡ ಕ್ಷೇತ್ರ ಸ್ತ್ರೀ ರ್ಕೋ"),
    sample("Mlym", "ml", "മലയാളം ക്ഷേത്രം സ്ത്രീ ന്റെ"),
    sample("Gujr", "gu", "ગુજરાતી ક્ષત્રિય શ્રી"),
    sample("Guru", "pa", "ਪੰਜਾਬੀ ਸ੍ਰੀ ਕਿਤਾਬ"),
    sample("Orya", "or", "ଓଡ଼ିଆ କ୍ଷେତ୍ର"),
    sample("Sinh", "si", "සිංහල ක්\u{200d}ෂ ශ්\u{200d}රී"),
    sample("Thai", "th", "ภาษาไทย น้ำ ที่นี่ ปู่ กู้ ญี่ปุ่น"),
    sample("Laoo", "lo", "ພາສາລາວ ນ້ຳ ທີ່ນີ້"),
    sample("Khmr", "km", "ភាសាខ្មែរ ស្ត្រី ក្រុម ខ្ញុំ"),
    sample("Mymr", "my", "မြန်မာဘာသာ ကြောင့် ဦး"),
    sample("Tibt", "bo", "བོད་སྐད་ བརྒྱད"),
    sample("Hani", "zh-Hans", "中文排版，测试。「引号」"),
    with_features(
        &[("halt", 1)],
        sample("Hani", "zh-Hant", "中文，測試。「引」"),
    ),
    sample("Hira", "ja", "ひらがな、です。か\u{3099}"),
    with_features(&[("palt", 1)], sample("Kana", "ja", "カタカナ、テスト。")),
    sample("Hang", "ko", "한국어 조판 \u{1112}\u{1161}\u{11ab}"),
    sample("Armn", "hy", "Հայերեն և"),
    sample("Geor", "ka", "ქართული"),
    sample("Ethi", "am", "አማርኛ"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Glyph {
    glyph: i64,
    cluster: i64,
    distances: [i64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rule {
    Exact,
    /// `harfrust` rounds a half away from zero, and HarfBuzz rounds it up as
    /// the specification says. So the distances of a variable font can
    /// differ by one unit.
    Rounded,
    /// `harfrust` 0.13.3 places the glyphs in another way when the font has
    /// the Apple table `morx` or `kerx`, and when it must place marks on CFF
    /// outlines without a `GPOS` table.
    Glyphs,
}

impl Rule {
    fn of(face: &ttf_parser::RawFace<'_>, sample: &Sample) -> Self {
        let has = |tag: &[u8; 4]| face.table(Tag::from_bytes(tag)).is_some();
        let is_cff = has(b"CFF ") || has(b"CFF2");
        if has(b"morx") || has(b"kerx") || (is_cff && !has(b"GPOS")) {
            Self::Glyphs
        } else if sample.variations.is_empty() {
            Self::Exact
        } else {
            Self::Rounded
        }
    }

    fn accepts(self, result: &[Glyph], expected: &[Glyph]) -> bool {
        let limit = match self {
            Self::Exact => 0,
            Self::Rounded => 1,
            Self::Glyphs => i64::MAX,
        };
        result.len() == expected.len()
            && result.iter().zip(expected).all(|(a, b)| {
                (a.glyph, a.cluster) == (b.glyph, b.cluster)
                    && a.distances
                        .iter()
                        .zip(b.distances)
                        .all(|(a, b)| (a - b).abs() <= limit)
            })
    }
}

type Table = BTreeMap<(Rule, &'static str), Totals>;

#[derive(Default)]
struct Totals {
    faces: usize,
    runs: usize,
    glyphs: usize,
    changed: usize,
    moved: usize,
    different: usize,
}

fn hb_shape_program() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("WEAVON_HB_SHAPE") {
        return Some(path.into());
    }
    ["/opt/homebrew/bin/hb-shape", "/usr/local/bin/hb-shape"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.exists())
}

fn is_rtl(sample: &Sample) -> bool {
    matches!(sample.script, "Arab" | "Hebr")
}

fn tag(text: &str) -> [u8; 4] {
    text.as_bytes().try_into().expect("a tag has four bytes")
}

fn ours(stack: &FontStack, sample: &Sample) -> Vec<Glyph> {
    let features: Vec<FontFeature> = sample
        .features
        .iter()
        .map(|&(name, value)| FontFeature {
            tag: tag(name),
            value,
        })
        .collect();
    let variations: Vec<VariationSetting> = sample
        .variations
        .iter()
        .map(|&(axis, value)| VariationSetting {
            tag: tag(axis),
            value,
        })
        .collect();
    let direction = if is_rtl(sample) {
        Direction::Rtl
    } else {
        Direction::Ltr
    };
    let options = ShapeOptions {
        features: &features,
        script: None,
        language: Some(sample.language),
        variations: &variations,
    };
    let run = shape_harfrust(sample.text, stack, direction, &options).expect("shape");
    let mut ranges: Vec<_> = run.glyphs.iter().map(|g| g.cluster.clone()).collect();
    if is_rtl(sample) {
        ranges.reverse();
    }
    ranges.dedup();
    let mut end = 0;
    for range in ranges {
        assert_eq!(range.start, end, "a gap in the clusters");
        assert!(
            sample
                .text
                .get(range.clone())
                .is_some_and(|t| !t.is_empty())
        );
        end = range.end;
    }
    assert_eq!(end, sample.text.len());
    run.glyphs
        .iter()
        .map(|g| Glyph {
            glyph: i64::from(g.glyph.0),
            cluster: i64::try_from(g.cluster.start).expect("a short text"),
            distances: [g.x_offset, g.y_offset, g.advance].map(i64::from),
        })
        .collect()
}

fn theirs(program: &Path, file: &Path, index: u32, sample: &Sample) -> Vec<Glyph> {
    let features = sample.features.iter().map(|(t, v)| format!("{t}={v}"));
    let features: Vec<String> = features.collect();
    let variations = sample.variations.iter().map(|(t, v)| format!("{t}={v}"));
    let variations: Vec<String> = variations.collect();
    let direction = if is_rtl(sample) { "rtl" } else { "ltr" };
    let mut child = Command::new(program)
        .args(["--shapers=ot", "--font-funcs=ot", "--face-loader=ot"])
        .args([
            "--utf8-clusters",
            "--no-glyph-names",
            "--output-format=json",
        ])
        .arg(format!("--script={}", sample.script))
        .arg(format!("--language={}", sample.language))
        .arg(format!("--direction={direction}"))
        .arg(format!("--features={}", features.join(",")))
        .arg(format!("--variations={}", variations.join(",")))
        .arg(format!("--face-index={index}"))
        .arg(format!("--font-file={}", file.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start hb-shape");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin
        .write_all(format!("{}\n", sample.text).as_bytes())
        .expect("write the text");
    drop(stdin);
    let output = child.wait_with_output().expect("run hb-shape");
    assert!(
        output.status.success(),
        "hb-shape failed for {}",
        file.display()
    );
    let json = String::from_utf8(output.stdout).expect("UTF-8");
    json.trim()
        .trim_matches(['[', ']'])
        .split_terminator('}')
        .map(|glyph| {
            let field = |name: &str| -> i64 {
                let start = glyph
                    .find(&format!("\"{name}\":"))
                    .unwrap_or_else(|| panic!("no {name} in {glyph}"));
                let value = &glyph[start + name.len() + 3..];
                let end = value.find(',').unwrap_or(value.len());
                value[..end].parse().expect("a number")
            };
            assert_eq!(field("ay"), 0, "a vertical advance in horizontal text");
            Glyph {
                glyph: field("g"),
                cluster: field("cl"),
                distances: ["dx", "dy", "ax"].map(field),
            }
        })
        .collect()
}

fn unshaped(stack: &FontStack, text: &str) -> Vec<Glyph> {
    let face = stack.faces[0].face();
    text.char_indices()
        .map(|(at, c)| {
            let glyph = face.glyph(c).unwrap_or_default();
            Glyph {
                glyph: i64::from(glyph.0),
                cluster: i64::try_from(at).expect("a short text"),
                distances: [0, 0, i64::from(face.advance(glyph))],
            }
        })
        .collect()
}

fn check_file(program: &Path, path: &Path, totals: &Mutex<Table>) {
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let bytes = Arc::new(bytes);
    for index in 0..ttf_parser::fonts_in_collection(&bytes).unwrap_or(1) {
        let Ok(raw) = ttf_parser::RawFace::parse(&bytes, index) else {
            continue;
        };
        let data =
            FaceData::from_arc_index(Arc::clone(&bytes), index as usize, &FontLimits::default());
        let Ok(data) = data else { continue };
        let stack = FontStack {
            faces: vec![Arc::new(data)],
        };
        let face = stack.faces[0].face();
        let axes: Vec<[u8; 4]> = face
            .variations()
            .ok()
            .flatten()
            .map(|v| v.axes().map(|axis| axis.tag).collect())
            .unwrap_or_default();
        let mut rows = Vec::new();
        for sample in SAMPLES {
            let mut visible = sample.text.chars().filter(|&c| is_cluster_visible(c));
            if !visible.all(|c| face.glyph(c).is_some())
                || !sample
                    .variations
                    .iter()
                    .all(|(t, _)| axes.contains(&tag(t)))
            {
                continue;
            }
            let result = ours(&stack, sample);
            let expected = theirs(program, path, index, sample);
            let rule = Rule::of(&raw, sample);
            let accepted = rule.accepts(&result, &expected);
            if !accepted {
                println!(
                    "{} face {index} {} {:?}\n  weavon   {result:?}\n  hb-shape {expected:?}",
                    path.display(),
                    sample.script,
                    sample.text
                );
            }
            let plain = if sample.features.is_empty() && sample.variations.is_empty() {
                unshaped(&stack, sample.text)
            } else {
                ours(
                    &stack,
                    &self::sample(sample.script, sample.language, sample.text),
                )
            };
            let mut totals = totals.lock().expect("no thread stopped");
            let row = (rule, sample.script);
            let total = totals.entry(row).or_default();
            if !rows.contains(&row) {
                rows.push(row);
                total.faces += 1;
            }
            total.runs += 1;
            total.glyphs += expected.len();
            total.changed += usize::from(result != plain);
            total.moved += usize::from(accepted && result != expected);
            total.different += usize::from(!accepted);
        }
    }
}

#[test]
fn harfbuzz_parity_of_the_system_fonts() {
    let Some(program) = hb_shape_program() else {
        println!("skipped: no hb-shape. WEAVON_HB_SHAPE can name the program");
        return;
    };
    let files = common::font_files();
    let next = AtomicUsize::new(0);
    let totals = Mutex::new(BTreeMap::new());
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..workers.min(8) {
            scope.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    check_file(&program, path, &totals);
                }
            });
        }
    });
    let totals = totals.into_inner().expect("no thread stopped");
    println!("rule    script  faces   runs   glyphs  changed  moved  different");
    for ((rule, script), t) in &totals {
        println!(
            "{:<7} {script:<6} {:>6} {:>6} {:>8} {:>8} {:>6} {:>10}",
            format!("{rule:?}"),
            t.faces,
            t.runs,
            t.glyphs,
            t.changed,
            t.moved,
            t.different
        );
    }
    let different: usize = totals.values().map(|t| t.different).sum();
    assert_eq!(different, 0, "runs that differ from hb-shape");
    if cfg!(target_os = "macos") {
        for script in [
            "Latn", "Arab", "Hebr", "Deva", "Beng", "Taml", "Thai", "Khmr", "Hani", "Hira", "Hang",
        ] {
            let rows = totals.iter().filter(|((_, name), _)| *name == script);
            let changed: usize = rows.map(|(_, t)| t.changed).sum();
            assert!(changed > 0, "no font of macOS changes the text of {script}");
        }
    }
}
