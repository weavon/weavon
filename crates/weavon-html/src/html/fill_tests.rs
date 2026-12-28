use super::*;
use weavon_ast::json::from_json;
use weavon_templates::Template;

const GENERAL_WRITER_TEMPLATE: &str = " $body$\n";

fn render(blocks: &str, columns: i64, version: Version, template: &str) -> String {
    let json = format!(r#"{{"pandoc-api-version":[1,23,1],"meta":{{}},"blocks":[{blocks}]}}"#);
    let mut load = |name: &str| Err::<String, String>(name.to_owned());
    let mut options = WriterOptions::default();
    options.columns = columns;
    options.template = Some(Template::compile("t", template, 64, &mut load).unwrap());
    write(
        &from_json(&json).unwrap(),
        &options,
        &mut Context::pure(),
        version,
    )
    .unwrap()
    .into_string()
}

struct RandomBlocks(u32);

impl RandomBlocks {
    fn below(&mut self, limit: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (self.0 >> 16) % limit
    }

    fn many(&mut self, limit: u32, mut item: impl FnMut(&mut Self) -> String) -> String {
        let count = 1 + self.below(limit);
        let items: Vec<String> = (0..count).map(|_| item(self)).collect();
        items.join(",")
    }

    fn word(&mut self) -> String {
        let text = match self.below(24) {
            0 => "it\u{2019}s",
            1 => "\u{201C}a\u{201D}\u{2014}b\u{2026}",
            2 => "a&b<c>",
            3 => "\u{8A9E}",
            4 => "\u{21A9}",
            5 => "",
            n => &"abcdefghijklmnopqrstuvwx"[..n as usize / 2],
        };
        format!(r#"{{"t":"Str","c":"{text}"}}"#)
    }

    fn inlines(&mut self, limit: u32, nested: bool) -> String {
        self.many(limit, |w| {
            let first = w.word();
            let inline = match w.below(if nested { 12 } else { 1 }) {
                1 => r#"{"t":"Code","c":[["",[],[]],"x  y"]}"#.to_owned(),
                2 => {
                    let title = ["", "t"][w.below(2) as usize];
                    let class = ["", r#""uri""#][w.below(2) as usize];
                    let content = w.inlines(4, false);
                    let target = format!(r#"["http://a.test/{}","{title}"]"#, w.below(100_000));
                    format!(r#"{{"t":"Link","c":[["",[{class}],[]],[{content}],{target}]}}"#)
                }
                3 => format!(r#"{{"t":"Emph","c":[{}]}}"#, w.inlines(5, false)),
                4 => format!(r#"{{"t":"Strong","c":[{}]}}"#, w.inlines(2, true)),
                5 => format!(r#"{{"t":"Strikeout","c":[{}]}}"#, w.inlines(3, false)),
                _ => w.word(),
            };
            let space = match w.below(12) {
                0 => "",
                1 => r#",{"t":"SoftBreak"}"#,
                2 => r#",{"t":"Space"},{"t":"Space"}"#,
                _ => r#",{"t":"Space"}"#,
            };
            format!("{first}{space},{inline}{space}")
        })
    }

    fn plain(&mut self, limit: u32) -> String {
        format!(r#"{{"t":"Plain","c":[{}]}}"#, self.inlines(limit, true))
    }

    fn item(&mut self) -> String {
        let plain = self.plain(12);
        match self.below(8) {
            0 => format!(r#"[{{"t":"Para","c":[{}]}}]"#, self.inlines(3, true)),
            1 => r#"[{"t":"Plain","c":[{"t":"Str","c":"☐"},{"t":"Space"}]}]"#.to_owned(),
            2 => {
                let nested = self.many(3, |w| format!("[{}]", w.plain(9)));
                format!(r#"[{plain},{{"t":"BulletList","c":[{nested}]}}]"#)
            }
            _ => format!("[{plain}]"),
        }
    }

    fn row(&mut self, width: usize) -> String {
        let cells: Vec<String> = (0..width)
            .map(|_| {
                let align = ["AlignDefault", "AlignLeft", "AlignCenter"][self.below(3) as usize];
                let content = match self.below(9) {
                    0 => String::new(),
                    1..5 => format!(r#"{{"t":"Plain","c":[{}]}}"#, self.word()),
                    _ => self.plain(9),
                };
                format!(r#"[["",[],[]],{{"t":"{align}"}},1,1,[{content}]]"#)
            })
            .collect();
        format!(r#"[["",[],[]],[{}]]"#, cells.join(","))
    }

    fn table(&mut self) -> String {
        let width = 1 + self.below(4) as usize;
        let spec = r#"[{"t":"AlignRight"},{"t":"ColWidthDefault"}]"#;
        let specs = vec![spec; width].join(",");
        let head = self.row(width);
        let rows = self.many(6, |w| w.row(width));
        format!(
            r#"{{"t":"Table","c":[["",[],[]],[null,[]],[{specs}],[["",[],[]],[{head}]],[[["",[],[]],1,[],[{rows}]]],[["",[],[]],[]]]}}"#
        )
    }

    fn block(&mut self) -> String {
        match self.below(4) {
            0 => format!(r#"{{"t":"BulletList","c":[{}]}}"#, self.many(5, Self::item)),
            1 => {
                let items = self.many(5, Self::item);
                format!(
                    r#"{{"t":"OrderedList","c":[[1,{{"t":"LowerAlpha"}},{{"t":"Period"}}],[{items}]]}}"#
                )
            }
            2 => {
                let items = self.many(3, |w| {
                    let term = w.inlines(6, true);
                    let definitions = w.many(2, |w| format!("[{}]", w.plain(9)));
                    format!("[[{term}],[{definitions}]]")
                });
                format!(r#"{{"t":"DefinitionList","c":[{items}]}}"#)
            }
            _ => self.table(),
        }
    }
}

#[test]
fn the_line_filler_and_the_general_writer_agree() {
    let mut blocks = RandomBlocks(7);
    for case in 0..600 {
        let block = blocks.block();
        let version = [Version::Html5, Version::Html4][case % 2];
        for columns in [0, 1, 17, 40, 72] {
            let filled = render(&block, columns, version, "$body$\n");
            let general = render(&block, columns + 1, version, GENERAL_WRITER_TEMPLATE);
            let general: Vec<&str> = general
                .lines()
                .map(|line| line.strip_prefix(' ').unwrap_or(line))
                .collect();
            let filled: Vec<&str> = filled.lines().collect();
            assert_eq!(filled, general, "{columns} {block}");
        }
    }
}

#[test]
fn many_items_go_to_the_output_in_batches() {
    let text = "a".repeat(60);
    let item = format!(r#"[{{"t":"Plain","c":[{{"t":"Str","c":"{text}"}}]}}]"#);
    for count in [1, 460, 461, 462, 463, 2000] {
        let list = format!(
            r#"{{"t":"BulletList","c":[{}]}}"#,
            vec![item.as_str(); count].join(",")
        );
        let lines = format!("<li>{text}</li>\n").repeat(count);
        let expected = format!("<ul>\n{lines}</ul>\n");
        assert_eq!(render(&list, 72, Version::Html5, "$body$\n"), expected);
    }
}

/// The expected text is the output of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn an_indented_body_has_shorter_lines() {
    let cell = r#"[["",[],[]],{"t":"AlignLeft"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"aaaaaaaaaa"},{"t":"Space"},{"t":"Str","c":"bbbbbbbbbb"},{"t":"Space"},{"t":"Str","c":"cc"}]}]]"#;
    let table = format!(
        r#"{{"t":"Table","c":[["",[],[]],[null,[]],[[{{"t":"AlignLeft"}},{{"t":"ColWidthDefault"}}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[{cell}]]]]],[["",[],[]],[]]]}}"#
    );
    let list = r#"{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"aaaaaaaaaaaa"},{"t":"Space"},{"t":"Str","c":"bbbbbbbbbbbb"},{"t":"Space"},{"t":"Str","c":"cccc"}]}]]}"#;
    let output = render(
        &format!("{table},{list}"),
        40,
        Version::Html5,
        "A\n    $body$\n",
    );
    let expected = "A
    <table>
    <tbody>
    <tr>
    <td
    style=\"text-align: left;\">aaaaaaaaaa
    bbbbbbbbbb cc</td>
    </tr>
    </tbody>
    </table>
    <ul>
    <li>aaaaaaaaaaaa bbbbbbbbbbbb
    cccc</li>
    </ul>
";
    assert_eq!(output, expected);
}

/// The expected text is the output of
/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#[test]
fn a_line_break_at_the_end_of_an_item_text_stays() {
    let list = r#"{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"a\n"}]},{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]]}]]}"#;
    assert_eq!(
        render(list, 72, Version::Html5, "$body$\n"),
        "<ul>\n<li>a\n\n<ul>\n<li>b</li>\n</ul></li>\n</ul>\n"
    );
}
