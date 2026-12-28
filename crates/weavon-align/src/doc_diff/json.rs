use weavon_ast::json::JsonWriter;

use super::{Change, ChangeType, DocDiff};

impl DocDiff {
    /// The JSON form of the diff. `indent` is the number of spaces of one
    /// level, and `None` writes one line.
    pub fn to_json(&self, indent: Option<usize>) -> String {
        let mut writer = indent.map_or_else(JsonWriter::new, JsonWriter::pretty);
        writer.object(|w| {
            w.field_str("schema", "weavon-doc-diff/1");
            w.field_bool("complete", self.complete);
            w.field_str("digest_a", &self.digest_a.to_string());
            w.field_str("digest_b", &self.digest_b.to_string());
            w.field_u64(
                "resemblance_percent",
                self.digest_a.resemblance_percent(&self.digest_b).into(),
            );
            w.field_u64(
                "overlap_percent",
                self.digest_a.overlap_percent(&self.digest_b).into(),
            );
            w.field("changes", |w| {
                w.array(|w| {
                    for change in &self.changes {
                        w.item(|w| write_change(w, change));
                    }
                });
            });
        });
        writer.into_string()
    }
}

fn write_change(w: &mut JsonWriter, change: &Change) {
    w.object(|w| {
        w.field_str("change_type", change.change_type.name());
        w.field_str("unit", change.unit.name());
        for (key, address) in [
            ("address_a", &change.address_a),
            ("address_b", &change.address_b),
        ] {
            let address = address.as_ref().map(ToString::to_string);
            w.field_opt_str(key, address.as_deref());
        }
        w.field_opt_str("old_text", change.old_text.as_deref());
        w.field_opt_str("new_text", change.new_text.as_deref());
        w.field_opt_str("section_a", change.section_a.as_deref());
        w.field_opt_str("section_b", change.section_b.as_deref());
        if change.change_type == ChangeType::Format {
            w.field_opt_str("format_a", change.format_a.as_deref());
            w.field_opt_str("format_b", change.format_b.as_deref());
        }
        if let Some(id) = change.move_id {
            w.field_u64("move_id", id.into());
        }
        if let Some(cell) = &change.cell {
            w.field("cell", |w| {
                w.object(|w| {
                    w.field_str("edit", cell.edit.name());
                    w.field_opt_str("old_formula", cell.old_formula.as_deref());
                    w.field_opt_str("new_formula", cell.new_formula.as_deref());
                });
            });
        }
    });
}
