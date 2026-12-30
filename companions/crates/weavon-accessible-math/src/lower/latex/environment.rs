use super::{MathNode, Parser, Problem, SourceError, Stop, Token, fail};

const TABLE_AND_ROW_DEPTH: usize = 2;

enum Frame {
    Fences(&'static str, &'static str),
    Lines,
}

fn frame(name: &str) -> Option<Frame> {
    Some(match name.trim_end_matches('*') {
        "matrix" | "smallmatrix" | "array" | "subarray" => Frame::Fences("", ""),
        "pmatrix" | "psmallmatrix" => Frame::Fences("(", ")"),
        "bmatrix" | "bsmallmatrix" => Frame::Fences("[", "]"),
        "Bmatrix" | "Bsmallmatrix" => Frame::Fences("{", "}"),
        "vmatrix" | "vsmallmatrix" => Frame::Fences("|", "|"),
        "Vmatrix" | "Vsmallmatrix" => Frame::Fences("‖", "‖"),
        "cases" | "dcases" => Frame::Fences("{", ""),
        "rcases" | "drcases" => Frame::Fences("", "}"),
        "align" | "aligned" | "alignat" | "alignedat" | "flalign" | "split" | "gather"
        | "gathered" | "multline" | "multlined" | "equation" | "eqnarray" | "displaymath"
        | "math" => Frame::Lines,
        _ => return None,
    })
}

impl Parser<'_> {
    pub(super) fn environment(&mut self) -> Result<MathNode, SourceError> {
        self.skip_space();
        let start = self.offset;
        let name = self.raw_group()?.trim();
        let Some(frame) = frame(name) else {
            return fail(start, Problem::UnsupportedEnvironment(name.to_owned()));
        };
        if self.rest().starts_with('[') {
            self.optional()?;
        }
        if matches!(
            name,
            "array" | "subarray" | "alignat" | "alignat*" | "alignedat"
        ) {
            self.raw_group()?;
        }
        let rows = self.table_rows()?;
        self.require(Token::Command("end"), "`\\end`")?;
        self.skip_space();
        let end = self.offset;
        let closing = self.raw_group()?.trim();
        if closing != name {
            return fail(
                end,
                Problem::MismatchedTag {
                    open: name.to_owned(),
                    close: closing.to_owned(),
                },
            );
        }
        Ok(match frame {
            Frame::Lines => MathNode::Mrow(lines(rows)),
            Frame::Fences(open, close) => {
                MathNode::Mrow(vec![MathNode::mo(open), table(rows), MathNode::mo(close)])
            }
        })
    }

    pub(super) fn substack(&mut self) -> Result<MathNode, SourceError> {
        self.require(Token::Open, "`{`")?;
        let rows = self.table_rows()?;
        self.require(Token::Close, "`}`")?;
        Ok(table(rows))
    }

    fn table_rows(&mut self) -> Result<Vec<Vec<Vec<MathNode>>>, SourceError> {
        self.depth += TABLE_AND_ROW_DEPTH;
        let rows = self.rows();
        self.depth -= TABLE_AND_ROW_DEPTH;
        rows
    }

    pub(super) fn rows(&mut self) -> Result<Vec<Vec<Vec<MathNode>>>, SourceError> {
        let mut rows = Vec::new();
        let mut cells = Vec::new();
        loop {
            while self.take(Token::Command("hline")) {}
            cells.push(self.row(Stop::Token)?);
            match self.peek() {
                Token::Align => {
                    self.next();
                }
                Token::Command("\\" | "cr" | "tabularnewline") => {
                    self.next();
                    rows.push(std::mem::take(&mut cells));
                    if self.rest().starts_with('*') {
                        self.offset += 1;
                    }
                    if self.rest().starts_with('[') {
                        self.row_space();
                    }
                }
                _ => break,
            }
        }
        if cells.iter().any(|cell| !cell.is_empty()) || cells.len() > 1 {
            rows.push(cells);
        }
        Ok(rows)
    }

    fn row_space(&mut self) {
        let is_length = |text: &str| {
            text.starts_with(|ch: char| ch.is_ascii_digit() || matches!(ch, '-' | '+' | '.' | '\\'))
                && text.ends_with(|ch: char| ch.is_ascii_alphabetic())
        };
        if let Some((length, _)) = self.rest().split_once(']')
            && is_length(length.trim_start_matches('[').trim())
        {
            self.offset += length.len() + 1;
        }
    }
}

pub(super) fn lines(rows: Vec<Vec<Vec<MathNode>>>) -> Vec<MathNode> {
    if rows.len() > 1 {
        vec![table(rows)]
    } else {
        rows.into_iter().flatten().flatten().collect()
    }
}

fn table(rows: Vec<Vec<Vec<MathNode>>>) -> MathNode {
    let cells = |row: Vec<Vec<MathNode>>| row.into_iter().map(MathNode::Mtd).collect();
    MathNode::Mtable(
        rows.into_iter()
            .map(|row| MathNode::Mtr(cells(row)))
            .collect(),
    )
}
