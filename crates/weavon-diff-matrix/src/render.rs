use crate::{BudgetError, Edge, Edits, Error, Finding, Fuel, Matrix, Result, TimestampSource, Utc};
use alloc::string::String;
use core::fmt::{self, Display, Formatter, Write};
use weavon_base::BoundedBuf;

struct Sink<'a> {
    fuel: &'a mut Fuel,
    buf: BoundedBuf,
    error: Option<BudgetError>,
}

impl Write for Sink<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.fuel
            .step(s.len())
            .and_then(|()| self.buf.extend_from_slice(s.as_bytes(), self.fuel))
            .map_err(|e| {
                self.error = Some(e);
                fmt::Error
            })
    }
}

fn output(fuel: &mut Fuel, render: impl FnOnce(&mut Sink<'_>) -> fmt::Result) -> Result<String> {
    let mut sink = Sink {
        fuel,
        buf: BoundedBuf::new(),
        error: None,
    };
    render(&mut sink).map_err(|_| Error::Limit(sink.error.unwrap_or(BudgetError::Overflow)))?;
    String::from_utf8(sink.buf.into_vec()).map_err(|_| Error::InvalidMetadata)
}

impl Display for TimestampSource {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InternalModified => "InternalModified",
            Self::InternalCreated => "InternalCreated",
            Self::CallerFallback => "CallerFallback",
            Self::Absent => "Absent",
        })
    }
}

struct Quoted<'a>(&'a str);
impl Display for Quoted<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_char('"')?;
        for c in self.0.chars() {
            match c {
                '"' | '\\' => write!(f, "\\{c}")?,
                '\n' => f.write_str("\\n")?,
                '\r' => f.write_str("\\r")?,
                '\t' => f.write_str("\\t")?,
                '\u{8}' => f.write_str("\\b")?,
                '\u{c}' => f.write_str("\\f")?,
                c if c < ' ' => write!(f, "\\u{:04x}", c as u32)?,
                c => f.write_char(c)?,
            }
        }
        f.write_char('"')
    }
}

struct Stamp(Option<Utc>);
impl Display for Stamp {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if let Some(t) = self.0 {
            write!(f, r#""{t}""#)
        } else {
            f.write_str("null")
        }
    }
}

fn edits(w: &mut Sink<'_>, e: Edits) -> fmt::Result {
    write!(
        w,
        r#"{{"added":{},"changed":{},"deleted":{},"distance":{},"moved":{}}}"#,
        e.added, e.changed, e.deleted, e.distance, e.moved
    )
}

fn list<T>(
    w: &mut Sink<'_>,
    items: &[T],
    mut render: impl FnMut(&mut Sink<'_>, &T) -> fmt::Result,
) -> fmt::Result {
    w.write_char('[')?;
    for (i, item) in items.iter().enumerate() {
        if i != 0 {
            w.write_char(',')?;
        }
        render(w, item)?;
    }
    w.write_char(']')
}

fn edge(w: &mut Sink<'_>, e: &Edge) -> fmt::Result {
    write!(
        w,
        r#"{{"a":{},"b":{},"directed":{}}}"#,
        e.a, e.b, e.directed
    )
}

impl Finding {
    fn details(self) -> (&'static str, [Option<u8>; 4]) {
        use Finding::*;
        let one = |k, i| (k, [Some(i), None, None, None]);
        let two = |k, i, j| (k, [Some(i), Some(j), None, None]);
        match self {
            MissingModified(i) => one("missing_modified", i),
            UncertainDate(i) => one("uncertain_date", i),
            InvalidDate(i) => one("invalid_date", i),
            ConflictingMetadata(i) => one("conflicting_metadata", i),
            CreatedEqualsModified(i) => one("created_equals_modified", i),
            ModifiedBeforeCreation(i) => one("modified_before_creation", i),
            ParentTie(i) => one("parent_tie", i),
            TimestampTie(i, j) => two("timestamp_tie", i, j),
            IdenticalContentDifferentDates(i, j) => two("identical_content_different_dates", i, j),
            Inversion {
                middle,
                left,
                right,
            } => ("inversion", [Some(middle), Some(left), Some(right), None]),
            Fork {
                base,
                left,
                right,
                join,
            } => ("fork", [Some(base), Some(left), Some(right), join]),
        }
    }
}

fn finding(w: &mut Sink<'_>, issue: &Finding) -> fmt::Result {
    let (kind, ids) = issue.details();
    w.write_str(r#"{"documents":["#)?;
    for (i, id) in ids.into_iter().flatten().enumerate() {
        if i > 0 {
            w.write_char(',')?;
        }
        write!(w, "{id}")?;
    }
    write!(w, r#"],"kind":"{kind}"}}"#)
}

fn csv_label(w: &mut Sink<'_>, label: &str) -> fmt::Result {
    w.write_char('"')?;
    for c in label.chars() {
        if c == '"' {
            w.write_char('"')?;
        }
        w.write_char(c)?;
    }
    w.write_char('"')
}

fn md_label(w: &mut Sink<'_>, label: &str) -> fmt::Result {
    for c in label.chars() {
        match c {
            '&' => w.write_str("&amp;")?,
            '<' => w.write_str("&lt;")?,
            '>' => w.write_str("&gt;")?,
            '|' | '\\' | '*' | '_' | '~' | '[' | ']' | '`' | '!' | '$' => {
                write!(w, "&#{};", c as u32)?
            }
            c if c.is_control() => w.write_char(' ')?,
            c => w.write_char(c)?,
        }
    }
    Ok(())
}

impl Matrix<'_> {
    /// Compact UTF-8 JSON with lexicographically sorted object keys.
    pub fn json(&self, fuel: &mut Fuel) -> Result<String> {
        output(fuel, |w| {
            w.write_str(r#"{"candidates":"#)?;
            list(w, &self.lineage.candidates, edge)?;
            w.write_str(r#","chronology":"#)?;
            list(w, &self.lineage.chronology, |w, id| write!(w, "{id}"))?;
            w.write_str(r#","documents":"#)?;
            list(w, &self.versions, |w, v| {
                let d = v.dates;
                let (time, source) = d.selected();
                write!(
                    w,
                    r#"{{"cluster":{},"created":{},"digest":"{}","label":{},"modified":{},"outlier":{},"representative":{},"source":"{}","utc":{}}}"#,
                    v.cluster,
                    Stamp(d.created),
                    v.digest,
                    Quoted(v.label),
                    Stamp(d.modified),
                    v.outlier,
                    v.representative,
                    source,
                    Stamp(time)
                )
            })?;
            w.write_str(r#","findings":"#)?;
            list(w, &self.lineage.findings, finding)?;
            w.write_str(r#","pairs":"#)?;
            list(w, &self.pairs, |w, p| {
                write!(w, r#"{{"a":{},"b":{},"blocks":"#, p.a, p.b)?;
                edits(w, p.score.blocks)?;
                write!(
                    w,
                    r#","exact":{},"near":{},"similarity_bp":{},"words":"#,
                    p.score.exact, p.near, p.score.similarity_bp
                )?;
                edits(w, p.score.words)?;
                w.write_char('}')
            })?;
            w.write_str(r#","schema":"weavon.diff_matrix","tree":"#)?;
            list(w, &self.lineage.tree, edge)?;
            w.write_str(r#","version":1}"#)
        })
    }

    /// RFC 4180 matrix with one row per file. Scores use basis points.
    pub fn csv(&self, fuel: &mut Fuel) -> Result<String> {
        output(fuel, |w| {
            w.write_str("document,utc,source")?;
            for v in &self.versions {
                w.write_char(',')?;
                csv_label(w, v.label)?;
            }
            w.write_str("\r\n")?;
            for (i, v) in self.versions.iter().enumerate() {
                let (time, source) = v.dates.selected();
                csv_label(w, v.label)?;
                w.write_char(',')?;
                if let Some(t) = time {
                    write!(w, "{t}")?;
                }
                write!(w, ",{source}")?;
                for j in 0..self.versions.len() {
                    write!(w, ",{}", self.score(i, j).ok_or(fmt::Error)?.similarity_bp)?;
                }
                w.write_str("\r\n")?;
            }
            Ok(())
        })
    }

    /// Display scores in basis points. The numbered columns use document IDs.
    pub fn markdown(&self, fuel: &mut Fuel) -> Result<String> {
        output(fuel, |w| {
            w.write_str("| ID | Document | UTC | Source |")?;
            for i in 0..self.versions.len() {
                write!(w, " {i:>5} |")?;
            }
            w.write_str("\n| --: | :--- | :--- | :--- |")?;
            for _ in &self.versions {
                w.write_str(" ----: |")?;
            }
            w.write_char('\n')?;
            for (i, v) in self.versions.iter().enumerate() {
                let (time, source) = v.dates.selected();
                write!(w, "| {i:>2} | ")?;
                md_label(w, v.label)?;
                w.write_str(" | ")?;
                if let Some(t) = time {
                    write!(w, "{t}")?;
                }
                write!(w, " | {source} |")?;
                for j in 0..self.versions.len() {
                    write!(
                        w,
                        " {:>5} |",
                        self.score(i, j).ok_or(fmt::Error)?.similarity_bp
                    )?;
                }
                w.write_char('\n')?;
            }
            if !self.lineage.findings.is_empty() {
                w.write_str("\nFindings by document ID\n\n")?;
                for item in &self.lineage.findings {
                    let (kind, ids) = item.details();
                    write!(w, "* `{kind}`")?;
                    for i in ids.into_iter().flatten() {
                        write!(w, " {i}")?;
                    }
                    w.write_char('\n')?;
                }
            }
            Ok(())
        })
    }
}
