//! Scoped access to the conversion context for Lua functions.

use std::cell::RefCell;

use mlua::Value;
use weavon_core::Context;

use crate::construct::Call;
use crate::convert::LuaContext;
use crate::filter::{BUSY, FilterEnvironment, borrow};
use crate::peek::{Cx, Peek, PeekError};
use crate::push;
use crate::runtime::Mode;

pub(crate) struct Host<'a, 'context> {
    pub(crate) cx: &'a Cx<'a>,
    pub(crate) environment: &'a FilterEnvironment,
    context: &'a RefCell<&'context mut Context>,
}

impl<'a, 'context> Host<'a, 'context> {
    pub(crate) fn new(
        cx: &'a Cx<'a>,
        environment: &'a FilterEnvironment,
        context: &'a RefCell<&'context mut Context>,
    ) -> Self {
        Self {
            cx,
            environment,
            context,
        }
    }

    /// Borrows the context for a step that does not call Lua code.
    pub(crate) fn context<T>(&self, step: impl FnOnce(&mut Context) -> Peek<T>) -> Peek<T> {
        step(*borrow(self.context, BUSY)?)
    }

    /// Runs a step with the system access for the current Lua mode.
    pub(crate) fn system<T>(&self, step: impl FnOnce(&mut Context) -> Peek<T>) -> Peek<T> {
        let mut context = borrow(self.context, BUSY)?;
        step(&mut LuaContext::with_system(self.environment, &mut context))
    }

    /// Returns an error if an operation requires full mode.
    #[inline(never)]
    pub(crate) fn require_full(&self, name: &str) -> Peek<()> {
        if self.environment.mode == Mode::Full {
            Ok(())
        } else {
            Err(PeekError::throw(weavon_ast::join_text!(
                name,
                " needs the system functions of full mode"
            )))
        }
    }
}

pub(crate) fn call(host: &Host, module: &str, call: &Call) -> Peek<Vec<Value>> {
    let handler: fn(&Host, &Call) -> Peek<Vec<Value>> = weavon_ast::match_name! { module,
        "mediabag" => crate::mediabag::call,
        "log" => crate::log::call,
        "zip" => crate::zip::call,
        "filters" => crate::run_filter::call,
        "state" => crate::state::call,
        "template" => |host, call| {
            host.system(|context| crate::template::file(call, context)).and_then(push::one)
        },
        "references" => crate::references::call,
        other => return Err(PeekError::throw(weavon_ast::join_text!(
            "internal error: unknown host module ",
            other
        ))),
    };
    handler(host, call)
}

#[cold]
#[inline(never)]
pub(crate) fn missing(module: &str, name: &str) -> PeekError {
    PeekError::throw(weavon_ast::join_text!(
        module,
        ".",
        name,
        " is not implemented in Weavon"
    ))
}
