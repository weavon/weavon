mod accessibility;
mod chapters;
mod conform;
mod css;
mod elements;
mod embed;
mod figure;
mod metadata;
mod nav;
mod page;
mod resources;
mod values;

use std::collections::{HashMap, HashSet};

use crate::CrateResult as Result;
use crate::gather::Gather as _;
use weavon_archive::media::image_size_and_mime;
use weavon_archive::zip::ArchiveWriter;
use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::shared::stringify;
use weavon_core::{BinaryWriter, Context, Error, HtmlMathMethod, Term, WriterOptions};
use weavon_html::{EpubVersion, write_epub_chapter};
use weavon_templates::{Context as TemplateContext, Template, Val};

use self::chapters::Chapter;
use self::conform::{Conform, Content};
pub(crate) use self::metadata::language_tag;
use self::metadata::{Form, Metadata};
use self::page::Page;
use self::resources::{FALLBACK, FALLBACK_SVG, Resource, Resources, value_text};
use self::values::Values;
use crate::{path, tree};

const XHTML: &str = "application/xhtml+xml";
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
const IBOOKS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<display_options>\n  <platform name=\"*\">\n    <option name=\"specified-fonts\">true</option>\n  </platform>\n</display_options>\n";

pub(crate) struct EpubWriter(pub EpubVersion);

impl BinaryWriter for EpubWriter {
    fn renders_template(&self) -> bool {
        true
    }

    fn write(
        &self,
        doc: &Pandoc,
        options: &WriterOptions,
        context: &mut Context,
    ) -> weavon_core::Result<Vec<u8>> {
        (write(doc, options, context, self.0)).map_err(Into::into)
    }
}

fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    version: EpubVersion,
) -> Result<Vec<u8>> {
    let subdir = &options.epub_subdirectory;
    if !subdir.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(crate::BoxError::from(Error::EpubSubdirectory(
            subdir.clone(),
        )));
    }
    let depth = context.limits.max_nesting_depth.min(tree::STACK_DEPTH);
    tree::inspect(&doc.blocks, Some(&doc.meta), depth)?;
    let modern = version == EpubVersion::Epub3;
    let native = context.compat_mode().is_native();
    let form = Form { modern, native };
    // EPUB 2 has SVG, but no MathML.
    let without_mathml = (native && !modern && options.html_math_method == HtmlMathMethod::MathMl)
        .then(|| {
            let mut options = options.clone();
            options.html_math_method = HtmlMathMethod::MathSvg;
            options
        });
    let options = without_mathml.as_ref().unwrap_or(options);
    let custom_template = options.template.is_some();
    let template = match &options.template {
        Some(template) => template.clone(),
        None => default_template(version, depth)?,
    };
    let mut resources = Resources::new(context.limits.max_archive_size, context.compat_mode());
    let mut doc = doc.clone();
    if !native && !modern {
        sanitize_epub2_attr_names(&mut doc);
    }
    embed::embed_media(
        &mut doc,
        &options.html_math_method,
        version,
        &mut resources,
        context,
    )?;
    let mut metadata = Metadata::new(&doc.meta, options, context, form)?;
    let (chapters, headings) = chapters::split(
        std::mem::take(&mut doc.blocks),
        &metadata.title_inlines,
        options,
        depth,
        form,
    )?;
    let css_var = options.variables.get("css");
    let css_meta = doc.meta.get("css").map(|value| {
        Val::from_meta_value(
            value,
            &mut |blocks| weavon_layout::literal(weavon_core::shared::stringify_blocks(blocks)),
            &mut |inlines| weavon_layout::literal(weavon_core::shared::stringify(inlines)),
        )
    });
    let styles = resources::styles(
        css_var.or(css_meta.as_ref()),
        &options.epub_fonts,
        &mut resources,
        context,
    )?;
    let mut fonts = Vec::new();
    for source in &options.epub_fonts {
        let font = resources::font(source, context)?;
        resources.charge(font.bytes.len())?;
        if !native || !fonts.iter().any(|other: &Resource| other.href == font.href) {
            fonts.push(font);
        }
    }
    let (mut base, document_fields) =
        page_fields(&doc.meta, &metadata.language, options, context, version)?;
    if native {
        merge(&mut base, &document_fields);
    }
    let page_limit = usize::try_from(context.limits.max_archive_size).unwrap_or(usize::MAX);
    let pages = Pages {
        template,
        fields: base,
        styles: &styles,
        page_limit,
        custom_template,
    };
    let mut chapters = render_chapters(
        &pages,
        &chapters,
        &metadata.title,
        options,
        context,
        version,
        &mut resources,
    )?;

    let page_title = match metadata.title.as_str() {
        "" => "-",
        title => title,
    };
    let cover_source = options
        .variables
        .get("epub-cover-image")
        .and_then(value_text)
        .or_else(|| metadata::text(&doc.meta, "cover-image"));
    let cover_page = match cover_source.as_deref() {
        Some(source) => {
            let mut fields = pages.context(page_title, None, "../");
            merge(&mut fields, &document_fields);
            Some(render_cover(
                &pages,
                fields,
                source,
                context,
                &mut resources,
            )?)
        }
        None => None,
    };

    let mut title_page = None;
    if options.epub_title_page {
        let mut fields = pages.context(page_title, Some("frontmatter"), "../");
        merge(&mut fields, &document_fields);
        let page = render_title_page(&pages, fields, &doc.meta, options, context, version)?;
        title_page = Some(page);
    }

    let (nav_body, ncx) = nav::documents(
        &headings,
        &metadata,
        options,
        context,
        version,
        cover_source.as_deref(),
    )?;
    let nav = nav_page(
        &pages, &nav_body, &metadata, &doc.meta, options, context, version,
    )?;
    let mut nav = Page::new("nav.xhtml", nav);
    let mut content = None;
    if native {
        let mut conform = Conform {
            modern,
            media: HashSet::new(),
            targets: HashMap::new(),
            content: Content::default(),
        };
        for file in &resources.media {
            conform.media.insert(file.href.clone());
        }
        conform
            .targets
            .insert("text/cover.xhtml".into(), String::new());
        let mut each = |step: &mut dyn FnMut(&mut Page)| {
            chapters.iter_mut().for_each(&mut *step);
            if let Some((page, _)) = &mut title_page {
                step(page);
            }
            step(&mut nav);
        };
        each(&mut |page| conform.page(page));
        each(&mut |page| conform.resolve(page, context));
        conform.content.headings = !headings.is_empty();
        content = Some(conform.content);
    }
    let (cover, body_media) = if cover_page.is_some() {
        resources
            .media
            .split_last()
            .map_or((None, &[][..]), |(cover, media)| (Some(cover), media))
    } else {
        (None, resources.media.as_slice())
    };
    metadata.append_package_metadata(
        &doc.meta,
        cover.map(|item| item.id.as_str()),
        form,
        content.as_ref(),
    );
    let files = Files {
        styles: &styles,
        chapters,
        cover_page,
        title_page,
        cover,
        body_media,
        fonts,
        has_fallback: native && resources.media.iter().any(Resource::needs_fallback),
        ncx,
        nav,
    };
    let opf = files.package_document(
        &metadata,
        form,
        options.table_of_contents,
        metadata::text(&doc.meta, "page-progression-direction").as_deref(),
    );
    files.write_package(context, metadata.timestamp, subdir, &opf)
}

fn merge(fields: &mut TemplateContext, more: &TemplateContext) {
    for (key, value) in &more.0 {
        fields.insert(key.as_str(), value.clone());
    }
}

/// Returns the template fields of each page, and the fields that Pandoc
/// writes only on the title page and the cover page.
fn page_fields(
    meta: &Meta,
    language: &str,
    options: &WriterOptions,
    context: &mut Context,
    version: EpubVersion,
) -> Result<(TemplateContext, TemplateContext)> {
    let mut base = options.variables.clone();
    base.0.remove("epub-cover-image");
    base.insert("lang", Val::text(path::escape(language)));
    let mut document_fields = TemplateContext::new();
    for key in ["dir", "csl-css"] {
        if !base.0.contains_key(key)
            && let Some(value) = metadata::text(meta, key)
        {
            document_fields.insert(
                key,
                if key == "csl-css" {
                    Val::Bool(true)
                } else {
                    Val::text(path::escape(&value))
                },
            );
        }
    }
    if !base.0.contains_key("abstract-title") {
        let title = match meta.get("abstract-title") {
            Some(value) => Values::new(options, version).render(value, context)?,
            None => Val::text(path::escape(&context.term(Term::Abstract))),
        };
        base.insert("abstract-title", title);
    }
    Ok((base, document_fields))
}

fn render_cover(
    pages: &Pages<'_>,
    mut fields: TemplateContext,
    source: &str,
    context: &mut Context,
    resources: &mut Resources,
) -> Result<Page> {
    let native = context.compat_mode().is_native();
    let fetched = resources::fetch(source, context)?;
    // Pandoc finds no size in a BMP file.
    let (width, height) = image_size_and_mime(&fetched.contents, Some(source))
        .0
        .filter(|_| native || !fetched.contents.starts_with(b"BM"))
        .unwrap_or(if native { (600, 800) } else { (0, 0) });
    resources.add_media(source, fetched)?;
    fields.insert("coverpage", Val::Bool(true));
    if let Some(resource) = resources.media.last() {
        fields.insert("cover-image", Val::text(path::basename(&resource.href)));
    }
    fields.insert("cover-image-width", Val::text(width.to_string()));
    fields.insert("cover-image-height", Val::text(height.to_string()));
    let mut page = Page::new("text/cover.xhtml", pages.render(&fields, context)?);
    page.svg = page.text.contains("<svg");
    Ok(page)
}

fn render_title_page(
    pages: &Pages<'_>,
    mut fields: TemplateContext,
    meta: &Meta,
    options: &WriterOptions,
    context: &mut Context,
    version: EpubVersion,
) -> Result<(Page, bool)> {
    let mut values = Values::new(options, version);
    let content = values.title_page(meta, context)?;
    let has_title = content.get("title").is_some();
    fields.insert("titlepage", Val::Bool(true));
    merge(&mut fields, &content);
    let mut text = pages.render(&fields, context)?;
    // Pandoc writes no section for the notes of the title page.
    if context.compat_mode().is_native()
        && let Some(end) = text.rfind("</body>")
    {
        text.insert_str(end, &values.notes_section(context)?);
    }
    let mut page = Page::new("text/title_page.xhtml", text);
    page.math = page.text.contains("<math");
    Ok((page, has_title))
}

fn render_chapters(
    pages: &Pages<'_>,
    chapters: &[Chapter],
    book_title: &str,
    options: &WriterOptions,
    context: &mut Context,
    version: EpubVersion,
    resources: &mut Resources,
) -> Result<Vec<Page>> {
    let mut rendered = Vec::new();
    let mut chapter_fields = pages.context("", None, "../");
    let native = context.compat_mode().is_native();
    for (index, chapter) in chapters.iter().enumerate() {
        if !native {
            if chapters::has_bibliography(&chapter.blocks) {
                chapter_fields.insert("csl-css", Val::Bool(true));
            } else if !pages.fields.0.contains_key("csl-css") {
                chapter_fields.0.remove("csl-css");
            }
        }
        let html = write_epub_chapter(&chapter.blocks, options, context, version)?;
        if pages.custom_template
            && options.variables.get("title").is_none()
            && let Some(Block::Header(heading)) = chapter.blocks.first()
        {
            let title = write_epub_chapter(
                &[Block::Plain(heading.2.clone())],
                options,
                context,
                version,
            )?;
            chapter_fields.insert("title", Val::text(title.body));
        }
        let name = chapters::name(index);
        let page_title = match chapter.blocks.first() {
            _ if !native => name.clone(),
            Some(Block::Header(heading)) if !stringify(&heading.2).trim().is_empty() => {
                path::escape(&stringify(&heading.2))
            }
            _ => path::escape(book_title),
        };
        chapter_fields.insert("pagetitle", Val::text(page_title));
        chapter_fields.insert("body-type", Val::text(chapter.matter));
        let saved_css = html.highlighting_css.as_ref().map(|css| {
            chapter_fields
                .0
                .insert("highlighting-css".into(), Val::text(css.as_str()))
        });
        let output = pages.render_body(&mut chapter_fields, &html.body, context)?;
        if let Some(saved_css) = saved_css {
            if let Some(css) = saved_css {
                chapter_fields.insert("highlighting-css", css);
            } else {
                chapter_fields.0.remove("highlighting-css");
            }
        }
        resources.charge(output.len())?;
        let mut page = Page::new(&weavon_data::concat2("text/", &name), output);
        page.math = html.has_math;
        page.svg = html.has_svg;
        rendered.push(page);
    }
    Ok(rendered)
}

fn nav_page(
    pages: &Pages<'_>,
    nav_body: &str,
    metadata: &Metadata,
    meta: &Meta,
    options: &WriterOptions,
    context: &mut Context,
    version: EpubVersion,
) -> Result<String> {
    let page_title = options.variables.get("pagetitle").and_then(value_text);
    let fallback = source_stem(options, context);
    let nav_title = page_title
        .as_deref()
        .or(metadata.document_title.as_deref())
        .filter(|title| !title.is_empty())
        .unwrap_or(&fallback);
    let mut nav_fields = pages.context(nav_title, Some("frontmatter"), "");
    for key in ["include-before", "include-after"] {
        nav_fields.0.remove(key);
    }
    if pages.custom_template
        && options.variables.get("title").is_none()
        && let Some(value) = meta.get("title")
    {
        let title = Values::new(options, version).render(value, context)?;
        nav_fields.insert("title", title);
    }
    pages.render_body(&mut nav_fields, nav_body, context)
}

/// Returns the name of the source file without its folder and its extension,
/// or `-` for standard input.
fn source_stem(options: &WriterOptions, context: &Context) -> String {
    let source = match options.variables.get("sourcefile") {
        Some(Val::List(files)) => files.first().and_then(value_text),
        Some(value) => value_text(value),
        None => context.state.input_files.first().map(|s| s.to_string()),
    };
    let filename = path::basename(source.as_deref().unwrap_or("-"));
    filename
        .rsplit_once('.')
        .map_or(filename, |(stem, _)| stem)
        .to_owned()
}

struct Files<'a> {
    styles: &'a [Resource],
    chapters: Vec<Page>,
    cover_page: Option<Page>,
    title_page: Option<(Page, bool)>,
    cover: Option<&'a Resource>,
    body_media: &'a [Resource],
    fonts: Vec<Resource>,
    has_fallback: bool,
    ncx: String,
    nav: Page,
}

impl Files<'_> {
    fn package_document(
        &self,
        metadata: &Metadata,
        form: Form,
        toc: bool,
        direction: Option<&str>,
    ) -> String {
        let mut opf = PackageDocument::new(metadata, form);
        opf.item("ncx", "toc.ncx", "application/x-dtbncx+xml", "");
        opf.page("nav", &self.nav, "nav");
        for entry in self.styles {
            opf.resource(entry, "");
        }
        if let Some(cover) = &self.cover_page {
            opf.page("cover_xhtml", cover, "");
            opf.spine("cover_xhtml", "");
        }
        if let Some((page, has_title)) = &self.title_page {
            opf.page("title_page_xhtml", page, "");
            opf.spine(
                "title_page_xhtml",
                if *has_title {
                    " linear=\"yes\""
                } else {
                    " linear=\"no\""
                },
            );
        }
        if toc {
            opf.spine("nav", "");
        }
        for page in &self.chapters {
            let id = path::basename(&page.path).replace('.', "_");
            opf.page(&id, page, "");
            opf.spine(&id, "");
        }
        if let Some(entry) = self.cover {
            opf.resource(entry, "cover-image");
        }
        for entry in self.body_media.iter().rev() {
            opf.resource(entry, "");
        }
        for entry in &self.fonts {
            opf.resource(entry, "");
        }
        if self.has_fallback {
            opf.item("fallback", FALLBACK, "image/svg+xml", "");
        }
        opf.finish(direction, self.cover_page.is_some())
    }

    fn write_package(
        self,
        context: &Context,
        timestamp: i64,
        subdir: &str,
        opf: &str,
    ) -> Result<Vec<u8>> {
        let container = weavon_data::concat4(
            XML,
            "<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n  <rootfiles>\n    <rootfile full-path=\"",
            &(path::join(subdir, "content.opf")),
            "\" media-type=\"application/oebps-package+xml\" />\n  </rootfiles>\n</container>\n",
        );

        let mut zip = PackageZip::new(context, timestamp)?;
        zip.add("META-INF/container.xml", container.as_bytes())?;
        zip.add(
            "META-INF/com.apple.ibooks.display-options.xml",
            IBOOKS.as_bytes(),
        )?;
        let mut add = |name: &str, bytes: &[u8]| zip.add(&path::join(subdir, name), bytes);
        add("content.opf", opf.as_bytes())?;
        add("toc.ncx", self.ncx.as_bytes())?;
        add("nav.xhtml", self.nav.text.as_bytes())?;
        if let Some((page, _)) = self.title_page {
            add("text/title_page.xhtml", page.text.as_bytes())?;
        }
        for entry in self
            .styles
            .iter()
            .chain(self.body_media.iter().rev())
            .chain(self.cover)
        {
            add(&entry.href, &entry.bytes)?;
        }
        if self.has_fallback {
            add(FALLBACK, FALLBACK_SVG.as_bytes())?;
        }
        if let Some(page) = self.cover_page {
            add("text/cover.xhtml", page.text.as_bytes())?;
        }
        for page in self.chapters {
            add(&page.path, page.text.as_bytes())?;
        }
        for (index, entry) in self.fonts.iter().enumerate() {
            if !self
                .fonts
                .get(index + 1..)
                .unwrap_or_default()
                .iter()
                .any(|other| other.href == entry.href)
            {
                add(&entry.href, &entry.bytes)?;
            }
        }
        zip.archive.finish().map_err(|error| app_error(&error))
    }
}

fn default_template(version: EpubVersion, depth: usize) -> Result<Template> {
    let format = if version == EpubVersion::Epub3 {
        "epub3"
    } else {
        "epub2"
    };
    let source = weavon_data::default_template(format)
        .ok_or_else(|| Error::NoTemplate(weavon_core::shared::text_from(format)))?;
    (Template::compile(
        &weavon_data::concat2("default.", format),
        source,
        depth,
        &mut |name| {
            weavon_data::data_file(&weavon_data::concat2("templates/", name))
                .and_then(|data| std::str::from_utf8(data).ok())
                .map(str::to_owned)
                .ok_or_else(|| Error::CouldNotFindDataFile(weavon_core::shared::text_from(name)))
        },
    )
    .map_err(|error| Error::Template(weavon_core::shared::text_owned(error.to_string()))))
    .map_err(Into::into)
}

struct Pages<'a> {
    template: Template,
    fields: TemplateContext,
    styles: &'a [Resource],
    page_limit: usize,
    custom_template: bool,
}

impl Pages<'_> {
    fn context(&self, title: &str, matter: Option<&str>, prefix: &str) -> TemplateContext {
        let mut fields = self.fields.clone();
        fields.insert("pagetitle", Val::text(path::escape(title)));
        if let Some(matter) = matter {
            fields.insert("body-type", Val::text(matter));
        }
        fields.insert(
            "css",
            Val::List(
                self.styles
                    .iter()
                    .map(|style| Val::text(weavon_data::concat2(&*prefix, &(style.href))))
                    .gather(),
            ),
        );
        fields
    }

    fn render(&self, fields: &TemplateContext, context: &Context) -> Result<String> {
        let limit = self.page_limit;
        let page = context.render_template_limited(&self.template, fields, None, limit, limit)?;
        (page
            .map(|mut page| {
                strip_illegal_chars(&mut page);
                if !self.custom_template && !page.ends_with('\n') {
                    page.push('\n');
                }
                page
            })
            .ok_or_else(|| crate::app_err("The EPUB page exceeds the size limit.")))
        .map_err(Into::into)
    }

    /// Renders a page with a body. The default templates write the body once,
    /// at the start of a line and without a pipe. Thus such a template can
    /// render a mark, and the text of the body then replaces the mark.
    fn render_body(
        &self,
        fields: &mut TemplateContext,
        body: &str,
        context: &Context,
    ) -> Result<String> {
        const MARK: &str = "\u{E000}body\u{E000}";
        // A render charges the memory of the body to the page limit. A body
        // near the limit takes the full render, which gives the exact error.
        let fits = body.len() <= self.page_limit / 1024;
        // The template drops one final newline of a value.
        let text = body.strip_suffix('\n').unwrap_or(body);
        if fits && !self.custom_template && text.starts_with('<') && text.ends_with('>') {
            fields.insert("body", Val::text(MARK));
            let page = self.render(fields, context)?;
            if let Some((before, after)) = page.split_once(MARK)
                && !after.contains(MARK)
                && page.len() + text.len() <= self.page_limit
            {
                let mut page = weavon_data::concat3(before, text, after);
                strip_illegal_chars(&mut page);
                return Ok(page);
            }
        }
        fields.insert("body", Val::text(body));
        self.render(fields, context)
    }
}

fn sanitize_epub2_attr_names(doc: &mut Pandoc) {
    fn clean(attr: &mut Attr) {
        attr.attributes.retain(|(key, _)| {
            conform::is_xml_name(key) && (!key.contains(':') || key.starts_with("xml:"))
        });
    }

    struct Sanitize;
    impl VisitorMut for Sanitize {
        fn block(&mut self, block: &mut Block) {
            match block {
                Block::CodeBlock(b) => clean(&mut b.0),
                Block::Header(b) => clean(&mut b.1),
                Block::Div(b) => clean(&mut b.0),
                Block::Figure(b) => clean(&mut b.0),
                Block::Table(table) => {
                    clean(&mut table.attr);
                    clean(&mut table.head.attr);
                    for row in &mut table.head.rows {
                        clean(&mut row.attr);
                        for cell in &mut row.cells {
                            clean(&mut cell.attr);
                        }
                    }
                    for body in &mut table.bodies {
                        clean(&mut body.attr);
                        for row in body.head.iter_mut().chain(body.body.iter_mut()) {
                            clean(&mut row.attr);
                            for cell in &mut row.cells {
                                clean(&mut cell.attr);
                            }
                        }
                    }
                    clean(&mut table.foot.attr);
                    for row in &mut table.foot.rows {
                        clean(&mut row.attr);
                        for cell in &mut row.cells {
                            clean(&mut cell.attr);
                        }
                    }
                }
                _ => {}
            }
        }

        fn inline(&mut self, inline: &mut Inline) {
            match inline {
                Inline::Code(b) => clean(&mut b.0),
                Inline::Link(b) | Inline::Image(b) => clean(&mut b.0),
                Inline::Span(b) => clean(&mut b.0),
                _ => {}
            }
        }
    }

    walk_mut(doc, &mut Sanitize);
}

/// Removes the characters that XML 1.0 forbids. Only a text with a control
/// byte or the byte 0xEF, which starts U+FFFE and U+FFFF, can have one.
fn strip_illegal_chars(text: &mut String) {
    let suspicious =
        |byte: u8| (byte < b' ' && !matches!(byte, b'\t' | b'\n' | b'\r')) || byte == 0xEF;
    if text.as_bytes().chunks(256).any(|part| {
        part.iter()
            .fold(false, |found, &byte| found | suspicious(byte))
    }) {
        weavon_archive::xml::strip_illegal_xml_1_0_chars(text);
    }
}

struct PackageZip<'a> {
    archive: ArchiveWriter,
    context: &'a Context,
    timestamp: Option<i64>,
    remaining: usize,
}

impl<'a> PackageZip<'a> {
    fn new(context: &'a Context, timestamp: i64) -> Result<Self> {
        let remaining = context
            .limits
            .max_archive_entries
            .checked_sub(1)
            .ok_or_else(|| crate::app_err("The EPUB exceeds the archive entry limit."))?;
        let mut archive = ArchiveWriter::with_input_limit(context.limits.max_archive_size);
        let timestamp = Some(timestamp);
        archive
            .write_stored_with_time("mimetype", b"application/epub+zip", timestamp)
            .map_err(|error| app_error(&error))?;
        Ok(Self {
            archive,
            context,
            timestamp,
            remaining,
        })
    }

    fn add(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or_else(|| crate::app_err("The EPUB exceeds the archive entry limit."))?;
        self.archive
            .write_deflated_checked(name, bytes, self.timestamp, || {
                self.context.check_deadline()
            })?
            .map_err(|error| app_error(&error))
    }
}

#[cold]
fn app_error(error: &dyn std::fmt::Display) -> crate::BoxError {
    Error::App(weavon_core::shared::text_owned(error.to_string())).into()
}

/// Appends the template with a value in place of each `{}`.
fn fill(out: &mut String, template: &str, values: &[&str]) {
    let mut values = values.iter();
    for (index, text) in template.split("{}").enumerate() {
        if index > 0 {
            out.push_str(values.next().copied().unwrap_or_default());
        }
        out.push_str(text);
    }
}

fn escape_package(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    weavon_archive::xml::escape_xml_text_apos(text, &mut out);
    out
}

struct PackageDocument<'a> {
    metadata: &'a Metadata,
    modern: bool,
    native: bool,
    manifest: String,
    spine: String,
}

impl<'a> PackageDocument<'a> {
    fn new(metadata: &'a Metadata, form: Form) -> Self {
        Self {
            metadata,
            modern: form.modern,
            native: form.native,
            manifest: String::new(),
            spine: String::new(),
        }
    }

    fn item(&mut self, id: &str, href: &str, mime: &str, props: &str) {
        self.manifest.push_str("    <item");
        if self.modern && props == "cover-image" {
            self.manifest.push_str(" properties=\"cover-image\"");
        }
        fill(
            &mut self.manifest,
            " id=\"{}\" href=\"{}\" media-type=\"{}\"",
            &[
                &escape_package(id),
                &escape_package(href),
                &escape_package(mime),
            ],
        );
        if self.modern && !props.is_empty() && props != "cover-image" {
            weavon_data::push3(&mut self.manifest, " properties=\"", props, "\"");
        }
        self.manifest.push_str(" />\n");
    }

    fn page(&mut self, id: &str, page: &Page, role: &str) {
        let mut properties = role.to_owned();
        for (has, name) in [
            (page.math, "mathml"),
            (page.svg, "svg"),
            (page.script, "scripted"),
        ] {
            if has {
                let space = if properties.is_empty() { "" } else { " " };
                weavon_data::push2(&mut properties, space, name);
            }
        }
        self.item(id, &page.path, XHTML, &properties);
    }

    fn resource(&mut self, entry: &Resource, properties: &str) {
        self.item(&entry.id, &entry.href, &entry.mime, properties);
        if self.native && entry.needs_fallback() {
            let end = self.manifest.len() - " />\n".len();
            self.manifest.insert_str(end, " fallback=\"fallback\"");
        }
    }

    fn spine(&mut self, id: &str, linear: &str) {
        fill(
            &mut self.spine,
            "    <itemref idref=\"{}\"{} />\n",
            &[id, linear],
        );
    }

    fn finish(self, direction: Option<&str>, cover: bool) -> String {
        let version = if self.modern { "3.0" } else { "2.0" };
        let prefix = if self.modern {
            " prefix=\"ibooks: http://vocabulary.itunes.apple.com/rdf/ibooks/vocabulary-extensions-1.0/\""
        } else {
            ""
        };
        let language = if self.modern {
            weavon_data::concat3(
                " xml:lang=\"",
                &(escape_package(&self.metadata.language)),
                "\"",
            )
        } else {
            String::new()
        };
        let direction = match direction.filter(|_| self.modern) {
            Some("ltr") => " page-progression-direction=\"ltr\"",
            Some("rtl") => " page-progression-direction=\"rtl\"",
            _ => "",
        };
        let cover = if cover {
            "    <reference type=\"cover\" title=\"Cover\" href=\"text/cover.xhtml\" />\n"
        } else {
            ""
        };
        let title = escape_package(&self.metadata.title);
        let mut out = String::from(XML);
        fill(
            &mut out,
            "<package version=\"{}\" xmlns=\"http://www.idpf.org/2007/opf\"{} unique-identifier=\"epub-id-1\"{}>\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:opf=\"http://www.idpf.org/2007/opf\">\n{}  </metadata>\n  <manifest>\n{}  </manifest>\n  <spine toc=\"ncx\"{}>\n{}  </spine>\n  <guide>\n    <reference type=\"toc\" title=\"{}\" href=\"nav.xhtml\" />\n{}  </guide>\n</package>\n",
            &[
                version,
                &language,
                prefix,
                &self.metadata.xml,
                &self.manifest,
                direction,
                &self.spine,
                &title,
                cover,
            ],
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epub_chapter_xhtml_strips_illegal_xml_control_characters() {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(vec![weavon_ast::Inline::Str(
                "A\u{000b}B\u{000c}C\u{0000}D".into(),
            )])],
        };
        let mut ctx = Context::pure();
        let bytes = write(
            &doc,
            &WriterOptions::default(),
            &mut ctx,
            EpubVersion::Epub3,
        )
        .unwrap();
        let mut archive = weavon_archive::zip::Archive::open(
            &bytes,
            weavon_archive::zip::ArchiveLimits::default(),
        )
        .unwrap();
        let ch_bytes = archive.read("EPUB/text/ch001.xhtml").unwrap().unwrap();
        let ch = std::str::from_utf8(&ch_bytes).unwrap();
        assert!(!ch.contains('\u{000b}'), "{ch:?}");
        assert!(!ch.contains('\u{000c}'), "{ch:?}");
        assert!(!ch.contains('\u{0000}'), "{ch:?}");
        assert!(ch.contains("ABCD"), "{ch:?}");
        weavon_archive::xml::parse(
            ch,
            &weavon_archive::xml::XmlLimits::default(),
            weavon_archive::xml::XmlOptions::default(),
        )
        .expect("EPUB chapter XHTML must be valid XML 1.0");
    }

    #[test]
    fn a_cancel_stops_the_package_in_the_zip_writer() {
        let page: Vec<u8> = (0u32..)
            .flat_map(|n| format!("<p>{n}</p>").into_bytes())
            .take(5 << 19)
            .collect();
        let mut expected = ArchiveWriter::new();
        expected
            .write_stored_with_time("mimetype", b"application/epub+zip", Some(0))
            .unwrap();
        expected
            .write_deflated_with_time("EPUB/text/ch001.xhtml", &page, Some(0))
            .unwrap();
        let mut context = Context::pure();
        let token = weavon_core::CancelToken::new();
        context.set_cancel_token(Some(token.clone()));
        let mut zip = PackageZip::new(&context, 0).unwrap();
        zip.add("EPUB/text/ch001.xhtml", &page).unwrap();
        assert!(zip.archive.finish().unwrap() == expected.finish().unwrap());
        token.cancel();
        let mut zip = PackageZip::new(&context, 0).unwrap();
        let error = zip.add("EPUB/text/ch001.xhtml", &page).unwrap_err();
        assert_eq!(Error::from(error), Error::Cancelled);
    }
}
