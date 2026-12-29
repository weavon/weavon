//! The constructors of the `pandoc` module, for example `pandoc.Str`.
//!
//! This is a port of the constructor functions of `pandoc-lua-marshal`
//! 0.3.2.1. The table in `tree/kind.rs` names the parameters. The name of each
//! parameter is part of the error text that a script sees.

use mlua::Value;
use weavon_ast::{Inline, Pandoc};

use crate::peek::{Cx, LuaText, Peek, PeekError, is_none_or_nil, none, retrieving};
use crate::push;
use crate::tree::{Constructor, Field, Kind, Map, Node, Spec};
use crate::typed::new_object;

/// The arguments of one call of a function of the `pandoc` module.
pub(crate) struct Call<'a> {
    /// The conversion state.
    pub(crate) cx: &'a Cx<'a>,
    /// The function name, for error messages.
    pub(crate) name: &'a str,
    /// The arguments.
    pub(crate) arguments: &'a [Value],
}

impl Call<'_> {
    /// Returns argument `index` (from 0), or the "no value" marker.
    pub(crate) fn argument(&self, index: usize) -> Value {
        self.arguments.get(index).cloned().unwrap_or_else(none)
    }

    fn in_context<T>(&self, parameter: &str, result: Peek<T>) -> Peek<T> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => Err(error.with_argument(parameter, self.name)),
        }
    }

    /// Reads a required argument.
    pub(crate) fn required<T>(
        &self,
        index: usize,
        parameter: &str,
        read: impl FnOnce(&Value) -> Peek<T>,
    ) -> Peek<T> {
        let missing = none();
        let value = self.arguments.get(index).unwrap_or(&missing);
        self.in_context(parameter, read(value))
    }

    /// Reads an optional argument: `nil` and a missing argument give `None`.
    pub(crate) fn optional<T>(
        &self,
        index: usize,
        parameter: &str,
        read: impl FnOnce(&Value) -> Peek<T>,
    ) -> Peek<Option<T>> {
        let Some(value) = self.arguments.get(index) else {
            return Ok(None);
        };
        if is_none_or_nil(value) {
            return Ok(None);
        }
        self.in_context(parameter, read(value)).map(Some)
    }

    #[inline(never)]
    pub(crate) fn inlines(&self, index: usize, parameter: &str) -> Peek<Vec<Inline>> {
        self.required(index, parameter, |v| self.cx.inlines_fuzzy(v))
    }

    #[inline(never)]
    pub(crate) fn spandoc(&self, index: usize, parameter: &str) -> Peek<Node> {
        self.required(index, parameter, |v| self.cx.spandoc(v))
    }

    #[inline(never)]
    pub(crate) fn pandoc(&self, index: usize, parameter: &str) -> Peek<Pandoc> {
        self.required(index, parameter, |v| self.cx.pandoc(v))
    }

    #[inline(never)]
    pub(crate) fn text(&self, index: usize, parameter: &str) -> Peek<weavon_ast::Text> {
        self.required(index, parameter, |v| self.cx.text(v))
    }

    #[inline(never)]
    pub(crate) fn opt_text(&self, index: usize, parameter: &str) -> Peek<Option<weavon_ast::Text>> {
        self.optional(index, parameter, |v| self.cx.text(v))
    }

    #[inline(never)]
    pub(crate) fn integral(&self, index: usize, parameter: &str) -> Peek<i64> {
        self.required(index, parameter, |v| self.cx.integral(v))
    }

    #[inline(never)]
    pub(crate) fn opt_integral(&self, index: usize, parameter: &str) -> Peek<Option<i64>> {
        self.optional(index, parameter, |v| self.cx.integral(v))
    }
}

/// The value of a parameter that a script leaves out.
fn default_field(cx: &Cx, spec: Spec) -> Peek<Field> {
    let number = spec.default.unwrap_or_default();
    Ok(match spec.letter {
        b'a' => Field::Attr(None),
        b'k' => Field::Node(Node::new(
            cx,
            Kind::Caption,
            [Field::Blocks(Vec::new()), Field::Nil],
        )?),
        b'l' => Field::Node(from_defaults(cx, Kind::ListAttributes)?),
        b'n' => Field::Int(number),
        b't' => Field::Text(weavon_ast::Text::default()),
        b'B' => Field::Blocks(Vec::new()),
        b'C' | b'R' => Field::Nodes(Vec::new()),
        b'I' => Field::Inlines(Vec::new()),
        b'S' => Field::Nil,
        b'e' => Field::Meta(Box::new(Map::new())),
        letter => Constructor::default_of(letter).map_or(Field::Nil, Field::Constructor),
    })
}

fn from_defaults(cx: &Cx, kind: Kind) -> Peek<Node> {
    let fields: Peek<Vec<Field>> = kind.fields().map(|spec| default_field(cx, spec)).collect();
    Node::from_fields(cx, kind, fields?)
}

/// Runs the constructor `call.name`.
pub(crate) fn construct(call: &Call) -> Peek<Value> {
    let cx = call.cx;
    let lua = cx.lua;
    if let Some(kind) = Kind::from_name(call.name).filter(|kind| *kind <= Kind::Pandoc) {
        let mut fields = Vec::with_capacity(6);
        for (index, spec) in kind.fields().enumerate() {
            let read = |value: &Value| cx.field(spec.letter, value);
            let field = if spec.default.is_none() {
                call.required(index, spec.parameter, read)?
            } else {
                match call.optional(index, spec.parameter, read)? {
                    Some(field) => field,
                    None => default_field(cx, spec)?,
                }
            };
            fields.push(field);
        }
        return new_object(lua, Node::from_fields(cx, kind, fields)?);
    }
    let field = |parameter, letter| call.required(0, parameter, |value| cx.field(letter, value));
    let field = weavon_ast::match_name! { call.name,
        "Attr" => {
            let (id, classes, pairs) = (call.argument(0), call.argument(1), call.argument(2));
            Field::Node(cx.attr_arguments(&id, &classes, &pairs)?)
        },
        "AttributeList" => {
            let pairs = field("attribs", b'p')?;
            Field::Node(Node::new(cx, Kind::AttributeList, [pairs])?)
        },
        "Inlines" => field("inline_like_elements", b'I')?,
        "Blocks" => field("block_like_elements", b'B')?,
        "Meta" => field("meta", b'e')?,
        "MetaBlocks" => field("content", b'B')?,
        "MetaBool" => {
            let argument = call.argument(0);
            Field::Bool(!is_none_or_nil(&argument) && argument != Value::Boolean(false))
        },
        "MetaInlines" => field("inlines", b'I')?,
        "MetaList" => call
            .required(0, "values", |v| cx.list(v, |item| cx.smeta_value(item, 1)))
            .map(Field::List)?,
        // `cx.smeta` adds the context of the type `Meta`, which the
        // constructor `MetaMap` does not have.
        "MetaMap" => call
            .required(0, "key_value_map", |v| {
                cx.smeta(v).map_err(PeekError::pop_context)
            })
            .map(Field::Map)?,
        "MetaString" => field("s", b't')?,
        other => return Err(PeekError::throw(weavon_ast::join_text!(
            "pandoc.",
            other,
            " is not a constructor of Weavon"
        ))),
    };
    push::field(lua, &field)
}

/// Reads the version specifier of `pandoc.types.Version`: a string of
/// numbers with periods between them, one number, or a list of numbers.
pub(crate) fn version(cx: &Cx, value: &Value) -> Peek<Vec<i64>> {
    let parse = |text: &str| -> Option<Vec<i64>> {
        if text.is_empty() {
            return None;
        }
        text.split('.')
            .map(|part| {
                let valid = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
                valid.then(|| part.parse::<i64>().ok()).flatten()
            })
            .collect()
    };
    let read = || match value {
        Value::String(text) => {
            let text = text.text();
            parse(&text).ok_or_else(|| {
                PeekError::failure(weavon_ast::join_text!("could not parse as Version: ", text))
            })
        }
        Value::Integer(number) => Ok(vec![*number]),
        Value::Number(_) => cx.integral(value).map(|number| vec![number]),
        Value::Table(_) => cx.list(value, |item| cx.integral(item)),
        Value::UserData(_) => {
            (cx.object("Version", value)).map(|node| node.parts().unwrap_or_default().to_vec())
        }
        _ => Err(PeekError::failure("could not peek Version")),
    };
    retrieving("Version", read())
}
