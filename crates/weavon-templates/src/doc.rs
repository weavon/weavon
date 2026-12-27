use weavon_layout as layout;

/// A template value that keeps its line breaks and spacing until it is rendered.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Doc(pub(crate) layout::Doc);

impl Doc {
    /// Makes a document from literal text.
    pub fn literal(text: impl Into<String>) -> Self {
        Self(layout::literal(text.into()))
    }

    /// Lays out the document at the requested line width, or without wrapping.
    pub fn render(&self, width: Option<usize>) -> String {
        self.0.render(width)
    }

    /// Renders without wrapping and returns `None` if the text exceeds the byte limit.
    pub fn render_limited(&self, max_bytes: usize) -> Option<String> {
        self.0.render_limited(max_bytes)
    }

    /// Returns whether the document has no content.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Estimates the number of bytes held by the document.
    pub fn estimated_size(&self) -> usize {
        self.0.estimated_size()
    }

    #[doc(hidden)]
    pub fn as_layout(&self) -> &layout::Doc {
        &self.0
    }

    #[doc(hidden)]
    pub fn into_layout(self) -> layout::Doc {
        self.0
    }
}

#[doc(hidden)]
impl From<layout::Doc> for Doc {
    fn from(doc: layout::Doc) -> Self {
        Self(doc)
    }
}

#[doc(hidden)]
impl From<layout::Doc> for crate::Val {
    fn from(doc: layout::Doc) -> Self {
        Self::Simple(Doc(doc))
    }
}

/// A destination for the successive parts of a template body.
pub trait Parts {
    /// Appends the next part.
    fn push(&mut self, doc: Doc);

    /// Returns whether all parts so far were empty.
    fn is_empty(&self) -> bool;

    /// Splits a long document into parts before appending it.
    fn push_items(&mut self, doc: Doc)
    where
        Self: Sized,
    {
        layout::Parts::push_items(&mut Sink(self), doc.0);
    }
}

struct Sink<'a, P>(&'a mut P);

impl<P: Parts> layout::Parts for Sink<'_, P> {
    fn push(&mut self, doc: layout::Doc) {
        self.0.push(Doc(doc));
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Parts for Doc {
    fn push(&mut self, doc: Doc) {
        self.0 += doc.0;
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
