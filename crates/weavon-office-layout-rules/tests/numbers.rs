//! Number formats.

use weavon_office_layout_rules::numbers::NumberFormat;

#[track_caller]
fn writes(name: &str, pairs: &[(i64, &str)]) {
    let format = NumberFormat::from_name(name);
    for (number, text) in pairs {
        let written = format.map(|format| format.format(*number));
        assert_eq!(written.as_deref(), Some(*text), "{name} {number}");
    }
}

#[test]
fn digits() {
    writes("decimal", &[(0, "0"), (12, "12"), (-3, "-3")]);
    writes("decimalZero", &[(5, "05"), (12, "12")]);
    writes("numberInDash", &[(7, "- 7 -")]);
    writes("hex", &[(255, "FF")]);
}

#[test]
fn letters_repeat_after_the_alphabet() {
    writes(
        "lowerLetter",
        &[(1, "a"), (26, "z"), (27, "aa"), (53, "aaa"), (0, "")],
    );
    writes(
        "upperLetter",
        &[(28, "BB"), (780, &"Z".repeat(30)), (781, "A")],
    );
}

#[test]
fn roman_numbers() {
    writes(
        "upperRoman",
        &[(1994, "MCMXCIV"), (3888, "MMMDCCCLXXXVIII"), (0, "")],
    );
    writes("lowerRoman", &[(4, "iv"), (49, "xlix"), (32_768, "")]);
}

#[test]
fn ordinal_numbers() {
    let pairs = [
        (1, "1st"),
        (2, "2nd"),
        (3, "3rd"),
        (4, "4th"),
        (11, "11th"),
        (12, "12th"),
    ];
    writes("ordinal", &pairs);
    writes(
        "ordinal",
        &[(13, "13th"), (21, "21st"), (112, "112th"), (123, "123rd")],
    );
}

#[test]
fn numbers_in_words() {
    writes(
        "cardinalText",
        &[
            (0, "Zero"),
            (13, "Thirteen"),
            (40, "Forty"),
            (99, "Ninety-nine"),
            (100, "One hundred"),
            (123, "One hundred twenty-three"),
            (2005, "Two thousand five"),
        ],
    );
    writes(
        "ordinalText",
        &[
            (1, "First"),
            (5, "Fifth"),
            (12, "Twelfth"),
            (14, "Fourteenth"),
            (20, "Twentieth"),
            (42, "Forty-second"),
            (100, "One hundredth"),
            (103, "One hundred third"),
            (3000, "Three thousandth"),
        ],
    );
}

#[test]
fn marks() {
    writes(
        "chicago",
        &[
            (1, "*"),
            (2, "†"),
            (3, "‡"),
            (4, "§"),
            (5, "**"),
            (10, "†††"),
        ],
    );
    writes("bullet", &[(3, "")]);
    writes("none", &[(3, "")]);
    assert_eq!(NumberFormat::from_name("unknown"), None);
}
