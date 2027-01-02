use super::{Editor, Error, Result, Row, fuel, text::Flow};
use weavon_office_io::session;
use weavon_opc_kernel::opc::Package;
use weavon_scene_docx::{
    self as word, Block, Role,
    units::{HalfPoints, HeadingLevel, Twips},
};

fn paragraph(row: &Row, s: &str) -> Block {
    let role = match row.kind {
        1..=6 => Role::Heading(HeadingLevel::new(row.kind)),
        7 => Role::Note,
        9 => Role::Caption,
        10 | 11 => Role::TableText,
        12 => Role::Quote,
        13 => Role::Code,
        14 => Role::ListItem,
        _ => Role::Body,
    };
    let mut p = word::Paragraph::text(role, s);
    let leftward = (Flow::of(s) == Flow::Left).then_some(true);
    p.props.right_to_left = leftward;
    if let Some(word::Inline::Run(r)) = p.content.first_mut() {
        r.props.size = Some(HalfPoints::new(row.size() as u16 * 2));
        r.props.bold = Some(row.bold());
        r.props.right_to_left = leftward;
        let font = row.font.rsplit('+').next().unwrap_or_default();
        if !font.is_empty() && font.len() <= 64 {
            r.props.font = Some(font.to_owned())
        }
    }
    Block::Paragraph(p)
}
impl Editor {
    pub fn docx(&self) -> Result<Vec<u8>> {
        let mut scene = word::SceneDoc::default();
        let mut section = word::Section::default();
        section.props.columns.layout = word::ColumnLayout::Equal {
            count: self.columns as u16,
            gap: Twips::new(480),
        };
        let mut index = 0;
        while let Some(row) = self.rows.get(index) {
            if row.table == 0 {
                section.blocks.push(paragraph(row, &row.cells[0]));
                index += 1;
            } else {
                let mut table = word::Table {
                    grid: word::Grid::Equal(row.cells.len() as u16),
                    ..Default::default()
                };
                while let Some(r) = self.rows.get(index).filter(|s| s.table == row.table) {
                    let cells = r
                        .cells
                        .iter()
                        .map(|s| word::Cell::new(vec![paragraph(r, s)]))
                        .collect();
                    table.rows.push(word::Row {
                        cells,
                        header: r.kind == 11,
                        ..Default::default()
                    });
                    index += 1;
                }
                section.blocks.push(Block::Table(table));
            }
        }
        scene.sections.push(section);
        let word::Route::Scene(job) =
            word::route(word::WriteMode::NativeScene, Some(&scene), false)
        else {
            return Err(Error::Docx);
        };
        let bytes = job
            .write(&word::EmitOptions::default())
            .and_then(|p| p.to_docx())
            .map_err(|_| Error::Docx)?;
        drop(scene);
        let mut f = fuel();
        let package = Package::open(&*bytes, &mut session(&mut f)).map_err(|_| Error::Docx)?;
        let body = package.part("word/document.xml").ok_or(Error::Docx)?;
        let body = body.read(&mut session(&mut f)).map_err(|_| Error::Docx)?;
        body.xml(&mut f).map_err(|_| Error::Docx)?;
        Ok(bytes)
    }
}
