//! Files that a document includes, imports or reads.

use std::cell::OnceCell;
use std::io::ErrorKind;
use std::path::Path;

use weavon_core::PathKind;

use super::super::lower::Flow;
use super::super::parser::{self, Mark};
use super::super::{Result, limit_error};
use super::{Bindings, EvalResult, Evaluator, Interrupt, Scope, Value};

/// The files of a conversion, as a list. A file stays in memory because the
/// values of a module refer to its source.
#[derive(Default)]
pub(in crate::reader) struct File<'a> {
    path: OnceCell<String>,
    source: OnceCell<String>,
    marks: OnceCell<Vec<Mark<'a>>>,
    next: OnceCell<Box<File<'a>>>,
}

fn push_part(path: &mut String, part: &str) {
    if !path.is_empty() {
        path.push('/');
    }
    path.push_str(part);
}

impl<'a> Evaluator<'a, '_> {
    /// Evaluates a file. The result has the content and the names of the file.
    pub(super) fn file(
        &mut self,
        marks: &'a [Mark<'a>],
        depth: usize,
    ) -> Result<(Flow, Bindings<'a>)> {
        self.scopes.push(Bindings::default());
        let flow = self.markup(marks, depth).map_err(|interrupt| {
            let pos = match interrupt {
                Interrupt::Error(error) => return error,
                Interrupt::ControlEmpty(_, pos) | Interrupt::ControlEmptyContent(_, pos) => pos,
                Interrupt::ControlValue(boxed) => boxed.2,
                Interrupt::ReturnValue(boxed) => boxed.1,
            };
            crate::BoxError::from(self.fail(pos, cold!("Unexpected Typst control statement.")))
        })?;
        if flow.depth() > depth {
            return Err(crate::BoxError::from(limit_error(0, self.source)));
        }
        Ok((flow, self.scopes.pop().unwrap_or_default()))
    }

    /// Reads a file that the document names. The path is relative to the source
    /// file. The file must be in the folder of the document, also after each
    /// symbolic link.
    fn read(&mut self, path: &str, include: bool, pos: usize) -> Result<(String, Vec<u8>)> {
        let kind = if include { "include" } else { "read" };
        let outside =
            weavon_data::concat3("The Typst ", kind, " path is outside the permitted scope.");
        let mut relative = String::new();
        for part in path.split('/') {
            if !matches!(part, "" | ".") {
                push_part(&mut relative, part);
            }
        }
        if path.ends_with('/') {
            relative.push('/');
        }
        // The path `./C:x` passes the check, but `relative` is then `C:x`.
        if path.starts_with('@')
            || ![path, &relative]
                .iter()
                .all(|path| weavon_core::is_relative_entry_name(path.as_bytes()))
        {
            return Err(crate::BoxError::from(self.fail(pos, &outside)));
        }
        let path = match self.home.rsplit_once(['/', '\\']) {
            Some((directory, _)) => weavon_data::concat3(directory, "/", &relative),
            None => relative,
        };
        if include && self.budget.active.contains(&path) {
            return Err(crate::BoxError::from(
                self.fail(pos, cold!("The Typst include is recursive.")),
            ));
        }
        if self.context.host().is_sandboxed() {
            return Err(crate::BoxError::from(weavon_core::Error::ResourceNotFound(
                weavon_core::shared::text_owned(path),
            )));
        }
        let limit = usize::try_from(self.context.limits.max_input_size)
            .unwrap_or(usize::MAX)
            .min(if include {
                self.budget.expansion
            } else {
                self.budget.values
            });
        let real = self.real_path(&path, &outside, pos)?;
        let bytes = self
            .context
            .read_file_limited(&real, limit)
            .map_err(|err| self.fail(pos, &err.to_string()))?;
        // A folder can become a link between the check and the read.
        if self.real_path(&real, &outside, pos)? != real {
            return Err(crate::BoxError::from(self.fail(pos, &outside)));
        }
        if include {
            self.spend_markup(bytes.len(), pos)?;
        } else {
            self.spend(bytes.len(), pos)?;
        }
        Ok((path, bytes))
    }

    /// Resolves each link in `path` below the folder of the document. A host
    /// without real files has no links.
    fn real_path(&mut self, path: &str, outside: &str, pos: usize) -> Result<String> {
        let document = self.budget.active.first().map_or("", String::as_str);
        // The folder keeps its separator, because `C:` is not the root `C:/`.
        let folder = match document.rsplit_once(['/', '\\']) {
            Some((folder, _)) => weavon_data::concat2(folder, "/"),
            None => String::new(),
        };
        let host = self.context.host();
        let root = host.canonical_path(if folder.is_empty() { "." } else { &folder });
        let inside = |real: &str| {
            let rest = Path::new(real).strip_prefix(root.as_ref().ok()?.as_str());
            let mut inner = String::new();
            for part in rest.ok()? {
                push_part(&mut inner, &part.to_string_lossy());
            }
            let end = if path.ends_with('/') { "/" } else { "" };
            Some(weavon_data::concat3(&folder, &inner, end))
        };
        let message = match host.canonical_path(path) {
            Ok(real) => match inside(&real) {
                Some(path) => return Ok(path),
                None => outside.to_owned(),
            },
            Err(error) if error.kind() == ErrorKind::Unsupported => return Ok(path.to_owned()),
            Err(error) => {
                // The error must not tell whether a file out of the folder
                // exists.
                let ends = path.match_indices('/').map(|(end, _)| end);
                let hidden = ends
                    .chain([path.len()])
                    .filter(|end| *end >= folder.len())
                    .find_map(|end| {
                        let part = path.get(..end)?;
                        match host.canonical_path(part) {
                            Ok(real) => inside(&real).is_none().then_some(true),
                            Err(_) => Some(matches!(
                                host.path_kind(part, false),
                                Ok(PathKind::SymbolicLink)
                            )),
                        }
                    });
                if hidden == Some(true) {
                    outside.to_owned()
                } else {
                    weavon_ast::join_text!(path, ": ", error)
                }
            }
        };
        Err(crate::BoxError::from(self.fail(pos, &message)))
    }

    pub(super) fn read_text(&mut self, path: &str, pos: usize) -> Result<String> {
        let (_, bytes) = self.read(path, false, pos)?;
        String::from_utf8(bytes).map_err(|err| self.fail(pos, &err.to_string()).into())
    }

    /// Parses a source and keeps it for the rest of the conversion.
    fn keep(&mut self, path: String, source: String, pos: usize) -> Result<&'a File<'a>> {
        let mut file = self.files;
        let mut count = 0;
        while let Some(known) = file.path.get() {
            if *known == path && file.source.get() == Some(&source) {
                return Ok(file);
            }
            count += 1;
            file = file.next.get_or_init(Box::default);
        }
        self.work(count / 16, pos)?;
        let source = file.source.get_or_init(|| source);
        let (marks, weight) = parser::parse(source, &path, self.max_depth)?;
        self.budget.add_source(source, weight);
        file.marks.get_or_init(|| marks);
        file.path.get_or_init(|| path);
        Ok(file)
    }

    /// Evaluates the file at `path` with its own names, rules and settings.
    pub(super) fn include(
        &mut self,
        path: &str,
        depth: usize,
        pos: usize,
    ) -> Result<(Flow, Bindings<'a>)> {
        if depth == 0 || self.budget.active.len() >= 12 {
            return Err(crate::BoxError::from(limit_error(pos, self.source)));
        }
        let (path, bytes) = self.read(path, true, pos)?;
        let source = String::from_utf8(bytes).map_err(|err| self.fail(pos, &err.to_string()))?;
        let file = self.keep(path.clone(), source, pos)?;
        self.budget.active.push(path);
        let result = self.nested(file).file(marks(file), depth);
        self.budget.active.pop();
        let result = result?;
        self.spend_markup(result.0.weight(), pos)?;
        Ok(result)
    }

    /// Makes an evaluator for a different source.
    fn nested(&mut self, file: &'a File<'a>) -> Evaluator<'a, '_> {
        Evaluator {
            files: self.files,
            source: file.source.get().map_or("", String::as_str),
            path: file.path.get().map_or("", String::as_str),
            home: file.path.get().map_or("", String::as_str),
            budget: self.budget,
            options: self.options,
            context: self.context,
            meta: super::Meta::default(),
            document: super::Meta::default(),
            settings: super::Rc::default(),
            scopes: Vec::new(),
            rules: Vec::new(),
            max_depth: self.max_depth,
        }
    }

    /// Defines the names that an import gives.
    pub(super) fn import(
        &mut self,
        source: Value<'a>,
        alias: Option<&'a str>,
        names: &'a [(Vec<&'a str>, &'a str)],
        depth: usize,
        pos: usize,
    ) -> EvalResult<'a, Value<'a>> {
        let module = match source {
            Value::Text(path) => {
                let (_, bindings) = self.include(&path, depth, pos)?;
                let file = path.rsplit('/').next().unwrap_or_default();
                let name = file.strip_suffix(".typ").unwrap_or(file);
                let mut scope = Scope::new();
                for level in bindings.levels.iter().rev().flatten() {
                    self.work(level.len() * (scope.len() / 64 + 1), pos)?;
                    scope.extend(
                        level
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone())),
                    );
                }
                Value::element(".module", pos, vec![Value::Text(name.into())], scope)
            }
            value @ (Value::Element(_) | Value::Builtin(_)) => value,
            _ => {
                let message = cold!("Import requires a path or module or function");
                return self.stop(pos, message);
            }
        };
        if alias.is_some() || names.is_empty() {
            let name = match (&module, alias) {
                (_, Some(alias)) => alias.into(),
                (Value::Element(module), None) => {
                    self.text(module.pos.first().unwrap_or(&Value::None), pos)?
                }
                _ => return Ok(Value::None),
            };
            self.define(&name, module.clone(), pos)?;
        }
        for (path, name) in names {
            if *name != "*" {
                let mut value = module.clone();
                for key in path {
                    value = self.field(value, key, pos)?;
                }
                self.define(name, value, pos)?;
            } else if let Value::Element(module) = &module {
                for (name, value) in &module.named {
                    self.define(name, value.clone(), pos)?;
                }
            } else {
                let message =
                    cold!("An import of all names from a built-in module is not supported.");
                return self.stop(pos, message);
            }
        }
        Ok(Value::None)
    }
}

fn marks<'a>(file: &'a File<'a>) -> &'a [Mark<'a>] {
    file.marks.get().map_or(&[], Vec::as_slice)
}
