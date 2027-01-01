use super::*;

/// Returns `true` when the class names a language that the highlighter knows.
fn is_language(class: &str) -> bool {
    weavon_core::shared::is_highlight_language(class)
}

pub(super) enum CodeForm {
    Indented,
    BirdTrack,
    Fence(char),
}

impl W<'_> {
    pub(super) fn code_form(&self, attr: &Attr) -> CodeForm {
        // MDX has no indented code blocks, and a fence is clearer for a
        // language model: the native dialects always use a fence.
        if self.variant == Variant::Markua || self.dialect != crate::Dialect::Standard {
            return CodeForm::Fence('`');
        }
        if self.has(Extension::LiterateHaskell)
            && attr.classes.iter().any(|class| class == "haskell")
            && attr.classes.iter().any(|class| class == "literate")
        {
            return CodeForm::BirdTrack;
        }
        if attr.is_empty() {
            CodeForm::Indented
        } else if self.variant == Variant::Commonmark || self.has(Extension::BacktickCodeBlocks) {
            CodeForm::Fence('`')
        } else if self.has(Extension::FencedCodeBlocks) {
            CodeForm::Fence('~')
        } else {
            CodeForm::Indented
        }
    }

    pub(crate) fn code_block(&mut self, attr: &Attr, text: &str) {
        let fence_char = match self.code_form(attr) {
            CodeForm::Indented => {
                let pad = " ".repeat(crate::run_length(self.opts.tab_stop));
                let mut indented = String::with_capacity(text.len());
                for (index, line) in text.split('\n').enumerate() {
                    if index > 0 {
                        indented.push('\n');
                    }
                    if !line.is_empty() {
                        indented.push_str(&pad);
                        indented.push_str(line);
                    }
                }
                self.out.text(&indented);
                return self.out.blankline();
            }
            CodeForm::BirdTrack => {
                self.out.open_prefix("> ");
                self.out.text(text.strip_suffix('\n').unwrap_or(text));
                self.out.close();
                return self.out.blankline();
            }
            CodeForm::Fence(delimiter) => delimiter,
        };
        // Only a line of fence characters alone could close the fence.
        let run = text
            .split('\n')
            .map(|line| line.trim_matches(is_haskell_space))
            .filter(|line| line.chars().all(|c| c == fence_char))
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0);
        let length = (run + 1).max(3);
        let fence = String::from(fence_char).repeat(length);
        let attr_ext = self.has(Extension::FencedCodeAttributes) || self.has(Extension::Attributes);
        let info = if self.variant == Variant::Markua {
            String::new()
        } else if attr_ext {
            if attr.id.is_empty() && attr.attributes.is_empty() && attr.classes.len() == 1 {
                weavon_ast::join_text!(" ", attr.classes[0])
            } else {
                weavon_ast::join_text!(" ", self.attr_text(&self.prefixed(attr)))
            }
        } else {
            // A known language comes after a space. Another class is
            // written with no space, as Pandoc does.
            match attr.classes.iter().find(|class| is_language(class)) {
                Some(language) => weavon_ast::join_text!(" ", language),
                None => attr
                    .classes
                    .first()
                    .map(|c| c.to_string())
                    .unwrap_or_default(),
            }
        };
        if self.variant == Variant::Markua {
            self.out.blankline();
            if let Some(attrs) = self.markua_attrs(attr, "", "") {
                self.out.text(&attrs);
                self.out.cr();
            }
        }
        self.write_fenced(&weavon_ast::join_text!(fence, info), text, &fence);
        self.out.blankline();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_table_matches_pre_pack_fingerprint() {
        let langs: Vec<&str> = weavon_core::shared::highlight_languages()
            .split('\n')
            .collect();
        assert!(langs.windows(2).all(|pair| pair[0] < pair[1]));
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for s in langs {
            assert!(is_language(s), "{s}");
            assert!(is_language(&s.to_ascii_uppercase()), "{s}");
            for byte in s.bytes().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(fp, 0x58a5_efe3_6416_115f);
        for miss in ["", "notalang", "rust2", "zzz"] {
            assert!(!is_language(miss), "{miss}");
        }
    }
}
