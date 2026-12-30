use super::*;

fn visual_xy(rendered: &Rendered, needle: &str) -> Option<(f64, f64)> {
    let mut stack = Vec::new();
    let mut offset_x = 0.0;
    for line in rendered.page(0).lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("q ") {
            stack.push(offset_x);
            if let Some(args) = rest.strip_suffix(" cm") {
                let nums: Vec<f64> = args
                    .split_whitespace()
                    .filter_map(|token| token.parse::<f64>().ok())
                    .collect();
                if let [1.0, 0.0, 0.0, 1.0, dx, _] = nums[..] {
                    offset_x += dx;
                }
            }
        } else if trimmed == "Q" {
            offset_x = stack.pop().unwrap_or(0.0);
        }
        if line.contains(needle)
            && let Some((before, _)) = line.split_once(" Td ")
        {
            let nums: Vec<f64> = before
                .split_whitespace()
                .rev()
                .take(2)
                .filter_map(|token| token.parse::<f64>().ok())
                .collect();
            if let [y, x] = nums[..] {
                return Some((offset_x + x, y));
            }
        }
    }
    None
}

fn container_column_width_doc() -> Vec<Block> {
    let words = [
        "ColAlpha",
        "ColBeta",
        "ColGamma",
        "ColDelta",
        "ColEpsilon",
        "ColZeta",
    ];
    let children = words.into_iter().map(para).collect();
    vec![Block::div(
        Attr::new("", vec!["cols".into()], vec![]),
        children,
    )]
}

fn container_column_span_doc() -> Vec<Block> {
    let mut children = vec![header(2, "", "SpanTitle")];
    for index in 1..=8 {
        children.push(para(&format!("SpanItem{index}")));
    }
    vec![Block::div(
        Attr::new("", vec!["cols".into()], vec![]),
        children,
    )]
}

fn container_flex_order_doc() -> Vec<Block> {
    let item = |class: &str, text: &str| {
        let classes = if class.is_empty() {
            Vec::new()
        } else {
            vec![class.into()]
        };
        Block::div(Attr::new("", classes, vec![]), vec![para(text)])
    };
    vec![
        Block::div(
            Attr::new("", vec!["rev".into()], vec![]),
            vec![item("", "RevFirst"), item("", "RevSecond")],
        ),
        Block::div(
            Attr::new("", vec!["ord".into()], vec![]),
            vec![item("", "OrdFirst"), item("late", "OrdSecond")],
        ),
    ]
}

fn container_flex_column_reverse_doc() -> Vec<Block> {
    vec![Block::div(
        Attr::new("", vec!["col".into()], vec![]),
        vec![
            Block::div(
                Attr::new("", vec!["card".into()], vec![]),
                vec![para("TopSource")],
            ),
            Block::div(
                Attr::new("", vec!["card".into()], vec![]),
                vec![para("BottomSource")],
            ),
        ],
    )]
}

fn container_flex_align_self_doc() -> Vec<Block> {
    let tall = Block::div(
        Attr::new("", vec!["card".into()], vec![]),
        vec![para("TallTop"), para("TallBottom")],
    );
    let low = Block::div(
        Attr::new("", vec!["card".into(), "low".into()], vec![]),
        vec![para("LowCell")],
    );
    vec![Block::div(
        Attr::new("", vec!["row".into()], vec![]),
        vec![tall, low],
    )]
}

fn container_flex_align_content_doc() -> Vec<Block> {
    let item =
        |text: &str| Block::div(Attr::new("", vec!["card".into()], vec![]), vec![para(text)]);
    vec![Block::div(
        Attr::new("", vec!["wrap".into()], vec![]),
        vec![item("WrapA"), item("WrapB"), item("WrapC"), item("WrapD")],
    )]
}

fn container_table_box_doc() -> Vec<Block> {
    let tall = Cell {
        content: vec![para("TallTop"), para("TallBottom")],
        ..Cell::default()
    };
    let low = Cell {
        content: vec![para("LowCell")],
        ..Cell::default()
    };
    table_with(2, vec![vec![tall, low]])
}

fn container_table_column_width_doc() -> Vec<Block> {
    table_with(2, vec![vec![cell("ShortCell"), cell("RightCell")]])
}

fn container_table_selectors_doc() -> Vec<Block> {
    let cell_attr = |class: Option<&str>, id: &str, text: &str| Cell {
        attr: Attr::new(
            id,
            class.map_or_else(Vec::new, |class| vec![class.into()]),
            vec![],
        ),
        content: vec![para(text)],
        ..Cell::default()
    };
    table_with(
        2,
        vec![
            vec![
                cell_attr(Some("total"), "", "Row1Total"),
                cell_attr(None, "special", "Row1Plain"),
            ],
            vec![
                cell_attr(None, "", "Row2Even"),
                cell_attr(None, "", "Row2EvenB"),
            ],
            vec![
                cell_attr(None, "", "Row3Odd"),
                cell_attr(None, "", "Row3OddB"),
            ],
        ],
    )
}

fn container_column_width_observe(rendered: &Rendered) -> String {
    match (
        visual_xy(rendered, "ColAlpha"),
        visual_xy(rendered, "ColDelta"),
    ) {
        (Some((ax, ay)), Some((dx, dy))) if dx > ax + 50.0 && (ay - dy).abs() < 2.0 => {
            "two-columns".into()
        }
        (Some((ax, _)), Some((dx, _))) => format!("x1={ax:.0},x2={dx:.0}"),
        _ => "missing".into(),
    }
}

fn container_column_span_observe(rendered: &Rendered) -> String {
    let Some((tx, ty)) = visual_xy(rendered, "SpanTitle") else {
        return "missing-title".into();
    };
    let Some((ax, ay)) = visual_xy(rendered, "SpanItem1") else {
        return "missing-items".into();
    };
    let Some((ex, ey)) = visual_xy(rendered, "SpanItem8") else {
        return "missing-right".into();
    };
    if (tx - ax).abs() < 1.0 && ty > ay + 4.0 && ex > ax + 40.0 && ey < ay {
        "spanned".into()
    } else {
        format!("title=({tx:.0},{ty:.0}),first=({ax:.0},{ay:.0}),last=({ex:.0},{ey:.0})")
    }
}

fn container_flex_order_observe(rendered: &Rendered) -> String {
    let rev = match (rendered.xy("RevFirst"), rendered.xy("RevSecond")) {
        (Some((ax, _)), Some((bx, _))) if bx + 10.0 < ax => "swapped",
        (Some(_), Some(_)) => "source",
        _ => "missing",
    };
    let ord = match (rendered.xy("OrdFirst"), rendered.xy("OrdSecond")) {
        (Some((ax, _)), Some((bx, _))) if bx + 10.0 < ax => "swapped",
        (Some(_), Some(_)) => "source",
        _ => "missing",
    };
    format!("reverse={rev},order={ord}")
}

fn container_flex_column_reverse_observe(rendered: &Rendered) -> String {
    match (rendered.xy("TopSource"), rendered.xy("BottomSource")) {
        (Some((ax, ay)), Some((bx, by))) if (ax - bx).abs() < 1.0 && by > ay + 2.0 => {
            "reversed".into()
        }
        (Some((ax, ay)), Some((bx, by))) => {
            format!("top=({ax:.0},{ay:.0}),bottom=({bx:.0},{by:.0})")
        }
        _ => "missing".into(),
    }
}

fn container_flex_align_self_observe(rendered: &Rendered) -> String {
    match (rendered.xy("TallTop"), rendered.xy("LowCell")) {
        (Some((_, ty)), Some((_, ly))) if ly + 4.0 < ty => "bottom".into(),
        (Some((_, ty)), Some((_, ly))) => format!("offset={:.0}", ty - ly),
        _ => "missing".into(),
    }
}

fn container_flex_align_content_observe(rendered: &Rendered) -> String {
    let Some((ax, ay)) = rendered.xy("WrapA") else {
        return "missing".into();
    };
    let Some((bx, by)) = rendered.xy("WrapB") else {
        return "missing".into();
    };
    let Some((cx, cy)) = rendered.xy("WrapC") else {
        return "missing".into();
    };
    let Some((dx, dy)) = rendered.xy("WrapD") else {
        return "missing".into();
    };
    if (ay - by).abs() < 1.0 && ax < bx && (cy - dy).abs() < 1.0 && cx < dx && ay > cy + 2.0 {
        "wrapped".into()
    } else {
        "other".into()
    }
}

fn container_table_box_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let font = page.contains("10 Tf");
    let fill = page.contains("1 1 0 rg");
    let border = page.contains("1 0 0 RG") && page.contains("2 w");
    let text_line = page.lines().find(|line| line.contains("TallTop"));
    let color = text_line.is_some_and(|line| line.contains("0 0 1 rg"));
    let padded = rendered.xy("TallTop").is_some_and(|(x, _)| x > 28.0);
    let wide = rendered.xy("LowCell").is_some_and(|(x, _)| x > 140.0);
    let valign = match (rendered.xy("TallTop"), rendered.xy("LowCell")) {
        (Some((_, ty)), Some((_, ly))) => ly + 4.0 < ty,
        _ => false,
    };
    format!(
        "font={font},color={color},fill={fill},border={border},padded={padded},wide={wide},valign={valign}"
    )
}

fn container_table_column_width_observe(rendered: &Rendered) -> String {
    match rendered.xy("RightCell") {
        Some((x, _)) if x > 150.0 => "wide-first".into(),
        Some((x, _)) => format!("x={x:.0}"),
        None => "missing".into(),
    }
}

fn container_table_selectors_observe(rendered: &Rendered) -> String {
    let page = rendered.page(0);
    let total_line = page.lines().find(|line| line.contains("Row1Total"));
    let class_font = total_line.is_some_and(|line| line.contains("12 Tf"));
    let class_color = total_line.is_some_and(|line| line.contains("0 0 1 rg"));
    let id_line = page.lines().find(|line| line.contains("Row1Plain"));
    let id_color = id_line.is_some_and(|line| line.contains("1 0 0 rg"));
    let even = page.contains("1 1 0 rg");
    let table_fill = page.contains("0 1 1 rg");
    let odd_line = page.lines().find(|line| line.contains("Row3Odd"));
    let odd_color = odd_line.is_some_and(|line| line.contains("0 0 0 rg"));
    format!(
        "class_font={class_font},class_color={class_color},id_color={id_color},even_fill={even},table_fill={table_fill},odd_color={odd_color}"
    )
}

pub(super) fn probes() -> Vec<Probe> {
    vec![
        Probe {
            id: "container-column-width",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                  .cols { column-width: 100pt; column-gap: 8pt; }",
            blocks: container_column_width_doc,
            observe: container_column_width_observe,
            expected: "two-columns",
        },
        Probe {
            id: "container-column-span",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                  .cols { columns: 2 100pt; column-gap: 8pt; } \
                  .cols h2 { column-span: all; font-size: 12pt; }",
            blocks: container_column_span_doc,
            observe: container_column_span_observe,
            expected: "spanned",
        },
        Probe {
            id: "container-flex-order",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                  .rev { display: flex; flex-direction: row-reverse; gap: 6pt; } \
                  .ord { display: flex; gap: 6pt; } .ord .late { order: -1; }",
            blocks: container_flex_order_doc,
            observe: container_flex_order_observe,
            expected: "reverse=swapped,order=swapped",
        },
        Probe {
            id: "container-flex-column-reverse",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                  .col { display: flex; flex-direction: column-reverse; gap: 4pt; }",
            blocks: container_flex_column_reverse_doc,
            observe: container_flex_column_reverse_observe,
            expected: "reversed",
        },
        Probe {
            id: "container-flex-align-self",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                  .row { display: flex; align-items: flex-start; gap: 8pt; } \
                  .low { align-self: flex-end; }",
            blocks: container_flex_align_self_doc,
            observe: container_flex_align_self_observe,
            expected: "bottom",
        },
        Probe {
            id: "container-flex-align-content",
            css: "@page { size: 300pt 420pt; margin: 30pt; } \
                  .wrap { display: flex; flex-wrap: wrap; align-content: space-between; gap: 4pt; } \
                  .card { flex: 1 1 100pt; }",
            blocks: container_flex_align_content_doc,
            observe: container_flex_align_content_observe,
            expected: "wrapped",
        },
        Probe {
            id: "container-table-box",
            css: "@page { size: 300pt 300pt; margin: 20pt; } \
                  table { width: 100%; border-collapse: collapse; } \
                  td { border: 2pt solid #ff0000; padding: 10pt; \
                       background-color: #ffff00; color: #0000ff; \
                       font-size: 10pt; vertical-align: bottom; }",
            blocks: container_table_box_doc,
            observe: container_table_box_observe,
            expected: "font=true,color=true,fill=true,border=true,padded=true,wide=true,valign=true",
        },
        Probe {
            id: "container-table-column-width",
            css: "@page { size: 300pt 300pt; margin: 20pt; }                   td { padding: 2pt; } td:first-child { width: 150pt; }",
            blocks: container_table_column_width_doc,
            observe: container_table_column_width_observe,
            expected: "wide-first",
        },
        Probe {
            id: "container-table-selectors",
            css: "@page { size: 300pt 300pt; margin: 20pt; } \
                  table { width: 100%; border-collapse: collapse; background-color: #00ffff; } \
                  td { padding: 2pt; color: #000000; font-size: 9pt; } \
                  td.total { color: #0000ff; font-size: 12pt; background-color: #00ff00; } \
                  td#special { color: #ff0000; } \
                  tbody tr:nth-child(even) td { background-color: #ffff00; }",
            blocks: container_table_selectors_doc,
            observe: container_table_selectors_observe,
            expected: "class_font=true,class_color=true,id_color=true,even_fill=true,table_fill=true,odd_color=true",
        },
    ]
}
