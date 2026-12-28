use std::io::Write;

use weavon_ast::{Attr, Block, Meta, MetaValue};
use weavon_plugin_kit::doc;
use weavon_plugin_kit::work::{Kept, abandon, push};
use weavon_plugin_sdk::Failure;

use crate::text::inlines;

const PREVIEW_NOTICE: &str =
    "The package has a preview image and no text that the iwork plugin can read.";

/// Starts the document at its first block, because a package with no text has its own
/// metadata.
pub(crate) struct DocumentWriter<'a> {
    /// The output, until the document starts.
    out: Option<&'a mut dyn Write>,
    doc: Option<doc::DocumentWriter<'a>>,
    placeholders: Kept<Vec<Block>>,
}

impl<'a> DocumentWriter<'a> {
    pub(crate) fn new(out: &'a mut dyn Write) -> Self {
        DocumentWriter {
            out: Some(out),
            doc: None,
            placeholders: Kept::default(),
        }
    }

    fn start(&mut self, meta: Kept<Meta>) -> Result<&mut doc::DocumentWriter<'a>, Failure> {
        if let Some(out) = self.out.take() {
            self.doc = Some(doc::DocumentWriter::start(out, meta)?);
        }
        let doc = self.doc.as_mut().ok_or(Failure::Output)?;
        doc.blocks(std::mem::take(&mut *self.placeholders))?;
        Ok(doc)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.doc.is_none()
    }

    pub(crate) fn block(&mut self, block: Block) -> Result<(), Failure> {
        let block = Kept::new(block);
        self.start(Kept::default())?.block(Kept::into_inner(block))
    }

    pub(crate) fn placeholder(&mut self, block: Block) -> Result<(), Failure> {
        if self.is_empty() {
            push(&mut self.placeholders, block)
        } else {
            self.block(block)
        }
    }

    pub(crate) fn open_div(&mut self, attr: &Attr) -> Result<(), Failure> {
        self.start(Kept::default())?.open_div(attr)
    }

    pub(crate) fn close_div(&mut self) -> Result<(), Failure> {
        self.start(Kept::default())?.close()
    }

    pub(crate) fn preview_notice(&mut self, name: &str) -> Result<(), Failure> {
        abandon(std::mem::take(&mut *self.placeholders));
        let mut meta = Kept::new(Meta::default());
        meta.insert("iwork-preview", MetaValue::MetaString(name.into()));
        meta.insert(
            "iwork-notice",
            MetaValue::MetaInlines(inlines(PREVIEW_NOTICE)?),
        );
        let attr = Attr::new("", vec!["iwork-notice".into()], Vec::new());
        let notice = Block::Para(inlines(PREVIEW_NOTICE)?);
        self.start(meta)?.block(Block::div(attr, vec![notice]))
    }

    pub(crate) fn finish(mut self) -> Result<(), Failure> {
        self.start(Kept::default())?;
        self.doc
            .map_or(Err(Failure::Output), doc::DocumentWriter::finish)
    }
}

#[cfg(test)]
mod tests {
    use weavon_ast::json::from_json;
    use weavon_ast::{Attr, Block, Inline};

    use super::DocumentWriter;

    #[test]
    fn block_after_an_empty_div_is_the_next_block() {
        let mut out = Vec::new();
        let mut doc = DocumentWriter::new(&mut out);
        let para = Block::Para(vec![Inline::Str("x".into())]);
        assert_eq!(doc.open_div(&Attr::default()), Ok(()));
        assert_eq!(doc.close_div(), Ok(()));
        assert_eq!(doc.block(para.clone()), Ok(()));
        assert_eq!(doc.finish(), Ok(()));
        let blocks = from_json(std::str::from_utf8(&out).unwrap_or_default()).map(|doc| doc.blocks);
        assert_eq!(
            blocks.ok(),
            Some(vec![Block::div(Attr::default(), Vec::new()), para])
        );
    }
}
