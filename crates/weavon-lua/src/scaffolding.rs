//! The conversions of `pandoc.scaffolding.Writer`. `prelude.lua` holds the
//! control flow.

use mlua::Value;
use weavon_templates::Val;

use crate::construct::Call;
use crate::peek::{Peek, is_none_or_nil};
use crate::typed::host;
use crate::{layout, options, push, template};

pub(crate) fn call(call: &Call) -> Peek<Value> {
    let (cx, lua) = (call.cx, call.cx.lua);
    let name = call.name;
    // Pandoc gives these functions no name, so their messages end with a space.
    let call = &Call { name: "", ..*call };
    weavon_ast::match_name! { name,
        "inline" => push::node(lua, &call.required(0, name, |v| cx.sinline_fuzzy(v))?),
        "block" => push::node(lua, &call.required(0, name, |v| cx.sblock_fuzzy(v))?),
        "inlines" => {
            let items = call.required(0, name, |v| cx.list(v, |v| cx.sinline(v)))?;
            push::nodes(lua, "Inlines", &items)
        },
        "blocks" => {
            let items = call.required(0, name, |v| cx.list(v, |v| cx.sblock(v)))?;
            push::nodes(lua, "Blocks", &items)
        },
        "sep" => {
            let sep = call.optional(1, name, |v| layout::read_result(cx, v))?;
            layout::userdata(lua, sep.unwrap_or_else(weavon_layout::blankline))
        },
        "doc" => push::node(lua, &call.spandoc(0, name)?),
        "opts" => {
            let opts = call.optional(1, name, |v| options::writer_argument(cx, v))?;
            let (opts, extensions) = opts.unwrap_or_default();
            options::writer_object(cx, &opts, extensions.as_deref())
        },
        "result" => {
            let value = call.argument(0);
            if host::<layout::LuaDoc>(lua, &value).is_some() {
                return Ok(value);
            }
            layout::userdata(lua, layout::read_result(cx, &value)?)
        },
        _ => {
            let (body, context, variables) =
                (call.argument(0), call.argument(1), call.argument(3));
            let mut context = if is_none_or_nil(&context) {
                weavon_templates::Context::new()
            } else if is_none_or_nil(&variables) {
                template::context(cx, &context)?
            } else {
                let mut merged = template::metadata_context(cx, &context)?;
                merged.0.extend(template::context(cx, &variables)?.0);
                merged
            };
            let source = call.argument(2);
            if is_none_or_nil(&source) {
                return Ok(body);
            }
            let body = Val::from(layout::read(cx, &body)?);
            // Pandoc adds the body to the values that the context has for it.
            let body = match context.0.remove("body") {
                None => body,
                Some(Val::List(mut values)) => {
                    values.push(body);
                    Val::List(values)
                }
                Some(value) => Val::List(vec![value, body]),
            };
            context.insert("body", body);
            template::apply(cx, &template::extract_template(cx, &source)?, &context)
        }
    }
}
