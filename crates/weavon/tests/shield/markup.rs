use std::fmt::Write as _;

use crate::content::Body;
use crate::fixture::{escape_latex, escape_rtf, escape_xml};

pub(crate) fn plain(body: &Body, inject: &str) -> String {
    let mut out = format!("{}\n\n", body.title);
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        let _ = write!(out, "{paragraph}\n\n");
        if i == 0 && !inject.is_empty() {
            let _ = write!(out, "{inject}\n\n");
        }
    }
    for row in body.table {
        let _ = writeln!(out, "{}", row.join("\t"));
    }
    out
}

pub(crate) fn html(body: &Body, head: &str, inject: &str) -> String {
    let dir = if body.rtl() { " dir=\"rtl\"" } else { "" };
    let title = escape_xml(body.title);
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"{}\"{dir}>\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n{head}</head>\n<body>\n<main id=\"main\">\n<h1>{title}</h1>\n",
        body.lang
    );
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        let _ = writeln!(out, "<p>{}</p>", escape_xml(paragraph));
        if i == 0 && !inject.is_empty() {
            let _ = writeln!(out, "{inject}");
        }
    }
    if let Some((head_row, rows)) = body.table.split_first() {
        out.push_str("<table>\n<thead><tr>");
        for cell in *head_row {
            let _ = write!(out, "<th>{}</th>", escape_xml(cell));
        }
        out.push_str("</tr></thead>\n<tbody>\n");
        for row in rows {
            out.push_str("<tr>");
            for cell in *row {
                let _ = write!(out, "<td>{}</td>", escape_xml(cell));
            }
            out.push_str("</tr>\n");
        }
        out.push_str("</tbody>\n</table>\n");
    }
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

pub(crate) fn markdown(body: &Body, inject: &str) -> String {
    let mut out = format!("# {}\n\n", body.title);
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        let _ = write!(out, "{paragraph}\n\n");
        if i == 0 && !inject.is_empty() {
            let _ = write!(out, "{inject}\n\n");
        }
    }
    if let Some((head_row, rows)) = body.table.split_first() {
        let _ = writeln!(out, "| {} |", head_row.join(" | "));
        let _ = writeln!(out, "|{}", " --- |".repeat(head_row.len()));
        for row in rows {
            let _ = writeln!(out, "| {} |", row.join(" | "));
        }
    }
    out
}

pub(crate) fn latex(body: &Body, preamble: &str, inject: &str) -> String {
    let mut out = format!(
        "\\documentclass{{article}}\n\\usepackage[T1]{{fontenc}}\n\\usepackage{{xcolor}}\n{preamble}\\begin{{document}}\n\\section*{{{}}}\n\n",
        escape_latex(body.title)
    );
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        let _ = write!(out, "{}\n\n", escape_latex(paragraph));
        if i == 0 && !inject.is_empty() {
            let _ = write!(out, "{inject}\n\n");
        }
    }
    if let Some(first) = body.table.first() {
        let _ = writeln!(out, "\\begin{{tabular}}{{{}}}", "l".repeat(first.len()));
        for row in body.table {
            let cells: Vec<String> = row.iter().map(|cell| escape_latex(cell)).collect();
            let _ = writeln!(out, "{} \\\\", cells.join(" & "));
        }
        out.push_str("\\end{tabular}\n\n");
    }
    out.push_str("\\end{document}\n");
    out
}

fn rows_as_items(body: &Body, bullet: &str) -> String {
    body.table
        .iter()
        .map(|row| format!("{bullet} {}\n", row.join(", ")))
        .collect()
}

fn light(heading: String, body: &Body, inject: &str, bullet: &str) -> String {
    let mut out = heading;
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        let _ = write!(out, "{paragraph}\n\n");
        if i == 0 && !inject.is_empty() {
            let _ = write!(out, "{inject}\n\n");
        }
    }
    out.push_str(&rows_as_items(body, bullet));
    out
}

pub(crate) fn rst(body: &Body, inject: &str) -> String {
    let rule = "=".repeat(body.title.chars().count() * 2);
    light(
        format!("{rule}\n{}\n{rule}\n\n", body.title),
        body,
        inject,
        "-",
    )
}

pub(crate) fn asciidoc(body: &Body, inject: &str) -> String {
    light(format!("= {}\n\n", body.title), body, inject, "*")
}

pub(crate) fn org(body: &Body, inject: &str) -> String {
    light(
        format!(
            "#+TITLE: {}\n#+LANGUAGE: {}\n\n* {}\n\n",
            body.title, body.lang, body.title
        ),
        body,
        inject,
        "-",
    )
}

pub(crate) fn rtf(body: &Body, inject: &str) -> String {
    let mut out = format!(
        "{{\\rtf1\\ansi\\ansicpg1252\\deff0{{\\fonttbl{{\\f0\\fswiss Helvetica;}}}}{{\\colortbl;\\red0\\green0\\blue0;}}\n\\f0\\fs22 {{\\b {}}}\\par\n",
        escape_rtf(body.title)
    );
    for (i, paragraph) in body.paragraphs.iter().enumerate() {
        let _ = writeln!(out, "{}\\par", escape_rtf(paragraph));
        if i == 0 && !inject.is_empty() {
            let _ = writeln!(out, "{inject}");
        }
    }
    for row in body.table {
        let cells: Vec<String> = row.iter().map(|cell| escape_rtf(cell)).collect();
        let _ = writeln!(out, "{}\\par", cells.join("\\tab "));
    }
    out.push('}');
    out.push('\n');
    out
}
