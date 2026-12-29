//! The labels of numbered paragraphs (`a:buAutoNum`).

/// The format of a number (`ST_TextAutonumberScheme`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NumberStyle {
    name: &'static str,
    digits: Digits,
    marks: Marks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Digits {
    Decimal(char),
    Lower,
    Upper,
    Arabic,
    Abjad,
    Hebrew,
    Thai,
    HindiVowels,
    HindiConsonants,
    RomanLower,
    RomanUpper,
    Circled,
    CircledBlack,
    Chinese(char),
    JapaneseKorean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Marks {
    None,
    After(char),
    Both,
}

const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ARABIC: &str = "أبتثجحخدذرزسشصضطظعغفقكلمنهوي";
const ABJAD: &str = "أبجدهوزحطيكلمنسعفصقرشتثخذضظغ";
const HEBREW: &str = "אבגדהוזחטיכלמנסעפצקרשת";
const THAI: &str = "กขคงจฉชซฌญฎฏฐฑฒณดตถทธนบปผฝพฟภมยรลวศษสหฬอฮ";
const HINDI_VOWELS: &str = "अआइईउऊऋएऐओऔ";
const HINDI_CONSONANTS: &str = "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसह";

const STYLE_NAMES: &str = concat!(
    "arabicPeriod\narabicParenR\narabicParenBoth\narabicPlain\n",
    "alphaLcPeriod\nalphaLcParenR\nalphaLcParenBoth\n",
    "alphaUcPeriod\nalphaUcParenR\nalphaUcParenBoth\n",
    "romanLcPeriod\nromanLcParenR\nromanLcParenBoth\n",
    "romanUcPeriod\nromanUcParenR\nromanUcParenBoth\n",
    "circleNumDbPlain\ncircleNumWdWhitePlain\ncircleNumWdBlackPlain\n",
    "arabicDbPeriod\narabicDbPlain\n",
    "ea1ChsPeriod\nea1ChsPlain\nea1ChtPeriod\nea1ChtPlain\n",
    "ea1JpnChsDbPeriod\nea1JpnKorPlain\nea1JpnKorPeriod\n",
    "arabic1Minus\narabic2Minus\nhebrew2Minus\n",
    "thaiAlphaPeriod\nthaiAlphaParenR\nthaiAlphaParenBoth\n",
    "thaiNumPeriod\nthaiNumParenR\nthaiNumParenBoth\n",
    "hindiAlphaPeriod\nhindiAlpha1Period\nhindiNumPeriod\nhindiNumParenR",
);

const STYLE_SPECS: [(Digits, Marks); 41] = [
    (Digits::Decimal('0'), Marks::After('.')),
    (Digits::Decimal('0'), Marks::After(')')),
    (Digits::Decimal('0'), Marks::Both),
    (Digits::Decimal('0'), Marks::None),
    (Digits::Lower, Marks::After('.')),
    (Digits::Lower, Marks::After(')')),
    (Digits::Lower, Marks::Both),
    (Digits::Upper, Marks::After('.')),
    (Digits::Upper, Marks::After(')')),
    (Digits::Upper, Marks::Both),
    (Digits::RomanLower, Marks::After('.')),
    (Digits::RomanLower, Marks::After(')')),
    (Digits::RomanLower, Marks::Both),
    (Digits::RomanUpper, Marks::After('.')),
    (Digits::RomanUpper, Marks::After(')')),
    (Digits::RomanUpper, Marks::Both),
    (Digits::Circled, Marks::None),
    (Digits::Circled, Marks::None),
    (Digits::CircledBlack, Marks::None),
    (Digits::Decimal('０'), Marks::After('．')),
    (Digits::Decimal('０'), Marks::None),
    (Digits::Chinese('万'), Marks::After('.')),
    (Digits::Chinese('万'), Marks::None),
    (Digits::Chinese('萬'), Marks::After('.')),
    (Digits::Chinese('萬'), Marks::None),
    (Digits::JapaneseKorean, Marks::After('．')),
    (Digits::JapaneseKorean, Marks::None),
    (Digits::JapaneseKorean, Marks::After('.')),
    (Digits::Arabic, Marks::After('-')),
    (Digits::Abjad, Marks::After('-')),
    (Digits::Hebrew, Marks::After('-')),
    (Digits::Thai, Marks::After('.')),
    (Digits::Thai, Marks::After(')')),
    (Digits::Thai, Marks::Both),
    (Digits::Decimal('๐'), Marks::After('.')),
    (Digits::Decimal('๐'), Marks::After(')')),
    (Digits::Decimal('๐'), Marks::Both),
    (Digits::HindiVowels, Marks::After('.')),
    (Digits::HindiConsonants, Marks::After('.')),
    (Digits::Decimal('०'), Marks::After('.')),
    (Digits::Decimal('०'), Marks::After(')')),
];

impl NumberStyle {
    /// The largest number of a paragraph (`ST_TextBulletStartAtNum`). A larger
    /// number and zero have a label with plain digits.
    pub const MAX: u32 = 32_767;

    /// The style with an `ST_TextAutonumberScheme` name.
    #[inline(never)]
    pub fn from_name(name: &str) -> Option<Self> {
        for (index, known) in STYLE_NAMES.split('\n').enumerate() {
            if known == name {
                let &(digits, marks) = STYLE_SPECS.get(index)?;
                return Some(Self {
                    name: known,
                    digits,
                    marks,
                });
            }
        }
        None
    }

    /// The `ST_TextAutonumberScheme` name.
    pub const fn name(self) -> &'static str {
        self.name
    }

    /// The label of a number, for example `(iv)`.
    #[inline(never)]
    pub fn label(self, number: u32) -> String {
        let mut digits = self.digits.write(number);
        match self.marks {
            Marks::None => digits,
            Marks::After(mark) => {
                digits.push(mark);
                digits
            }
            Marks::Both => {
                let mut out = String::with_capacity(digits.len() + 2);
                out.push('(');
                out.push_str(&digits);
                out.push(')');
                out
            }
        }
    }
}

impl Digits {
    #[inline(never)]
    fn write(self, number: u32) -> String {
        if !(1..=NumberStyle::MAX).contains(&number) {
            return number.to_string();
        }
        match self {
            Self::Decimal(zero) => number
                .to_string()
                .bytes()
                .filter_map(|digit| char::from_u32(zero as u32 + u32::from(digit - b'0')))
                .collect(),
            Self::Lower => repeated(LOWER, number),
            Self::Upper => repeated(UPPER, number),
            Self::Arabic => repeated(ARABIC, number),
            Self::Abjad => repeated(ABJAD, number),
            Self::Hebrew => repeated(HEBREW, number),
            Self::Thai => repeated(THAI, number),
            Self::HindiVowels => repeated(HINDI_VOWELS, number),
            Self::HindiConsonants => repeated(HINDI_CONSONANTS, number),
            Self::RomanLower => roman(number).to_lowercase(),
            Self::RomanUpper => roman(number),
            Self::Circled => match number {
                1..=20 => shifted(0x2460, number, 1),
                21..=35 => shifted(0x3251, number, 21),
                36..=50 => shifted(0x32B1, number, 36),
                _ => number.to_string(),
            },
            Self::CircledBlack => match number {
                1..=10 => shifted(0x2776, number, 1),
                11..=20 => shifted(0x24EB, number, 11),
                _ => number.to_string(),
            },
            Self::Chinese(ten_thousand) => counted(number, ten_thousand, true),
            Self::JapaneseKorean => counted(number, '万', false),
        }
    }
}

fn shifted(first: u32, number: u32, first_number: u32) -> String {
    char::from_u32(first + number - first_number)
        .into_iter()
        .collect()
}

#[inline(never)]
fn repeated(letters: &str, number: u32) -> String {
    let count = letters.chars().count() as u32;
    let index = number - 1;
    let letter = letters.chars().nth((index % count) as usize);
    let times = (index / count + 1) as usize;
    letter.into_iter().cycle().take(times).collect()
}

#[inline(never)]
fn roman(number: u32) -> String {
    const VALUES: [u16; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
    const LETTERS: &str = "M,CM,D,CD,C,XC,L,XL,X,IX,V,IV,I";
    let mut rest = number;
    let mut out = String::new();
    for (value, letters) in VALUES.into_iter().zip(LETTERS.split(',')) {
        let value = u32::from(value);
        for _ in 0..(rest / value) {
            out.push_str(letters);
        }
        rest %= value;
    }
    out
}

/// East Asian counting numbers. `is_full` writes a zero between two parts and
/// a one before a hundred and a thousand, as in Chinese.
#[inline(never)]
fn counted(number: u32, ten_thousand: char, is_full: bool) -> String {
    const ONES: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    let mut out = String::new();
    let mut skipped = false;
    for (value, name) in [
        (10_000, Some(ten_thousand)),
        (1000, Some('千')),
        (100, Some('百')),
        (10, Some('十')),
        (1, None),
    ] {
        let digit = number / value % 10;
        if digit == 0 {
            skipped = true;
            continue;
        }
        if is_full && skipped && !out.is_empty() {
            out.push('零');
        }
        skipped = false;
        let has_one = match value {
            10_000 | 1 => true,
            10 => is_full && !out.is_empty(),
            _ => is_full,
        };
        if digit > 1 || has_one {
            out.extend(ONES.get(digit as usize));
        }
        out.extend(name);
    }
    out
}
