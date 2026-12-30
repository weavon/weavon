//! Compresses the built-in destination packs into `packs.lzma`.

#![allow(
    unreachable_pub,
    dead_code,
    unused_imports,
    reason = "build script compiles src pack modules solely to serialize them into packs.lzma"
)]

use std::collections::HashMap;
use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

#[path = "src/check.rs"]
mod check;
#[path = "src/extension.rs"]
mod extension;
#[path = "src/facts.rs"]
mod facts;
#[path = "src/pack.rs"]
mod pack;
#[path = "src/rule.rs"]
mod rule;
#[path = "src/scope.rs"]
mod scope;
#[path = "src/unit.rs"]
mod unit;
#[path = "src/upstream.rs"]
mod upstream;
#[path = "src/vocabulary.rs"]
mod vocabulary;
#[path = "src/wire.rs"]
mod wire;

#[path = "src/packs/frap.rs"]
mod pack_frap;
#[path = "src/packs/ingramspark.rs"]
mod pack_ingramspark;
#[path = "src/packs/kdp.rs"]
mod pack_kdp;
#[path = "src/packs/plos.rs"]
mod pack_plos;
#[path = "src/packs/scotus.rs"]
mod pack_scotus;
#[path = "src/packs/uspto.rs"]
mod pack_uspto;
#[path = "src/packs/validators.rs"]
mod pack_validators;

use pack::{DestinationPack, PackBacking, Source};
use rule::{Case, Condition, Limit, Rule, RuleValue};

const WATCHED: &[&str] = &[
    "src/wire.rs",
    "src/unit.rs",
    "src/scope.rs",
    "src/vocabulary.rs",
    "src/extension.rs",
    "src/check.rs",
    "src/upstream.rs",
    "src/facts.rs",
    "src/rule.rs",
    "src/pack.rs",
    "src/packs/frap.rs",
    "src/packs/ingramspark.rs",
    "src/packs/kdp.rs",
    "src/packs/plos.rs",
    "src/packs/scotus.rs",
    "src/packs/uspto.rs",
    "src/packs/validators.rs",
];

struct Encoder {
    strings: Vec<String>,
    intern: HashMap<String, u16>,
    body: Vec<u8>,
}

impl Encoder {
    fn new() -> Self {
        Self {
            strings: Vec::new(),
            intern: HashMap::new(),
            body: Vec::new(),
        }
    }

    fn str_id(&mut self, s: &str) -> Result<u16, Box<dyn Error>> {
        if let Some(&id) = self.intern.get(s) {
            return Ok(id);
        }
        let id = u16::try_from(self.strings.len())?;
        self.strings.push(s.to_owned());
        self.intern.insert(s.to_owned(), id);
        Ok(id)
    }

    fn put_u8(&mut self, v: u8) {
        self.body.push(v);
    }

    fn put_u16(&mut self, v: u16) {
        self.body.extend_from_slice(&v.to_le_bytes());
    }

    fn put_f64(&mut self, v: f64) {
        self.body.extend_from_slice(&v.to_le_bytes());
    }

    fn put_str(&mut self, s: &str) -> Result<(), Box<dyn Error>> {
        let id = self.str_id(s)?;
        self.put_u16(id);
        Ok(())
    }

    fn put_opt_str(&mut self, s: Option<&str>) -> Result<(), Box<dyn Error>> {
        match s {
            None => self.put_u8(0),
            Some(s) => {
                self.put_u8(1);
                self.put_str(s)?;
            }
        }
        Ok(())
    }

    fn put_check(&mut self, check: check::Check) {
        match check {
            check::Check::Vocabulary(v) => {
                self.put_u8(0);
                self.put_u8(v as u8);
            }
            check::Check::Extension(e) => {
                self.put_u8(1);
                self.put_u8(e as u8);
            }
        }
    }

    fn put_limit(&mut self, limit: Limit<'_>) -> Result<(), Box<dyn Error>> {
        self.put_u8(limit.operator as u8);
        self.put_u8(limit.unit as u8);
        match limit.value {
            RuleValue::Present => self.put_u8(0),
            RuleValue::Number(v) => {
                self.put_u8(1);
                self.put_f64(v);
            }
            RuleValue::Range(low, high) => {
                self.put_u8(2);
                self.put_f64(low);
                self.put_f64(high);
            }
            RuleValue::Token(tok) => {
                self.put_u8(3);
                self.put_str(tok)?;
            }
            RuleValue::Set(tokens) => {
                self.put_u8(4);
                self.put_u16(u16::try_from(tokens.len())?);
                for tok in tokens {
                    self.put_str(tok)?;
                }
            }
            RuleValue::Cases(cases) => {
                self.put_u8(5);
                self.put_u16(u16::try_from(cases.len())?);
                for Case { when, value } in cases {
                    self.put_condition(*when)?;
                    self.put_f64(*value);
                }
            }
        }
        Ok(())
    }

    fn put_condition(&mut self, cond: Condition<'_>) -> Result<(), Box<dyn Error>> {
        match cond {
            Condition::NotType(name) => {
                self.put_u8(0);
                self.put_str(name)?;
            }
            Condition::Measured(key, limit) => {
                self.put_u8(1);
                self.put_check(key.check);
                self.put_u8(key.element as u8);
                self.put_u8(key.file_kind as u8);
                self.put_limit(limit)?;
            }
        }
        Ok(())
    }

    fn put_rule(&mut self, rule: &Rule<'_>) -> Result<(), Box<dyn Error>> {
        self.put_str(rule.id)?;
        self.put_check(rule.check_type);
        self.put_str(rule.scope.document_subclass)?;
        self.put_u8(rule.scope.element as u8);
        self.put_u8(rule.scope.file_kind as u8);
        self.put_limit(rule.limit())?;
        self.put_str(rule.clause_quote)?;
        self.put_str(rule.source_url)?;
        self.put_u8(rule.severity as u8);
        self.put_str(rule.remediation)?;
        match rule.applies_when {
            None => self.put_u8(0),
            Some(cond) => {
                self.put_u8(1);
                self.put_condition(cond)?;
            }
        }
        self.put_opt_str(rule.any_of)?;
        Ok(())
    }

    fn put_pack(&mut self, pack: &DestinationPack<'_>) -> Result<(), Box<dyn Error>> {
        self.put_str(pack.id)?;
        self.put_str(pack.title)?;
        self.put_u16(u16::try_from(pack.sources.len())?);
        for Source {
            title,
            url,
            publication_date,
            effective_date,
        } in pack.sources
        {
            self.put_str(title)?;
            self.put_str(url)?;
            self.put_opt_str(*publication_date)?;
            self.put_opt_str(*effective_date)?;
        }
        self.put_str(pack.verified_date)?;
        match pack.backing {
            PackBacking::SpecOnly {
                rules,
                type_choices,
            } => {
                self.put_u8(0);
                self.put_u16(u16::try_from(rules.len())?);
                for rule in rules {
                    self.put_rule(rule)?;
                }
                self.put_u16(u16::try_from(type_choices.len())?);
                for choice in type_choices {
                    self.put_u16(u16::try_from(choice.len())?);
                    for name in *choice {
                        self.put_str(name)?;
                    }
                }
            }
            PackBacking::UpstreamValidator {
                upstream_tool,
                schema_uri,
                edition,
            } => {
                self.put_u8(1);
                self.put_str(upstream_tool)?;
                self.put_str(schema_uri)?;
                self.put_str(edition)?;
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut out = Vec::new();
        out.extend_from_slice(&u16::try_from(self.strings.len())?.to_le_bytes());
        for s in &self.strings {
            out.extend_from_slice(&u16::try_from(s.len())?.to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        out.extend_from_slice(&self.body);
        Ok(out)
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    for path in WATCHED {
        println!("cargo:rerun-if-changed={path}");
    }

    let packs: &[DestinationPack<'static>] = &[
        pack_ingramspark::PACK,
        pack_kdp::PACK,
        pack_uspto::PACK,
        pack_scotus::PACK,
        pack_frap::PACK,
        pack_plos::PACK,
        pack_validators::FACTUR_X,
        pack_validators::XRECHNUNG,
        pack_validators::PEPPOL_BIS3,
        pack_validators::VERAPDF_PDFA,
        pack_validators::EPUBCHECK,
    ];

    let mut enc = Encoder::new();
    enc.put_u16(u16::try_from(packs.len())?);
    for pack in packs {
        pack.validate()?;
        enc.put_pack(pack)?;
    }

    let raw = enc.finish()?;
    let compressed = weavon_buildutil::lzma_compress(&raw)?;
    let out = PathBuf::from(env::var("OUT_DIR")?).join("packs.lzma");
    fs::write(out, compressed)?;
    Ok(())
}
