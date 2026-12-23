//! A bounded TeX and e-TeX macro engine.
//!
//! [`Engine`] reads TeX input, expands macros and runs assignments, as the
//! TeXbook and the e-TeX manual describe. It gives each command that builds
//! boxes, lists or pages to the caller as an [`Event`] with a complete operand.
//! The engine keeps the [`Mode`], but it builds no box, no page and no output
//! file. The dimensions of a box with contents are thus zero.
//!
//! - A macro compiles to a match program and a replacement program of 32-bit
//!   words. A call puts the replacement program on the input stack and copies
//!   no token of it.
//! - One table holds the names and the operation codes of all primitives.
//! - Each step pays from one budget of [`Limits::steps`], so each run ends.
//! - Files come from the [`Host`](weavon_core::Host) only. The files that a
//!   program writes stay in memory.
//! - [`Encoding::Utf8`] makes each character one token. The LaTeX kernel reads
//!   UTF-8 text as bytes and thus needs [`Encoding::Bytes`].
//!
//! ```
//! use weavon_core::PureHost;
//! use weavon_tex::{Config, Engine};
//!
//! let mut host = PureHost::default();
//! let mut engine = Engine::new(&mut host, Config::default())?;
//! engine.push_text(
//!     "example",
//!     r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6
//!       \def\greet#1.{Hello #1}\greet TeX.\number\numexpr 6*7\relax",
//! )?;
//! assert_eq!(engine.run_text()?, "Hello TeX42");
//! # Ok::<(), weavon_tex::Halt>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod assign;
mod budget;
mod command;
mod conditional;
mod engine;
mod error;
mod execute;
mod expand;
mod expr;
mod files;
mod fonts;
mod list;
mod macros;
mod mouth;
mod primitives;
mod scaled;
mod scan;
mod store;
#[cfg(test)]
mod termination;
mod text;
mod token;

pub use budget::Limits;
pub use command::{BoxSpec, Operand};
pub use engine::{Config, Engine};
pub use error::{Diagnostic, Halt, Limit, Problem};
pub use execute::Event;
pub use list::{GroupKind, Mode};
pub use mouth::Encoding;
pub use primitives::Command;
pub use scaled::{Glue, Order, Scaled};
pub use token::{Cat, Token, TokenList};
