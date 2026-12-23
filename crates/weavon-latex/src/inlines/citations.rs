use super::locator::clean_suffix;
use super::*;
use crate::shared::inlines_deeper;

impl LatexWriter<'_> {
    pub(super) fn write_cite(&mut self, citations: &[Citation], inlines: &[Inline]) -> Result<()> {
        match self.options.cite_method {
            CiteMethod::Citeproc => {
                let was_in_cite = std::mem::replace(&mut self.in_cite, true);
                let res = self.write_inlines(inlines);
                self.in_cite = was_in_cite;
                res
            }
            CiteMethod::Natbib => self.write_natbib(citations),
            CiteMethod::Biblatex => self.write_biblatex(citations),
        }
    }

    /// Renders the optional arguments and the key of one citation.
    fn write_cite_arguments(
        &mut self,
        prefix: &[Inline],
        suffix: &[Inline],
        key: &str,
        biblatex: bool,
    ) -> Result<()> {
        let prefix_tape = self.record(|w| w.write_inlines(prefix))?;
        if inlines_deeper(suffix, self.max_depth.saturating_sub(self.depth)) {
            return Err(crate::too_deep());
        }
        let labels = biblatex.then(|| {
            self.locator_labels
                .get_or_init(|| LocatorLabels::new(self.citation_lang.as_deref()))
        });
        let suffix = clean_suffix(suffix, labels);
        let suffix_tape = self.record(|w| w.write_inlines(&suffix))?;
        match (prefix_tape.is_empty(), suffix_tape.is_empty()) {
            (true, true) => {
                self.out.recycle(prefix_tape);
                self.out.recycle(suffix_tape);
            }
            (true, false) => {
                self.out.recycle(prefix_tape);
                self.out.text("[");
                self.emit(suffix_tape);
                self.out.text("]");
            }
            (false, _) => {
                self.out.text("[");
                self.emit(prefix_tape);
                self.out.text("][");
                self.emit(suffix_tape);
                self.out.text("]");
            }
        }
        self.out.text_parts(&["{", key, "}"]);
        Ok(())
    }

    fn write_cite_command(
        &mut self,
        command: &str,
        citation: &Citation,
        biblatex: bool,
    ) -> Result<()> {
        self.out.text(command);
        self.write_cite_arguments(&citation.prefix, &citation.suffix, &citation.id, biblatex)
    }

    fn write_natbib(&mut self, citations: &[Citation]) -> Result<()> {
        self.write_natbib_with(citations, None)
    }

    /// Renders natbib citations. `first_mode` replaces the mode of the first citation.
    fn write_natbib_with(
        &mut self,
        citations: &[Citation],
        first_mode: Option<CitationMode>,
    ) -> Result<()> {
        let (Some(first), Some(last)) = (citations.first(), citations.last()) else {
            self.out.text("\\citep{}");
            return Ok(());
        };
        let mode_of = |index: usize, citation: &Citation| match first_mode {
            Some(mode) if index == 0 => mode,
            _ => citation.mode,
        };
        if citations.len() == 1 {
            let command = match mode_of(0, first) {
                CitationMode::AuthorInText => "\\citet",
                CitationMode::SuppressAuthor => "\\citeyearpar",
                CitationMode::NormalCitation => "\\citep",
            };
            return self.write_cite_command(command, first, false);
        }
        let all_normal = citations
            .iter()
            .enumerate()
            .all(|(index, c)| mode_of(index, c) == CitationMode::NormalCitation);
        let inner_affixes = citations.iter().skip(1).any(|c| !c.prefix.is_empty())
            || citations.iter().rev().skip(1).any(|c| !c.suffix.is_empty());
        if all_normal && !inner_affixes {
            let keys: Vec<&str> = citations.iter().map(|c| c.id.as_str()).collect();
            self.out.text("\\citep");
            return self.write_cite_arguments(&first.prefix, &last.suffix, &keys.join(", "), false);
        }
        if mode_of(0, first) == CitationMode::AuthorInText {
            self.out.text_parts(&["\\citeauthor{", &first.id, "}"]);
            self.out.space();
            return self.write_natbib_with(citations, Some(CitationMode::SuppressAuthor));
        }
        self.out.text("\\citetext{");
        for (index, citation) in citations.iter().enumerate() {
            if index > 0 {
                self.out.text("; ");
            }
            let command = match mode_of(index, citation) {
                CitationMode::AuthorInText => "\\citealt",
                CitationMode::SuppressAuthor => "\\citeyear",
                CitationMode::NormalCitation => "\\citealp",
            };
            self.write_cite_command(command, citation, false)?;
        }
        self.out.text("}");
        Ok(())
    }

    fn write_biblatex(&mut self, citations: &[Citation]) -> Result<()> {
        let Some(first) = citations.first() else {
            return Ok(());
        };
        let single = match first.mode {
            CitationMode::AuthorInText => "\\textcite",
            CitationMode::SuppressAuthor => "\\autocite*",
            CitationMode::NormalCitation => "\\autocite",
        };
        if citations.len() == 1 {
            return self.write_cite_command(single, first, true);
        }
        if citations
            .iter()
            .all(|c| c.prefix.is_empty() && c.suffix.is_empty())
        {
            let keys: Vec<&str> = citations.iter().map(|c| c.id.as_str()).collect();
            let joined = keys.join(",");
            self.out.text_parts(&[single, "{", &joined, "}"]);
            return Ok(());
        }
        let plural = match first.mode {
            CitationMode::AuthorInText => "\\textcites",
            CitationMode::SuppressAuthor => "\\autocites*",
            CitationMode::NormalCitation => "\\autocites",
        };
        self.out.text(plural);
        let mut rest = citations.iter().peekable();
        while let Some(citation) = rest.next() {
            let mut keys = citation.id.clone();
            if citation.suffix.is_empty() {
                while let Some(next) = rest.next_if(|c| c.prefix.is_empty() && c.suffix.is_empty())
                {
                    keys.push(',');
                    keys.push_str(&next.id);
                }
            }
            self.write_cite_arguments(&citation.prefix, &citation.suffix, &keys, true)?;
        }
        Ok(())
    }
}
