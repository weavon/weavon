pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) attributes: Vec<(String, String)>,
    pub(crate) text: String,
}

impl Element {
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn num(&self, name: &str) -> f64 {
        let value = self.attr(name).unwrap_or_else(|| panic!("no {name}"));
        value
            .parse()
            .unwrap_or_else(|_| panic!("{name}={value:?} is not a number"))
    }
}

pub(crate) fn parse(xml: &str) -> Vec<Element> {
    assert!(!xml.chars().any(forbidden), "a forbidden character");
    let mut elements: Vec<Element> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut roots = 0;
    let mut rest = xml;
    while !rest.is_empty() {
        let end = rest.find('<').unwrap_or(rest.len());
        let text = unescape(&rest[..end]);
        match open.last() {
            Some(&parent) => elements[parent].text.push_str(&text),
            None => assert!(text.trim().is_empty(), "text outside the root: {text:?}"),
        }
        rest = &rest[end..];
        if rest.is_empty() {
            break;
        }
        if let Some(after) = rest.strip_prefix("</") {
            let close = after.find('>').unwrap();
            let name = &after[..close];
            let parent = open
                .pop()
                .unwrap_or_else(|| panic!("</{name}> closes nothing"));
            assert_eq!(elements[parent].name, name, "a mismatched end tag");
            rest = &after[close + 1..];
            continue;
        }
        rest = &rest[1..];
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap();
        let name = &rest[..name_end];
        assert!(is_name(name), "bad element name {name:?}");
        rest = &rest[name_end..];
        let mut attributes: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix("/>") {
                rest = after;
                self_closing = true;
                break;
            }
            if let Some(after) = rest.strip_prefix('>') {
                rest = after;
                break;
            }
            let equals = rest.find("=\"").unwrap();
            let key = &rest[..equals];
            assert!(is_name(key), "bad attribute name {key:?}");
            let after = &rest[equals + 2..];
            let close = after.find('"').unwrap();
            let raw = &after[..close];
            assert!(!raw.contains('<'), "a raw < in {key}");
            assert!(
                attributes.iter().all(|(seen, _)| seen != key),
                "a second {key}"
            );
            attributes.push((key.to_string(), unescape(raw)));
            rest = &after[close + 1..];
        }
        if open.is_empty() {
            roots += 1;
        }
        elements.push(Element {
            name: name.to_string(),
            attributes,
            text: String::new(),
        });
        if !self_closing {
            open.push(elements.len() - 1);
        }
    }
    assert!(open.is_empty(), "an element is not closed");
    assert_eq!(roots, 1, "the document has one root");
    elements
}

fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':')
}

fn forbidden(c: char) -> bool {
    matches!(
        c,
        '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}'
    )
}

fn unescape(raw: &str) -> String {
    assert!(!raw.contains('>'), "a raw > in {raw:?}");
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let end = rest[start..].find(';').unwrap() + start;
        let entity = &rest[start + 1..end];
        out.push(match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = entity.strip_prefix('#').unwrap().parse::<u32>().unwrap();
                let c = char::from_u32(code).unwrap();
                assert!(!forbidden(c), "a reference to a forbidden character");
                c
            }
        });
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}
