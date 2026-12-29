//! The labels of numbered paragraphs.

use weavon_pptx_scene::numbering::NumberStyle;

fn labels(name: &str, numbers: &[u32]) -> Vec<String> {
    let style = NumberStyle::from_name(name).unwrap();
    assert_eq!(style.name(), name);
    numbers.iter().map(|number| style.label(*number)).collect()
}

#[test]
fn western_labels() {
    assert_eq!(
        labels("arabicPeriod", &[1, 10, 32_767]),
        ["1.", "10.", "32767."]
    );
    assert_eq!(labels("arabicParenBoth", &[3]), ["(3)"]);
    assert_eq!(labels("arabicPlain", &[3]), ["3"]);
    assert_eq!(
        labels("alphaLcParenR", &[1, 26, 27, 52, 53]),
        ["a)", "z)", "aa)", "zz)", "aaa)"]
    );
    assert_eq!(
        labels("romanUcPeriod", &[4, 9, 14, 40, 1994, 3999]),
        ["IV.", "IX.", "XIV.", "XL.", "MCMXCIV.", "MMMCMXCIX."]
    );
    assert_eq!(labels("romanLcParenBoth", &[4]), ["(iv)"]);
}

#[test]
fn circled_labels_become_plain_after_the_last_character() {
    assert_eq!(
        labels("circleNumDbPlain", &[1, 20, 21, 35, 36, 50, 51]),
        ["①", "⑳", "㉑", "㉟", "㊱", "㊿", "51"]
    );
    assert_eq!(
        labels("circleNumWdBlackPlain", &[1, 10, 11, 20, 21]),
        ["❶", "❿", "⓫", "⓴", "21"]
    );
}

#[test]
fn asian_labels() {
    assert_eq!(
        labels(
            "ea1ChsPlain",
            &[1, 10, 11, 20, 101, 110, 1001, 10_010, 20_300]
        ),
        [
            "一",
            "十",
            "十一",
            "二十",
            "一百零一",
            "一百一十",
            "一千零一",
            "一万零一十",
            "二万零三百"
        ]
    );
    assert_eq!(labels("ea1ChtPeriod", &[10_000]), ["一萬."]);
    assert_eq!(
        labels("ea1JpnKorPlain", &[10, 11, 100, 111, 1111, 10_000]),
        ["十", "十一", "百", "百十一", "千百十一", "一万"]
    );
    assert_eq!(labels("arabicDbPeriod", &[12]), ["１２．"]);
}

#[test]
fn labels_of_other_scripts() {
    assert_eq!(labels("thaiNumParenBoth", &[25]), ["(๒๕)"]);
    assert_eq!(labels("thaiAlphaPeriod", &[1, 2]), ["ก.", "ข."]);
    assert_eq!(labels("hindiNumPeriod", &[90]), ["९०."]);
    assert_eq!(labels("hindiAlphaPeriod", &[1, 2]), ["अ.", "आ."]);
    assert_eq!(labels("hebrew2Minus", &[1, 22, 23]), ["א-", "ת-", "אא-"]);
    assert_eq!(labels("arabic1Minus", &[1, 3]), ["أ-", "ت-"]);
    assert_eq!(labels("arabic2Minus", &[1, 3]), ["أ-", "ج-"]);
}

#[test]
fn a_number_outside_the_range_has_plain_digits() {
    for name in [
        "alphaLcPeriod",
        "romanUcPeriod",
        "ea1ChsPeriod",
        "thaiNumPeriod",
    ] {
        assert_eq!(
            labels(name, &[0, 32_768, u32::MAX]),
            ["0.", "32768.", "4294967295."]
        );
    }
}

#[test]
fn an_unknown_name_has_no_style() {
    assert_eq!(NumberStyle::from_name("arabicperiod"), None);
    assert_eq!(NumberStyle::from_name(""), None);
}
