use super::{Class, MathNode, Speaker};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Matrix,
    Determinant,
    Cases,
    Lines,
    Table,
}

impl Kind {
    pub(super) fn of(rows: &[MathNode]) -> Self {
        let has_relation = |cell: &MathNode| {
            let first = contents(cell).first();
            first.and_then(MathNode::operator_class) == Some(Class::Relation)
        };
        let is_single = rows.iter().all(|row| contents(row).len() <= 1);
        let is_aligned = rows
            .iter()
            .any(|row| contents(row).iter().skip(1).any(has_relation));
        if is_single || is_aligned {
            Self::Lines
        } else {
            Self::Table
        }
    }
}

fn contents(node: &MathNode) -> &[MathNode] {
    match node.without_intent() {
        MathNode::Mtr(nodes) | MathNode::Mtd(nodes) => nodes,
        _ => std::slice::from_ref(node),
    }
}

impl Speaker {
    pub(super) fn table(&mut self, rows: &[MathNode], kind: Kind) {
        let columns = rows.iter().map(|row| contents(row).len()).max();
        let columns = columns.unwrap_or_default();
        let count = rows.len();
        let (start, line, end) = match kind {
            Kind::Matrix => (format!("{count} by {columns} matrix"), "row", "end matrix"),
            Kind::Determinant => {
                let start = format!("determinant of {count} by {columns} matrix");
                (start, "row", "end determinant")
            }
            Kind::Table => (format!("{count} by {columns} table"), "row", "end table"),
            Kind::Cases if count == 1 => ("1 case".to_owned(), "case", "end cases"),
            Kind::Cases => (format!("{count} cases"), "case", "end cases"),
            Kind::Lines if count == 1 => ("1 line".to_owned(), "line", "end lines"),
            Kind::Lines => (format!("{count} lines"), "line", "end lines"),
        };
        self.word(&start);
        for (index, row) in (1..).zip(rows) {
            self.pause(';');
            self.word(&format!("{line} {index}"));
            if matches!(kind, Kind::Cases | Kind::Lines) {
                self.out.push(':');
                self.line(contents(row));
            } else {
                self.out.push(',');
                self.cells(contents(row));
            }
        }
        self.pause(';');
        self.word(end);
    }

    fn cells(&mut self, cells: &[MathNode]) {
        if cells.is_empty() {
            self.word("blank");
        }
        for (index, cell) in (1..).zip(cells) {
            if index > 1 {
                self.pause(';');
            }
            self.word(&format!("column {index}:"));
            match contents(cell) {
                [] => self.word("blank"),
                body => self.row(body),
            }
        }
    }

    fn line(&mut self, cells: &[MathNode]) {
        if cells.iter().all(|cell| contents(cell).is_empty()) {
            self.word("blank");
            return;
        }
        for cell in cells {
            let body = contents(cell);
            let continues = matches!(
                body.first().and_then(MathNode::operator_class),
                Some(Class::Relation | Class::Binary)
            );
            if !body.is_empty() && !continues {
                self.pause(',');
            }
            self.row(body);
        }
    }
}
