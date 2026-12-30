use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandardStyle {
    Plain,
    Unsrt,
    Alpha,
    Abbrv,
}

macro_rules! style {
    ($($piece:literal),+) => {concat!($(include_str!(concat!("../styles/", $piece, ".bst"))),+)};
}

impl StandardStyle {
    pub const fn source(self) -> &'static str {
        match self {
            Self::Plain => style!("full", "entries", "sort", "plain", "unsrt"),
            Self::Unsrt => style!("full", "entries", "unsrt"),
            Self::Alpha => style!("full", "entries", "sort", "alpha"),
            Self::Abbrv => style!("abbrv", "entries", "sort", "plain", "unsrt"),
        }
    }

    pub fn render(self, aux: &Aux, bib: &str, f: &mut Fuel) -> Result<Output> {
        let program = BstProgram::parse(self.source(), f)?;
        BstVm::new(&program).run(aux, bib, f)
    }
}

impl Aux {
    /// Render the declared standard style from databases in bibdata order.
    /// A database name can include the .bib extension or omit it.
    pub fn render(&self, files: &[(&str, &str)], f: &mut Fuel) -> Result<Output> {
        let name = self.style.as_deref().ok_or(Error::MissingStyle)?;
        f.step(name.len() + 1)?;
        let style = match name {
            "plain" | "plain.bst" => StandardStyle::Plain,
            "unsrt" | "unsrt.bst" => StandardStyle::Unsrt,
            "alpha" | "alpha.bst" => StandardStyle::Alpha,
            "abbrv" | "abbrv.bst" => StandardStyle::Abbrv,
            _ => return Err(Error::UnknownStyle),
        };
        if self.databases.is_empty() {
            return Err(Error::MissingDatabase);
        }
        let mut source = String::new();
        for db in self.databases.iter() {
            let mut matched = false;
            for &(name, text) in files {
                f.step(name.len() + db.len() + 1)?;
                if name == db
                    || name.strip_suffix(".bib") == Some(db)
                    || db.strip_suffix(".bib") == Some(name)
                {
                    append(&mut source, text, f)?;
                    put(&mut source, '\n', f)?;
                    matched = true;
                    break;
                }
            }
            if !matched {
                return Err(Error::MissingDatabase);
            }
        }
        style.render(self, &source, f)
    }
}
