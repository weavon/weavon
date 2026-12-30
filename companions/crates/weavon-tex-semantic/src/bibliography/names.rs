use super::markup::{collation, commas, members, starts_lower, text, trim, words};
use crate::{Error, Fuel, Result, charge};

/// One person or organization in the four parts of a BibTeX name.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Name {
    family: String,
    given: String,
    prefix: String,
    suffix: String,
}

#[derive(Debug, Default)]
pub(super) struct Names {
    pub people: Vec<Name>,
    /// The list ends with `and others`.
    pub more: bool,
}

/// Splits `von Last` before its last word that starts with a capital letter.
fn prefixed(parts: &[&str]) -> (String, String) {
    let end = parts.len().saturating_sub(1);
    let last_lower = parts[..end].iter().rposition(|w| starts_lower(w));
    let (prefix, family) = parts.split_at(last_lower.map_or(0, |i| i + 1));
    (prefix.join(" "), family.join(" "))
}

/// The form `family=…, given=…` that Biber reads.
fn labelled(parts: &[&str]) -> Result<Option<Name>> {
    let mut name = Name::default();
    for (n, part) in parts.iter().enumerate() {
        let Some((key, value)) = part.split_once('=') else {
            return if n == 0 {
                Ok(None)
            } else {
                Err(Error::Control)
            };
        };
        let slot = match trim(key) {
            "family" => &mut name.family,
            "given" => &mut name.given,
            "prefix" => &mut name.prefix,
            "suffix" => &mut name.suffix,
            _ if n == 0 => return Ok(None),
            _ => return Err(Error::Control),
        };
        *slot = trim(value).to_owned();
    }
    Ok(Some(name))
}

impl Name {
    fn parse(value: &str) -> Result<Self> {
        let parts = commas(value);
        if let Some(name) = labelled(&parts)? {
            return Ok(name);
        }
        let last = words(parts[0]);
        let (family, given, suffix) = match parts[..] {
            [_] => {
                let end = last.len().saturating_sub(1);
                let von = last[..end].iter().position(|w| starts_lower(w));
                let (given, family) = last.split_at(von.unwrap_or(end));
                (family.to_vec(), given.join(" "), String::new())
            }
            [_, given] => (last, words(given).join(" "), String::new()),
            [_, suffix, given] => (last, words(given).join(" "), words(suffix).join(" ")),
            _ => return Err(Error::Control),
        };
        let (prefix, family) = prefixed(&family);
        Ok(Self {
            family,
            given,
            prefix,
            suffix,
        })
    }

    pub fn sort_key(&self, f: &mut Fuel) -> Result<[String; 4]> {
        Ok([
            collation(&self.family, f)?,
            collation(&self.given, f)?,
            collation(&self.prefix, f)?,
            collation(&self.suffix, f)?,
        ])
    }
}

impl Names {
    pub fn parse(value: &str, f: &mut Fuel) -> Result<Self> {
        charge(f, value.len(), 8)?;
        f.step(value.len().saturating_mul(8))?;
        let mut parts = members(value);
        let more = parts.len() > 1 && parts.last() == Some(&"others");
        if more {
            parts.pop();
        }
        charge(f, parts.len(), 512)?;
        let mut people = Vec::new();
        for part in parts {
            let name = Name::parse(part)?;
            if name.family.is_empty() {
                return Err(Error::Control);
            }
            people.push(Name {
                family: text(&name.family, f)?,
                given: text(&name.given, f)?,
                prefix: text(&name.prefix, f)?,
                suffix: text(&name.suffix, f)?,
            });
        }
        Ok(Self { people, more })
    }

    pub fn write(&self, out: &mut String) {
        for name in &self.people {
            out.push_str(&format!("{{family={{{}}}", name.family));
            for (key, value) in [
                ("given", &name.given),
                ("prefix", &name.prefix),
                ("suffix", &name.suffix),
            ] {
                if !value.is_empty() {
                    out.push_str(&format!(",{key}={{{value}}}"));
                }
            }
            out.push('}');
        }
    }
}
