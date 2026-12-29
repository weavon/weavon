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
    /// Ten digits in the order of their value, from the given zero.
    Decimal(char),
    /// Letters. After the last letter, each letter occurs two times.
    Letters(&'static str),
    RomanLower,
    RomanUpper,
    Circled,
    CircledBlack,
    /// Chinese numbers, with the character for ten thousand.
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

const STYLES: [(&str, Digits, Marks); 41] = [
    ("arabicPeriod", Digits::Decimal('0'), Marks::After('.')),
    ("arabicParenR", Digits::Decimal('0'), Marks::After(')')),
    ("arabicParenBoth", Digits::Decimal('0'), Marks::Both),
    ("arabicPlain", Digits::Decimal('0'), Marks::None),
    ("alphaLcPeriod", Digits::Letters(LOWER), Marks::After('.')),
    ("alphaLcParenR", Digits::Letters(LOWER), Marks::After(')')),
    ("alphaLcParenBoth", Digits::Letters(LOWER), Marks::Both),
    ("alphaUcPeriod", Digits::Letters(UPPER), Marks::After('.')),
    ("alphaUcParenR", Digits::Letters(UPPER), Marks::After(')')),
    ("alphaUcParenBoth", Digits::Letters(UPPER), Marks::Both),
    ("romanLcPeriod", Digits::RomanLower, Marks::After('.')),
    ("romanLcParenR", Digits::RomanLower, Marks::After(')')),
    ("romanLcParenBoth", Digits::RomanLower, Marks::Both),
    ("romanUcPeriod", Digits::RomanUpper, Marks::After('.')),
    ("romanUcParenR", Digits::RomanUpper, Marks::After(')')),
    ("romanUcParenBoth", Digits::RomanUpper, Marks::Both),
    ("circleNumDbPlain", Digits::Circled, Marks::None),
    ("circleNumWdWhitePlain", Digits::Circled, Marks::None),
    ("circleNumWdBlackPlain", Digits::CircledBlack, Marks::None),
    ("arabicDbPeriod", Digits::Decimal('０'), Marks::After('．')),
    ("arabicDbPlain", Digits::Decimal('０'), Marks::None),
    ("ea1ChsPeriod", Digits::Chinese('万'), Marks::After('.')),
    ("ea1ChsPlain", Digits::Chinese('万'), Marks::None),
    ("ea1ChtPeriod", Digits::Chinese('萬'), Marks::After('.')),
    ("ea1ChtPlain", Digits::Chinese('萬'), Marks::None),
    (
        "ea1JpnChsDbPeriod",
        Digits::JapaneseKorean,
        Marks::After('．'),
    ),
    ("ea1JpnKorPlain", Digits::JapaneseKorean, Marks::None),
    ("ea1JpnKorPeriod", Digits::JapaneseKorean, Marks::After('.')),
    ("arabic1Minus", Digits::Letters(ARABIC), Marks::After('-')),
    ("arabic2Minus", Digits::Letters(ABJAD), Marks::After('-')),
    ("hebrew2Minus", Digits::Letters(HEBREW), Marks::After('-')),
    ("thaiAlphaPeriod", Digits::Letters(THAI), Marks::After('.')),
    ("thaiAlphaParenR", Digits::Letters(THAI), Marks::After(')')),
    ("thaiAlphaParenBoth", Digits::Letters(THAI), Marks::Both),
    ("thaiNumPeriod", Digits::Decimal('๐'), Marks::After('.')),
    ("thaiNumParenR", Digits::Decimal('๐'), Marks::After(')')),
    ("thaiNumParenBoth", Digits::Decimal('๐'), Marks::Both),
    (
        "hindiAlphaPeriod",
        Digits::Letters(HINDI_VOWELS),
        Marks::After('.'),
    ),
    (
        "hindiAlpha1Period",
        Digits::Letters(HINDI_CONSONANTS),
        Marks::After('.'),
    ),
    ("hindiNumPeriod", Digits::Decimal('०'), Marks::After('.')),
    ("hindiNumParenR", Digits::Decimal('०'), Marks::After(')')),
];

impl NumberStyle {
    /// The largest number of a paragraph (`ST_TextBulletStartAtNum`). A larger
    /// number and zero have a label with plain digits.
    pub const MAX: u32 = 32_767;

    /// The style with an `ST_TextAutonumberScheme` name.
    pub fn from_name(name: &str) -> Option<Self> {
        let found = STYLES.into_iter().find(|(known, ..)| *known == name);
        found.map(|(name, digits, marks)| Self {
            name,
            digits,
            marks,
        })
    }

    /// The `ST_TextAutonumberScheme` name.
    pub const fn name(self) -> &'static str {
        self.name
    }

    /// The label of a number, for example `(iv)`.
    pub fn label(self, number: u32) -> String {
        let digits = self.digits.write(number);
        match self.marks {
            Marks::None => digits,
            Marks::After(mark) => format!("{digits}{mark}"),
            Marks::Both => format!("({digits})"),
        }
    }
}

impl Digits {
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
            Self::Letters(letters) => repeated(letters, number),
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

fn repeated(letters: &str, number: u32) -> String {
    let count = letters.chars().count() as u32;
    let index = number - 1;
    let letter = letters.chars().nth((index % count) as usize);
    let times = (index / count + 1) as usize;
    letter.into_iter().cycle().take(times).collect()
}

fn roman(number: u32) -> String {
    const PARTS: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut rest = number;
    let mut out = String::new();
    for (value, letters) in PARTS {
        out.push_str(&letters.repeat((rest / value) as usize));
        rest %= value;
    }
    out
}

/// East Asian counting numbers. `is_full` writes a zero between two parts and
/// a one before a hundred and a thousand, as in Chinese.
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
