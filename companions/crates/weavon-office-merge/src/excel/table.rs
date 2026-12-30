use super::*;

pub(super) struct Column {
    pub(super) token: String,
    pub(super) first: u32,
    pub(super) last: u32,
    pub(super) column: u32,
}
pub(super) fn columns(tree: &Block, tab: &Tab, f: &mut Fuel) -> Result<Vec<Column>> {
    let mut columns = vec![];
    for path in &tab.tables {
        let Some(bytes) = tree.by_key(path).and_then(|n| n.skin.binary.as_deref()) else {
            continue;
        };
        let doc = XmlDoc::parse(bytes, f)?;
        let root = doc
            .node(doc.root())
            .and_then(Node::element)
            .ok_or(Invalid)?;
        let Some(name) = root.attr("", "displayName") else {
            continue;
        };
        let Some((start, end)) = root.attr("", "ref").and_then(|s| s.split_once(':')) else {
            continue;
        };
        let a = CellPos::parse(start).ok_or(Invalid)?;
        let b = CellPos::parse(end).ok_or(Invalid)?;
        let first = a.row + u32::from(root.attr("", "headerRowCount") != Some("0"));
        let last = b
            .row
            .saturating_sub(u32::from(root.attr("", "totalsRowCount") == Some("1")));
        for (i, e) in doc
            .nodes()
            .iter()
            .filter_map(Node::element)
            .filter(|e| e.expanded.local == "tableColumn")
            .enumerate()
        {
            let Some(column) = e.attr("", "name") else {
                continue;
            };
            let escaped = column
                .replace("_x000a_", "\n")
                .replace("_x000A_", "\n")
                .replace('\'', "''")
                .replace('[', "'[")
                .replace(']', "']");
            let token = format!("{name}[[#This Row],[{escaped}]]");
            f.reserve(token.len() + size_of::<Column>())?;
            let column = a.col + u32::try_from(i).map_err(|_| Invalid)?;
            if column > b.col {
                return Err(uncertain());
            }
            columns.push(Column {
                token,
                first,
                last,
                column,
            });
        }
    }
    Ok(columns)
}
