use super::*;
use std::{collections::BTreeSet, sync::LazyLock};
use weavon_accessible_math::speech::EnglishSpeech;

/// An inline and a displayed formula, each with its markup and its speech.
static MATH: LazyLock<[(MathNode, String, String); 2]> = LazyLock::new(|| {
    [Display::Inline, Display::Block].map(|display| {
        let body = vec![MathNode::mi("x")];
        let tree = MathNode::Math { display, body };
        let (markup, speech) = (tree.to_mathml(), EnglishSpeech.words(&tree));
        (tree, markup, speech)
    })
});

/// Places each live token. A note or a float has its own lines, and a token
/// without `Join` has a space before it.
fn lay_out<'a>(events: &[Meaning<'a>]) -> Vec<Mark<'a>> {
    let mut discarded = BTreeSet::new();
    let mut joined = BTreeSet::new();
    for e in events {
        match e {
            Discard(id) => discarded.insert(*id),
            Join(id) => joined.insert(*id),
            _ => continue,
        };
    }
    let mut lines = 0.;
    let mut line = || {
        lines += 1.;
        (72., 780. - 12. * lines)
    };
    let mut flows = vec![line()];
    let mut groups = Vec::new();
    let mut hidden = 0;
    let mut marks = Vec::new();
    for e in events {
        let (id, shape, actual, alt) = match *e {
            Open(id, role, _) => {
                let gone = discarded.contains(&id);
                hidden += u32::from(gone);
                let flow = matches!(role, Role::Footnote | Role::Float);
                if flow {
                    flows.push(line());
                }
                groups.push((gone, flow));
                if role != Role::Figure {
                    continue;
                }
                (id, Shape::Fill(12., 9.), ALT, Some(ALT))
            }
            Close(_) => {
                let (gone, flow) = groups.pop().unwrap();
                hidden -= u32::from(gone);
                if flow {
                    flows.pop();
                }
                continue;
            }
            Word(id, s, _) => (id, Shape::Text(s, 10.), s, None),
            Formula(id, MathView::Executed { tree, .. }, _) => {
                let known = MATH.iter().find(|(known, ..)| known == tree).unwrap();
                (id, Shape::Text("x", 10.), &known.1[..], Some(&known.2[..]))
            }
            _ => continue,
        };
        if hidden > 0 || discarded.contains(&id) {
            continue;
        }
        let at = flows.last_mut().unwrap();
        if at.0 > 480. {
            *at = line();
        }
        if !joined.contains(&id) {
            at.0 += 3.3;
        }
        marks.push(Mark {
            y: at.1,
            shape,
            actual,
            alt,
            ..text(id, marks.len() as u64, at.0, "")
        });
        at.0 += match shape {
            Shape::Text(s, _) => s.len() as f64 * ADVANCE,
            Shape::Fill(w, _) => w,
        };
    }
    marks
}

#[test]
fn f06_lifted_and_split_groups_keep_every_token_in_order() {
    use Role::*;
    let block = &MATH[1].0;
    let g = |id, role| Open(id, role, O);
    let w = |id, s| Word(id, s, O);
    for (inner, expected) in [
        (
            vec![w(3, "a"), g(4, Footnote), w(5, "n"), Close(4), w(6, "b")],
            "<p id=\"g2\"><span id=\"t3\">a</span> <span id=\"t6\">b</span></p>\
             <aside id=\"g4\" role=\"doc-footnote\"><span id=\"t5\">n</span></aside>",
        ),
        (
            vec![
                w(3, "a"),
                g(4, Equation),
                formula(5, block),
                Close(4),
                w(6, "b"),
            ],
            "<div id=\"g2\"><p><span id=\"t3\">a</span></p><div id=\"g4\">MATH</div>\
             <p><span id=\"t6\">b</span></p></div>",
        ),
        (
            vec![
                w(3, "a"),
                g(4, List),
                g(5, ListItem),
                w(6, "b"),
                Close(5),
                Close(4),
            ],
            "<div id=\"g2\"><p><span id=\"t3\">a</span></p>\
             <ul id=\"g4\"><li id=\"g5\"><span id=\"t6\">b</span></li></ul></div>",
        ),
        (
            vec![
                w(3, "a"),
                g(4, Role::Box),
                g(5, Role::Box),
                w(6, "b"),
                Close(5),
                Close(4),
            ],
            "<p id=\"g2\"><span id=\"t3\">a</span><span id=\"g4\"><span id=\"g5\"> \
             <span id=\"t6\">b</span></span></span></p>",
        ),
        (
            vec![
                w(3, "a"),
                g(4, Float),
                g(5, Caption),
                w(6, "c"),
                Close(5),
                Close(4),
                w(7, "b"),
            ],
            "<p id=\"g2\"><span id=\"t3\">a</span> <span id=\"t7\">b</span></p>\
             <figure id=\"g4\"><figcaption id=\"g5\"><span id=\"t6\">c</span></figcaption></figure>",
        ),
    ] {
        let events = [&[DOC, g(2, Paragraph)], &inner[..], &[Close(2), END]].concat();
        let (_, pair) = publish_page(&events, &lay_out(&events)).unwrap();
        let html = body(&pair);
        let html = html.strip_prefix("<article id=\"g1\">").unwrap();
        let mut html = html.strip_suffix("</article>").unwrap().to_owned();
        if let Some((before, rest)) = html.split_once("<math") {
            html = format!("{before}MATH{}", rest.split_once("</math>").unwrap().1);
        }
        assert_eq!(html, expected);
    }
}

#[test]
fn f06_nesting_that_has_no_html_form_is_refused() {
    use Role::*;
    for (outer, inner) in [
        (Paragraph, Paragraph),
        (Paragraph, Section(1)),
        (Section(2), Section(1)),
        (Section(1), Section(7)),
        (List, Paragraph),
        (Table, TableRow),
        (Paragraph, TableCell),
        (Paragraph, Caption),
        (Title, List),
        (Author, Bibliography),
    ] {
        let events = [
            DOC,
            Open(2, outer, O),
            Open(3, inner, O),
            Close(3),
            Close(2),
            END,
        ];
        assert_eq!(
            outcome(&events, &[]),
            Err(Error::InvalidStructure),
            "{inner:?} in {outer:?}"
        );
    }
    let text_in_a_list = [DOC, Open(2, List, O), Word(3, "x", O), Close(2), END];
    assert_eq!(
        outcome(&text_in_a_list, &[text(3, 0, 72., "x")]),
        Err(Error::InvalidStructure)
    );
}

#[test]
fn f07_a_float_in_a_heading_leaves_it_with_its_own_role() {
    let events = [
        DOC,
        Open(2, Role::Section(1), O),
        Word(3, "Head", O),
        Open(4, Role::Box, O),
        Open(5, Role::Float, O),
        Word(6, "Float", O),
        Close(5),
        Close(4),
        Close(2),
        END,
    ];
    let (_, pair) = publish_page(&events, &lay_out(&events)).unwrap();
    assert!(body(&pair).contains("</h1><aside id=\"g5\"><span id=\"t6\">Float</span></aside>"));
    let owners = std::str::from_utf8(&pair.owner_inventory).unwrap();
    assert!(owners.starts_with("mark-0\t3\t1\ta_0\theading\nmark-1\t6\t1\ta_1\tbody_text\n"));
}

#[test]
fn f13_a_table_has_valid_parts_for_each_row_and_caption_order() {
    use Role::*;
    let rows = |id, part| {
        vec![
            Open(id, part, O),
            Open(id + 1, TableRow, O),
            Open(id + 2, TableCell, O),
            Word(id + 3, "x", O),
            Close(id + 2),
            Close(id + 1),
            Close(id),
        ]
    };
    let caption = vec![Open(50, Caption, O), Word(51, "c", O), Close(50)];
    let table = |parts: &[Vec<Meaning<'static>>]| {
        let inner = parts.concat();
        let events = [&[DOC, Open(2, Table, O)], &inner[..], &[Close(2), END]].concat();
        publish_page(&events, &lay_out(&events)).map(|(_, p)| body(&p).to_owned())
    };
    let (header, data) = (rows(10, TableHeader), rows(20, TableBody));
    let above = table(&[caption.clone(), header.clone(), data.clone()]).unwrap();
    assert!(above.contains("<table id=\"g2\"><caption id=\"g50\">"));
    assert!(above.contains("</caption><thead id=\"g10\"><tr id=\"g11\"><th"));
    let below = table(&[data.clone(), rows(30, TableHeader), caption.clone()]).unwrap();
    assert!(below.contains("<figure id=\"g2\"><table><tbody id=\"g20\">"));
    assert!(below.contains("<tbody id=\"g30\"><tr id=\"g31\"><th"));
    assert!(below.contains(
        "</table><figcaption id=\"g50\"><span id=\"t51\">c</span></figcaption></figure>"
    ));
    let between = table(&[header, caption, data]);
    assert_eq!(between, Err(Error::InvalidStructure));
}

/// A small generator with a fixed seed, so each run has the same documents.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

struct Draft<'a> {
    random: Random,
    names: &'a [String],
    events: Vec<Meaning<'a>>,
    labels: Vec<u64>,
    words: Vec<u64>,
    next: u64,
}

impl Draft<'_> {
    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn token(&mut self) {
        let id = self.id();
        match self.random.below(6) {
            0 => self.events.push(formula(id, &MATH[0].0)),
            1 => self.events.push(formula(id, &MATH[1].0)),
            _ => {
                self.events.push(Word(id, "word", O));
                self.words.push(id);
            }
        }
        if self.random.one_in(4) {
            self.events.push(Join(id));
        }
    }

    fn group(&mut self, role: Role, depth: usize) {
        use Role::*;
        const ANY: &[Role] = &[
            Paragraph,
            Paragraph,
            List,
            OrderedList,
            Table,
            Figure,
            Footnote,
            Float,
            Equation,
            Box,
            Box,
            Abstract,
            Columns(2),
            Title,
            Author,
            Section(3),
            Section(4),
            Bibliography,
        ];
        const NARROW: &[Role] = &[
            Footnote, Footnote, Box, Box, Figure, Equation, List, Table, Float,
        ];
        let id = self.id();
        self.events.push(Open(id, role, O));
        if self.random.one_in(2) {
            self.events.push(Label(id, &self.names[id as usize]));
            self.labels.push(id);
        }
        if role == Figure {
            self.events.push(FigureAlt(id, ALT, O));
            self.events.push(FigureImage(id, "square.png", PNG));
        }
        let (words, labels) = (self.words.len(), self.labels.len());
        for _ in 0..1 + self.random.below(4) {
            let children = match role {
                List | OrderedList => &[ListItem][..],
                Bibliography => &[BibItem],
                Table => &[TableBody, TableBody, TableHeader, Caption],
                TableHeader | TableBody => &[TableRow],
                TableRow => &[TableCell],
                Float | Box | Figure if self.random.one_in(4) => &[Caption],
                Paragraph | Author | Title | Caption | TableCell | Equation => NARROW,
                _ => ANY,
            };
            let only_groups = matches!(
                role,
                List | OrderedList | Bibliography | Table | TableHeader | TableBody | TableRow
            );
            if !only_groups && (depth == 0 || self.random.one_in(2)) {
                self.token();
            } else if depth > 0 {
                let child = children[self.random.below(children.len())];
                self.group(child, depth - 1);
            }
        }
        self.events.push(Close(id));
        if self.random.one_in(20) {
            self.events.push(Discard(id));
            self.words.truncate(words);
            self.labels.truncate(labels);
            self.labels.retain(|label| *label != id);
        }
    }
}

/// The content rules of the HTML standard for the elements that the projector writes.
fn nesting_fault(html: &str) -> Option<String> {
    const PHRASING: &[&str] = &["span", "a", "img", "math"];
    const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];
    let mut stack: Vec<(&str, Vec<&str>)> = vec![("body", Vec::new())];
    let mut parts = html.split('<').skip(1);
    while let Some(part) = parts.next() {
        let (tag, text) = part.split_once('>').unwrap();
        if tag.starts_with('/') {
            let (name, children) = stack.pop().unwrap();
            let at = children.iter().position(|c| *c == "figcaption");
            if at.is_some_and(|n| n > 0 && n + 1 < children.len())
                || children.iter().filter(|c| **c == "figcaption").count() > 1
            {
                return Some(format!("figcaption between {children:?} of {name}"));
            }
        } else {
            let name = tag.split([' ', '/']).next().unwrap();
            let parent = stack.last().unwrap().0;
            let inside = |names: &[&str]| stack.iter().any(|(n, _)| names.contains(n));
            let line_only = ["p", "span", "a"].contains(&parent) || HEADINGS.contains(&parent);
            let permitted = match parent {
                "ul" | "ol" => name == "li",
                "table" => ["caption", "thead", "tbody"].contains(&name),
                "thead" | "tbody" => name == "tr",
                "tr" => ["td", "th"].contains(&name),
                _ => match name {
                    "li" | "caption" | "thead" | "tbody" | "tr" | "td" | "th" => false,
                    "figcaption" => parent == "figure",
                    _ => !line_only || PHRASING.contains(&name),
                },
            };
            let last = stack.last().unwrap().1.last().copied();
            let late = name == "caption" && last.is_some()
                || name == "thead" && !matches!(last, None | Some("caption"));
            let sectioning =
                ["aside", "section", "article"].contains(&name) || HEADINGS.contains(&name);
            if !permitted
                || late
                || name == "a" && inside(&["a"])
                || name == "table" && inside(&["caption"])
                || sectioning && inside(&["th"])
            {
                return Some(format!("{name} in {parent}"));
            }
            stack.last_mut().unwrap().1.push(name);
            if name == "math" {
                parts.find(|part| part.starts_with("/math>")).unwrap();
            } else if !tag.ends_with('/') {
                stack.push((name, Vec::new()));
            }
        }
        let holder = stack.last().unwrap().0;
        if !text.trim().is_empty()
            && ["ul", "ol", "table", "thead", "tbody", "tr"].contains(&holder)
        {
            return Some(format!("text in {holder}"));
        }
    }
    None
}

#[test]
fn f06_f07_f13_random_nesting_gives_valid_html_that_the_checker_accepts() {
    let names: Vec<_> = (0..4096).map(|n| format!("label-{n}")).collect();
    let mut published = 0;
    let mut linked = 0;
    for seed in 0..600 {
        let mut draft = Draft {
            random: Random(seed),
            names: &names,
            events: Vec::new(),
            labels: Vec::new(),
            words: Vec::new(),
            next: 0,
        };
        draft.group(Role::Document, 4);
        let Some(Close(1)) = draft.events.pop() else {
            continue;
        };
        for word in std::mem::take(&mut draft.words) {
            for _ in 0..draft.random.below(3) {
                if !draft.labels.is_empty() {
                    let label = draft.labels[draft.random.below(draft.labels.len())];
                    draft.events.push(Reference(word, &names[label as usize]));
                }
            }
        }
        draft.events.push(END);
        match publish_page(&draft.events, &lay_out(&draft.events)) {
            Ok((_, pair)) => {
                assert_eq!(nesting_fault(body(&pair)), None, "seed {seed}");
                published += 1;
                linked += body(&pair).matches("doc-backlink").count();
            }
            Err(e) => assert_eq!(e, Error::InvalidStructure, "seed {seed}"),
        }
    }
    println!("{published} published with {linked} backlinks");
    assert!(published >= 150 && linked >= 150);
}
