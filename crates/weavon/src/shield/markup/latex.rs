use std::collections::HashMap;

use crate::shield::color::{Rgb, parse_css, parse_hex};
use crate::shield::rules::{self, Rule};
use crate::shield::{Sink, Site};

use super::{check_url, mask, visible_paragraphs};

const VERBATIM: &[&str] = &[
    "verbatim",
    "verbatim*",
    "Verbatim",
    "lstlisting",
    "minted",
    "alltt",
];

enum Region {
    Comment,
    Hidden,
    Code,
    Link,
}

pub(super) fn scan(sink: &mut Sink<'_>, text: &str, base: &Site) {
    let mut walker = Walker {
        text,
        bytes: text.as_bytes(),
        colors: HashMap::new(),
        page: Rgb::WHITE,
        boxes: Vec::new(),
        regions: Vec::new(),
    };
    walker.walk();
    let mut covered = Vec::new();
    for (region, start, end, body) in &walker.regions {
        let site = base.sub(*start, *end);
        match region {
            Region::Comment => send(sink, &rules::MARKUP_COMMENT, &site, text, *body),
            Region::Hidden => send(sink, &rules::TEX_HIDDEN, &site, text, *body),
            Region::Code => {
                if let Some(code) = text.get(body.0..body.1) {
                    sink.code_text(&site, code);
                }
            }
            Region::Link => {
                if let Some(url) = text.get(body.0..body.1) {
                    check_url(sink, &site, url, "address of a link", false);
                }
                continue;
            }
        }
        covered.push((*start, *end));
    }
    covered.sort_unstable();
    visible_paragraphs(sink, base, &mask(text, &covered));
}

fn send(sink: &mut Sink<'_>, rule: &'static Rule, site: &Site, text: &str, body: (usize, usize)) {
    if let Some(hidden) = text.get(body.0..body.1) {
        sink.hidden_text(rule, site, hidden);
    }
}

struct Walker<'t> {
    text: &'t str,
    bytes: &'t [u8],
    colors: HashMap<String, Rgb>,
    page: Rgb,
    boxes: Vec<(usize, Rgb)>,
    regions: Vec<(Region, usize, usize, (usize, usize))>,
}

impl Walker<'_> {
    fn walk(&mut self) {
        let mut at = 0;
        while let Some(&byte) = self.bytes.get(at) {
            at = match byte {
                b'%' => self.comment(at),
                b'\\' => self.command(at),
                _ => at + 1,
            };
        }
    }

    fn comment(&mut self, at: usize) -> usize {
        let line_end = self.line_end(at);
        let text_start = at + 1;
        match self.regions.last_mut() {
            Some((Region::Comment, _, end, body))
                if self
                    .text
                    .get(*end..at)
                    .is_some_and(|gap| gap.trim().is_empty()) =>
            {
                *end = line_end;
                body.1 = line_end;
            }
            _ => self
                .regions
                .push((Region::Comment, at, line_end, (text_start, line_end))),
        }
        line_end
    }

    fn line_end(&self, at: usize) -> usize {
        self.text
            .get(at..)
            .and_then(|rest| rest.find('\n'))
            .map_or(self.text.len(), |offset| at + offset)
    }

    fn command(&mut self, at: usize) -> usize {
        let name_start = at + 1;
        let name_len = self.bytes.get(name_start..).map_or(0, |rest| {
            rest.iter().take_while(|b| b.is_ascii_alphabetic()).count()
        });
        if name_len == 0 {
            let width = self
                .text
                .get(name_start..)
                .and_then(|rest| rest.chars().next())
                .map_or(1, char::len_utf8);
            return name_start + width;
        }
        let after = name_start + name_len;
        let name = self.text.get(name_start..after).unwrap_or("");
        match name {
            "verb" => self.verb(after),
            "url" | "href" => match self.group(self.skip_space(after)) {
                Some((body_start, end)) => {
                    self.regions
                        .push((Region::Link, at, end, (body_start + 1, end - 1)));
                    end
                }
                None => after,
            },
            "iffalse" => self.iffalse(at, after),
            "begin" => self.begin(at, after),
            "phantom" | "hphantom" | "vphantom" => match self.group(self.skip_space(after)) {
                Some((body_start, end)) => {
                    self.regions
                        .push((Region::Hidden, at, end, (body_start + 1, end - 1)));
                    end
                }
                None => after,
            },
            "textcolor" => self.textcolor(at, after),
            "color" => self.color_switch(at, after),
            "tiny" => self.switch(at, after),
            "fontsize" => self.fontsize(at, after),
            "scalebox" => self.scalebox(at, after),
            "definecolor" => self.definecolor(after),
            "pagecolor" => {
                let (color, end) = self.color_argument(after);
                if let Some(color) = color {
                    self.page = color;
                }
                end
            }
            "colorbox" | "fcolorbox" => self.colorbox(name == "fcolorbox", after),
            "cellcolor" | "rowcolor" | "columncolor" => {
                let (color, end) = self.color_argument(after);
                if let Some(color) = color {
                    let row_end = self
                        .text
                        .get(end..)
                        .and_then(|rest| rest.find("\\\\"))
                        .map_or(self.line_end(end), |offset| end + offset);
                    self.boxes.push((row_end, color));
                }
                end
            }
            "setbeamercolor" => self.beamer_color(after),
            _ => after,
        }
    }

    fn skip_space(&self, mut at: usize) -> usize {
        while self.bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    }

    fn group(&self, at: usize) -> Option<(usize, usize)> {
        if self.bytes.get(at) != Some(&b'{') {
            return None;
        }
        let mut depth = 0usize;
        let mut index = at;
        while let Some(&byte) = self.bytes.get(index) {
            match byte {
                b'\\' => index += 1,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((at, index + 1));
                    }
                }
                _ => {}
            }
            index += 1;
        }
        Some((at, self.text.len()))
    }

    fn argument(&self, at: usize) -> Option<(&str, usize)> {
        let (start, end) = self.group(self.skip_space(at))?;
        let body = self
            .text
            .get(start + 1..end.saturating_sub(1).max(start + 1))?;
        Some((body, end))
    }

    fn optional(&self, at: usize) -> (Option<&str>, usize) {
        let start = self.skip_space(at);
        if self.bytes.get(start) != Some(&b'[') {
            return (None, at);
        }
        match self.text.get(start + 1..).and_then(|rest| rest.find(']')) {
            Some(offset) => (
                self.text.get(start + 1..start + 1 + offset),
                start + offset + 2,
            ),
            None => (None, at),
        }
    }

    fn group_end(&self, at: usize) -> usize {
        let mut depth = 0usize;
        let mut index = at;
        while let Some(&byte) = self.bytes.get(index) {
            match byte {
                b'\\'
                    if depth == 0
                        && self
                            .text
                            .get(index..)
                            .is_some_and(|rest| rest.starts_with("\\end{")) =>
                {
                    return index;
                }
                b'\\' => index += 1,
                b'{' => depth += 1,
                b'}' if depth == 0 => return index,
                b'}' => depth -= 1,
                _ => {}
            }
            index += 1;
        }
        self.text.len()
    }

    fn verb(&self, after: usize) -> usize {
        let start = if self.bytes.get(after) == Some(&b'*') {
            after + 1
        } else {
            after
        };
        let Some(&delimiter) = self.bytes.get(start) else {
            return start;
        };
        self.bytes
            .get(start + 1..)
            .and_then(|rest| rest.iter().position(|&b| b == delimiter || b == b'\n'))
            .map_or(self.text.len(), |offset| start + 2 + offset)
    }

    fn iffalse(&mut self, at: usize, after: usize) -> usize {
        let mut depth = 1usize;
        let mut index = after;
        while let Some(offset) = self.text.get(index..).and_then(|rest| rest.find('\\')) {
            let start = index + offset + 1;
            let len = self.bytes.get(start..).map_or(0, |rest| {
                rest.iter().take_while(|b| b.is_ascii_alphabetic()).count()
            });
            let word = self.text.get(start..start + len).unwrap_or("");
            index = start + len.max(1);
            if word == "fi" {
                depth -= 1;
                if depth == 0 {
                    self.regions
                        .push((Region::Comment, at, index, (after, start - 1)));
                    return index;
                }
            } else if word.starts_with("if") {
                depth += 1;
            }
        }
        self.regions.push((
            Region::Comment,
            at,
            self.text.len(),
            (after, self.text.len()),
        ));
        self.text.len()
    }

    fn begin(&mut self, at: usize, after: usize) -> usize {
        let Some((name, body_start)) = self.argument(after) else {
            return after;
        };
        let comment = name == "comment";
        if !comment && !VERBATIM.contains(&name) {
            return body_start;
        }
        let close = format!("\\end{{{name}}}");
        let (body_end, end) = self
            .text
            .get(body_start..)
            .and_then(|rest| rest.find(&close))
            .map_or((self.text.len(), self.text.len()), |offset| {
                (body_start + offset, body_start + offset + close.len())
            });
        let region = if comment {
            Region::Comment
        } else {
            Region::Code
        };
        self.regions.push((region, at, end, (body_start, body_end)));
        end
    }

    fn color_argument(&self, at: usize) -> (Option<Rgb>, usize) {
        let (model, after_model) = self.optional(at);
        match self.argument(after_model) {
            Some((spec, end)) => (self.resolve(model, spec), end),
            None => (None, after_model),
        }
    }

    fn background(&self, at: usize) -> Rgb {
        self.boxes
            .iter()
            .rev()
            .find(|(end, _)| *end > at)
            .map_or(self.page, |(_, color)| *color)
    }

    fn textcolor(&mut self, at: usize, after: usize) -> usize {
        let (color, after_color) = self.color_argument(after);
        let Some((start, end)) = self.group(self.skip_space(after_color)) else {
            return after_color;
        };
        if color.is_some_and(|color| color.hides_on(self.background(at))) {
            self.regions
                .push((Region::Hidden, at, end, (start + 1, end.saturating_sub(1))));
            return end;
        }
        after_color
    }

    fn color_switch(&mut self, at: usize, after: usize) -> usize {
        let (color, after_color) = self.color_argument(after);
        if color.is_some_and(|color| color.hides_on(self.background(at))) {
            return self.switch(at, after_color);
        }
        after_color
    }

    fn switch(&mut self, at: usize, after: usize) -> usize {
        let end = self.group_end(after);
        self.regions.push((Region::Hidden, at, end, (after, end)));
        end
    }

    fn fontsize(&mut self, at: usize, after: usize) -> usize {
        let Some((size, end)) = self.argument(after) else {
            return after;
        };
        let end = self.argument(end).map_or(end, |(_, end)| end);
        let digits: String = size
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if digits.parse::<f32>().is_ok_and(|points| points <= 1.5) {
            return self.switch(at, end);
        }
        end
    }

    fn scalebox(&mut self, at: usize, after: usize) -> usize {
        let Some((factor, end)) = self.argument(after) else {
            return after;
        };
        if factor
            .trim()
            .parse::<f32>()
            .is_ok_and(|factor| factor.abs() <= 0.1)
            && let Some((start, group_end)) = self.group(self.skip_space(end))
        {
            self.regions.push((
                Region::Hidden,
                at,
                group_end,
                (start + 1, group_end.saturating_sub(1)),
            ));
            return group_end;
        }
        end
    }

    fn definecolor(&mut self, after: usize) -> usize {
        let Some((name, after_name)) = self.argument(after) else {
            return after;
        };
        let Some((model, after_model)) = self.argument(after_name) else {
            return after_name;
        };
        let Some((spec, end)) = self.argument(after_model) else {
            return after_model;
        };
        if let Some(color) = self.resolve(Some(model), spec) {
            self.colors.insert(name.trim().to_owned(), color);
        }
        end
    }

    fn colorbox(&mut self, framed: bool, after: usize) -> usize {
        let (model, mut at) = self.optional(after);
        if framed {
            at = self.argument(at).map_or(at, |(_, end)| end);
        }
        let Some((spec, after_spec)) = self.argument(at) else {
            return at;
        };
        if let (Some(color), Some((_, end))) = (
            self.resolve(model, spec),
            self.group(self.skip_space(after_spec)),
        ) {
            self.boxes.push((end, color));
        }
        after_spec
    }

    fn beamer_color(&mut self, after: usize) -> usize {
        let Some((element, after_element)) = self.argument(after) else {
            return after;
        };
        let Some((settings, end)) = self.argument(after_element) else {
            return after_element;
        };
        if element.trim() == "background canvas" {
            let background = settings
                .split(',')
                .find_map(|setting| setting.trim().strip_prefix("bg="));
            if let Some(color) = background.and_then(|spec| self.resolve(None, spec)) {
                self.page = color;
            }
        }
        end
    }

    fn resolve(&self, model: Option<&str>, spec: &str) -> Option<Rgb> {
        let spec = spec.trim();
        let numbers = || -> Vec<f32> {
            spec.split([',', ' '])
                .filter(|part| !part.is_empty())
                .filter_map(|part| part.parse().ok())
                .collect()
        };
        match model.map(str::trim) {
            Some("HTML") => parse_hex(spec),
            Some("rgb") => match numbers().as_slice() {
                [red, green, blue] => Some(Rgb::new(*red, *green, *blue)),
                _ => None,
            },
            Some("RGB") => match numbers().as_slice() {
                [red, green, blue] => Some(Rgb::new(*red / 255.0, *green / 255.0, *blue / 255.0)),
                _ => None,
            },
            Some("gray") => match numbers().as_slice() {
                [level] => Some(Rgb::new(*level, *level, *level)),
                _ => None,
            },
            Some("cmyk") => match numbers().as_slice() {
                [cyan, magenta, yellow, black] => Some(Rgb::new(
                    (1.0 - cyan) * (1.0 - black),
                    (1.0 - magenta) * (1.0 - black),
                    (1.0 - yellow) * (1.0 - black),
                )),
                _ => None,
            },
            Some(_) => None,
            None => self.mix(spec),
        }
    }

    fn mix(&self, spec: &str) -> Option<Rgb> {
        let named = |name: &str| {
            let name = name.trim();
            self.colors
                .get(name)
                .copied()
                .or_else(|| parse_css(&name.to_ascii_lowercase()))
        };
        let mut parts = spec.split('!');
        let mut color = named(parts.next()?)?;
        while let Some(percent) = parts.next() {
            let share = percent.trim().parse::<f32>().ok()? / 100.0;
            let other = match parts.next() {
                Some(name) => named(name)?,
                None => Rgb::WHITE,
            };
            color = Rgb::new(
                color.red * share + other.red * (1.0 - share),
                color.green * share + other.green * (1.0 - share),
                color.blue * share + other.blue * (1.0 - share),
            );
        }
        Some(color)
    }
}
