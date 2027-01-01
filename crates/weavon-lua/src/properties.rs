//! The properties of each object type: the getter that converts one field
//! to Lua, and the setter that puts a Lua value into the field.
//!
//! The names and the types of the properties are in `tree/kind.rs`. The
//! rules are a port of the property tables of `pandoc-lua-marshal` 0.3.2.1.

use mlua::{Lua, Value};

use crate::peek::{Cx, Peek, PeekError};
use crate::push;
use crate::tree::{Field, Kind, Node};

/// Reads a value as the content of an element, which has one of five forms.
/// The first form that converts wins.
fn peek_content(cx: &Cx, value: &Value) -> Peek<Field> {
    let forms: [&dyn Fn() -> Peek<Field>; 5] = [
        &|| cx.field(b'I', value),
        &|| cx.field(b'L', value),
        &|| cx.field(b'B', value),
        &|| (cx.list(value, Cx::sblocks_fuzzy)).map(Field::Items),
        &|| (cx.list(value, Cx::sdefinition_item)).map(Field::Definitions),
    ];
    let mut result = Ok(Field::Nil);
    for form in forms {
        result = form();
        if !matches!(&result, Err(error) if error.is_failure()) {
            break;
        }
    }
    result
}

// A content of the wrong form gives an empty list and no error. The Haskell
// original raises its error with `throwM` in the list monad, and `throwM`
// of a list is the empty list. So Pandoc never shows the text "expected
// Inlines, got ...", and Weavon does the same.
fn content_as(cx: &Cx, kind: Kind, letter: u8, content: Field) -> Peek<Field> {
    let plain = |items| Node::new(cx, Kind::Plain, [Field::Inlines(items)]);
    Ok(match (letter, content) {
        (b'I', content @ Field::Inlines(_))
        | (b'B', content @ Field::Blocks(_))
        | (b'L', content @ Field::Lines(_))
        | (b'M', content @ Field::Items(_))
        | (b'D', content @ Field::Definitions(_)) => content,
        (b'B', Field::Inlines(items)) if kind.is_block() && !items.is_empty() => {
            Field::Blocks(vec![plain(items)?])
        }
        (b'M', Field::Blocks(blocks)) => {
            Field::Items(blocks.into_iter().map(|block| vec![block]).collect())
        }
        (b'M', Field::Lines(lines)) => {
            let mut items = Vec::with_capacity(lines.len());
            for line in lines {
                items.push(vec![plain(line)?]);
            }
            Field::Items(items)
        }
        (b'I', _) => Field::Inlines(Vec::new()),
        (b'B', _) => Field::Blocks(Vec::new()),
        (b'L', _) => Field::Lines(Vec::new()),
        (b'M', _) => Field::Items(Vec::new()),
        _ => Field::Definitions(Vec::new()),
    })
}

/// Returns the Lua value of a property of an object. The value is `nil`
/// when the object has no such property.
pub(crate) fn get_property(lua: &Lua, node: &Node, key: &str) -> Peek<Value> {
    let kind = node.kind();
    if let Some((index, _)) = kind.position(key) {
        return node
            .fields()
            .get(index)
            .map_or(Ok(Value::Nil), |field| push::field(lua, field));
    }
    if key == "tag" && (kind.is_element() || kind == Kind::Attr) {
        return push::text(lua, kind.name());
    }
    Ok(Value::Nil)
}

/// Puts a cached property value into the base of an object.
///
/// A key that is not a property that a script can write leaves the object
/// as it is. A value of the wrong form gives a Lua error, and so does a
/// property that only another element has.
pub(crate) fn set_property(
    cx: &Cx,
    node: Node,
    key: &str,
    value: &Value,
    colspecs_assigned: bool,
) -> Peek<Node> {
    let kind = node.kind();
    let own = kind.position(key);
    let Some(spec) = own
        .map(|(_, spec)| spec)
        .or_else(|| kind.field_of_family(key))
    else {
        return Ok(node);
    };
    let is_content = key == "content";
    let field = match (spec.letter, value) {
        _ if is_content => peek_content(cx, value),
        (b'S', Value::Nil) => Ok(Field::Nil),
        // The constructor also takes one table body in the place of a list.
        (b'b', _) => (cx.list(value, Cx::stable_body_fuzzy)).map(Field::Nodes),
        (letter, _) => cx.field(letter, value),
    };
    // Pandoc raises the error of the value with `forcePeek`.
    let mut field = field.map_err(PeekError::thrown)?;
    let Some((index, _)) = own else {
        return Err(PeekError::throw(weavon_ast::join_text!(
            "Trying to set unavailable property ",
            key,
            "."
        )));
    };
    if is_content {
        field = content_as(cx, kind, spec.letter, field)?;
    }
    if kind == Kind::Table
        && key == "colspecs"
        && !colspecs_assigned
        && let Some(Field::ColSpecs(existing)) = node.fields().get(index)
        && existing.is_automatic()
        && let Field::ColSpecs(incoming) = &field
        && existing == incoming
    {
        field = Field::ColSpecs(existing.clone());
    }
    node.with_field(cx, index, field)
}
