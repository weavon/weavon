use super::*;

pub(super) fn character_style(name: &str) -> String {
    let escaped = xml(name);
    let has = |style| name.split_whitespace().any(|word| word == style);
    let mut props = String::new();
    let font = match (has("Bold"), has("Italic")) {
        (true, true) => "Bold Italic",
        (true, false) => "Bold",
        (false, true) => "Italic",
        _ => "",
    };
    if !font.is_empty() {
        weavon_data::push3(&mut props, " FontStyle=\"", font, "\"");
    }
    for (style, value) in [
        ("Strikeout", "StrikeThru=\"true\""),
        ("Underline", "Underline=\"true\""),
        ("SmallCaps", "Capitalization=\"SmallCaps\""),
        ("Subscript", "Position=\"Subscript\""),
        ("Superscript", "Position=\"Superscript\""),
    ] {
        if has(style) {
            weavon_data::push2(&mut props, " ", value);
        }
    }
    let font = if has("Code") {
        "\n    <AppliedFont type=\"string\">Courier New</AppliedFont>"
    } else {
        ""
    };
    fill(
        "<CharacterStyle Self=\"CharacterStyle/{}\" Name=\"{}\"{}>\n  <Properties>\n    <BasedOn type=\"object\">{}</BasedOn>{}\n  </Properties>\n</CharacterStyle>",
        &[&escaped, &escaped, &props, NORMAL, font],
    )
}

pub(super) fn object_style(name: &str) -> String {
    let name = xml(name);
    fill(
        "<ObjectStyle Self=\"ObjectStyle/{}\" Name=\"{}\">\n  <Properties>\n    <BasedOn type=\"string\">$ID/None</BasedOn>\n  </Properties>\n</ObjectStyle>",
        &[&name, &name],
    )
}

pub(super) fn paragraph_style(style: &str) -> String {
    let name = xml(style);
    let mut props = String::new();
    let list_types = style
        .split(" > ")
        .filter(|part| matches!(*part, "NumList" | "BulList"));
    let list_level = list_types.clone().count();
    let list_type = list_types.last();
    let continuation = style.contains("subParagraph");
    if list_type == Some("BulList") && !continuation {
        props.push_str(" BulletsAndNumberingListType=\"BulletList\"");
    }
    if list_type == Some("NumList") {
        weavon_data::push_wrap_u64(
            &mut props,
            " NumberingExpression=\"^#.^t\" NumberingLevel=\"",
            (list_level) as u64,
            "\"",
        );
        if !continuation {
            props.push_str(" BulletsAndNumberingListType=\"NumberedList\"");
        }
    }
    let quotes = style
        .split(" > ")
        .filter(|part| *part == "Blockquote")
        .count();
    let definition = usize::from(style.contains("DefListDef"));
    let indentation = if list_level > 0 {
        20 * (quotes + definition) + 10 * (list_level - 1)
    } else if quotes > 0 && definition == 0 {
        20 * quotes - 10
    } else {
        20 * quotes + 10 * definition
    };
    weavon_data::push_wrap_u64(&mut props, " LeftIndent=\"", (indentation) as u64, "\"");
    if style.contains("DefListTerm") {
        props.push_str(" BulletsAndNumberingListType=\"BulletList\" FontStyle=\"Bold\"");
    }
    if let Some(level) = style.split(" > ").find_map(|part| {
        part.strip_prefix("Header")
            .and_then(weavon_data::parse_usize)
    }) {
        let point_size = [36, 30, 24, 18, 14, 12]
            .get(level.saturating_sub(1))
            .copied()
            .unwrap_or(12);
        weavon_data::push_wrap_i64(&mut props, " PointSize=\"", (point_size) as i64, "\"");
    }
    if style.contains("RightAlign") {
        props.push_str(" Justification=\"RightAlign\"");
    }
    if style.contains("CenterAlign") {
        props.push_str(" Justification=\"CenterAlign\"");
    }
    let font = if style.contains("CodeBlock") {
        "\n    <AppliedFont type=\"string\">Courier New</AppliedFont>"
    } else {
        ""
    };
    let tabs = if list_type == Some("BulList") && !continuation {
        let tab = indentation + 10;
        weavon_data::wrap_u64(
            "\n    <TabList type=\"list\">\n      <ListItem type=\"record\">\n        <Alignment type=\"enumeration\">LeftAlign</Alignment>\n        <AlignmentCharacter type=\"string\">.</AlignmentCharacter>\n        <Leader type=\"string\" />\n        <Position type=\"unit\">",
            (tab) as u64,
            "</Position>\n      </ListItem>\n    </TabList>",
        )
    } else {
        String::new()
    };
    let numbers = [
        ("lowerRoman", "i, ii, iii, iv..."),
        ("upperRoman", "I, II, III, IV..."),
        ("lowerAlpha", "a, b, c, d..."),
        ("upperAlpha", "A, B, C, D..."),
    ]
    .into_iter()
    .find(|(name, _)| style.split(" > ").any(|part| part == *name))
    .map_or_else(String::new, |(_, format)| {
        weavon_data::concat3(
            "\n    <NumberingFormat type=\"string\">",
            format,
            "</NumberingFormat>",
        )
    });
    fill(
        "<ParagraphStyle Self=\"ParagraphStyle/{}\" Name=\"{}\"{}>\n  <Properties>\n    <BasedOn type=\"object\">{}</BasedOn>{}{}{}\n  </Properties>\n</ParagraphStyle>",
        &[&name, &name, &props, BASE, font, &tabs, &numbers],
    )
}
