//! The folders that `\graphicspath` in the raw TeX of a Markdown document
//! adds to the resource path.

use weavon_ast::Text;
use weavon_core::{Context, Extension, Extensions};

use super::{Caller, CommandClass, MAX_RAW_LENGTH, bounded, command_class};
use crate::parse::{self, COLD_HOOKS, Cold, MacroState, Parser, R, Rounds, new_parser};
use crate::tokens::{Kind, KindTag, Tok};

/// Reads raw TeX texts of a Markdown document in order with the LaTeX
/// reader, as Pandoc does, and returns the folders that `\graphicspath` adds
/// to the resource path. With `latex_macros`, a definition applies to the
/// texts after it.
pub fn graphicspath_folders<'t>(
    texts: impl IntoIterator<Item = &'t str>,
    latex_macros: bool,
) -> Vec<Text> {
    graphicspath_folders_by_use(
        texts.into_iter().map(|text| (text, RawUse::Kept)),
        latex_macros,
    )
}

/// What Pandoc does with a raw TeX text of a Markdown document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawUse {
    /// Pandoc writes the text to the document as raw TeX.
    Kept,
    /// Pandoc drops the text, because a block before it ends a table cell, a
    /// link or a title. It still reads the block commands at the start.
    Dropped,
}

/// Does the work of [`graphicspath_folders`] for texts with their use.
pub fn graphicspath_folders_by_use<'t>(
    texts: impl IntoIterator<Item = (&'t str, RawUse)>,
    latex_macros: bool,
) -> Vec<Text> {
    graphicspath_folders_within(texts, latex_macros, &Context::pure())
}

/// Does the work of [`graphicspath_folders_by_use`] with the deadline, the
/// cancel token and the limits of `context`. After the deadline or a cancel, the
/// result has only the folders so far.
pub fn graphicspath_folders_within<'t>(
    texts: impl IntoIterator<Item = (&'t str, RawUse)>,
    latex_macros: bool,
    context: &Context,
) -> Vec<Text> {
    let caller = Caller::new(context);
    let mut extensions = Extensions::empty();
    if latex_macros {
        extensions.enable(Extension::LatexMacros);
    }
    let mut state = MacroState::default();
    let mut folders = Vec::new();
    for (text, raw_use) in texts {
        let text = match raw_use {
            RawUse::Kept if text.len() > MAX_RAW_LENGTH => continue,
            RawUse::Kept => text,
            RawUse::Dropped => bounded(text),
        };
        let Some(mut context) = caller.context() else {
            break;
        };
        let start = context.state.resource_path.len();
        if let Ok(mut parser) = new_parser(text, extensions, &mut context)
            && Cold(&mut parser)
                .set_macro_state(std::mem::take(&mut state))
                .is_ok()
        {
            let _ = match raw_use {
                RawUse::Kept => Cold(&mut parser).document().map(drop),
                RawUse::Dropped => read_block_commands(&mut parser),
            };
            state = Cold(&mut parser).take_macro_state().unwrap_or_default();
        }
        folders.extend(context.state.resource_path.drain(start..));
    }
    folders
}

/// How Pandoc reads a command in a text that it drops after a block. The rules
/// are from black-box runs.
enum DroppedCommand {
    /// A raw block with this number of argument groups at most.
    Raw { groups: usize },
    /// A block of the LaTeX reader.
    Block,
    /// A command that starts a run of unknown commands.
    Unknown,
    /// Content that makes no block.
    Inline,
}

impl DroppedCommand {
    fn new(name: &str) -> Self {
        weavon_ast::match_name! { name,
            "par" => Self::Raw { groups: 0 },
            "input" | "subfile" | "opening" | "closing" | "signature" | "frametitle"
            | "framesubtitle" => Self::Raw { groups: 1 },
            "newpage" | "clearpage" | "pagebreak" | "vspace" | "hspace" | "addcontentsline"
            | "markboth" | "markright" => Self::Raw { groups: usize::MAX },
            "" | "index" | "label" => Self::Inline,
            _ => match command_class(name) {
                _ if name == "begin" || parse::is_definition(name) => Self::Block,
                CommandClass::Block => Self::Block,
                CommandClass::BlockOrInline | CommandClass::Unknown => Self::Unknown,
                CommandClass::Inline => Self::Inline,
            }
        }
    }
}

fn read_block_commands(parser: &mut Parser) -> R<()> {
    parser.math_mode = Some(false);
    let mut blocks = Vec::new();
    let mut rounds = Rounds::default();
    // True after an unknown command, until a line end, `\graphicspath` or
    // `\newtheorem`. Pandoc reads the commands of this run as one raw text.
    // A space after an argument in the run ends the read.
    let mut in_run = false;
    loop {
        parser.round(&mut rounds)?;
        let Some(tok) = parser.peek_raw() else {
            return Ok(());
        };
        let is_group_word = tok.is_group_word();
        let word = if tok.tag() == KindTag::Par && parser.tok_text(tok).starts_with('\\') {
            "par".into()
        } else if matches!(tok.tag(), KindTag::Space | KindTag::Newline | KindTag::Par) {
            in_run &= tok.tag() == KindTag::Space;
            parser.bump();
            continue;
        } else {
            parser.tok_word_cow(tok).unwrap_or_default()
        };
        let start = parser.raw_position();
        let command = if is_group_word {
            DroppedCommand::Unknown
        } else {
            DroppedCommand::new(&word)
        };
        match command {
            DroppedCommand::Inline => return Ok(()),
            DroppedCommand::Raw { groups } => raw_arguments(parser, groups)?,
            DroppedCommand::Unknown => raw_arguments(parser, usize::MAX)?,
            DroppedCommand::Block if word == "begin" => {
                let name = parser.environment_name_ahead_cow().unwrap_or_default();
                if in_run || (COLD_HOOKS.begin_environment)(parser, &name, &mut blocks, false)? {
                    return Ok(());
                }
            }
            DroppedCommand::Block => {
                if !(COLD_HOOKS.block_command)(parser, &word, &mut blocks)? {
                    return Ok(());
                }
            }
        }
        in_run |= matches!(command, DroppedCommand::Unknown);
        in_run &= !matches!(&*word, "graphicspath" | "newtheorem");
        if space_follows_argument(parser, start) && in_run {
            return Ok(());
        }
    }
}

/// Reads a command with its star, its options and `groups` groups at most. With
/// `usize::MAX`, it reads the arguments that `raw_inline_suffix` reads.
fn raw_arguments(parser: &mut Parser, groups: usize) -> R<()> {
    parser.bump();
    parser.skip_spaces();
    parser.star();
    parser.skip_spaces();
    if groups == usize::MAX {
        return (COLD_HOOKS.raw_inline_suffix)(parser);
    }
    while parser.skip_bracket_tokens() {
        parser.skip_spaces();
    }
    for _ in 0..groups {
        if (parser.peek_raw()).is_some_and(|tok| tok.literal_tag() == KindTag::Open) {
            parser.argument_tokens();
        }
    }
    Ok(())
}

/// Gives back the blanks and the comments after the command at `start`, so that
/// the loop reads them. Returns true when a space follows the last argument and
/// that argument is no option.
fn space_follows_argument(parser: &mut Parser, start: usize) -> bool {
    let is_blank = |tok: &Tok| {
        matches!(
            tok.tag(),
            KindTag::Space | KindTag::Newline | KindTag::Par | KindTag::Comment
        )
    };
    if !parser.pending.is_empty() {
        return false;
    }
    let arguments = parser
        .tokens
        .get(start + 1..parser.position)
        .unwrap_or_default();
    let blanks = arguments
        .iter()
        .rev()
        .take_while(|tok| is_blank(tok))
        .count();
    let is_argument = (arguments.iter().rev().nth(blanks))
        .is_some_and(|tok| !matches!(tok.kind(), Kind::Other(']' | '*')));
    parser.position -= blanks;
    is_argument && (parser.peek_raw()).is_some_and(|tok| tok.tag() == KindTag::Space)
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_core::CancelToken;

    #[test]
    fn a_cancel_of_the_caller_stops_the_search_for_folders() {
        let mut context = Context::pure();
        let texts = [r"\graphicspath{{a/}}", r"\graphicspath{{b/}}"];
        let mut folders = |cancel_at: usize| {
            let token = CancelToken::new();
            context.set_cancel_token(Some(token.clone()));
            let texts = texts.iter().enumerate().map(|(i, text)| {
                if i == cancel_at {
                    token.cancel();
                }
                (*text, RawUse::Kept)
            });
            graphicspath_folders_within(texts, true, &context)
        };
        assert_eq!(folders(2), ["a/", "b/"]);
        assert_eq!(folders(1), ["a/"]);
    }

    #[test]
    fn a_dropped_text_is_read_to_the_first_command_that_makes_no_block() {
        for (before, found) in [
            (r"\input{a}", true),
            (r"\input{a}{b}", false),
            (r"\vspace{1em}{b} \newpage", true),
            (r"\foo \vspace{1em}\newpage", true),
            (r"\foo \vspace{1em} \newpage", false),
            (r"\foo \title{t}", true),
            (r"\foo \title{t} ", false),
            (r"\foo<1> ", false),
            (r"\foo[a] ", true),
            (r"\foo \begin{x}y\end{x}", false),
            (r"\newpage \begin{x}y\end{x}", true),
            (r"\section{q}\label{x}", true),
            (r"\newpage\label{x}", false),
            (r"\section{q} \par* ", true),
            (r"\par{b}", false),
            (r"\hl{a}", false),
            ("\\section{q} % a\n", false),
        ] {
            let text = format!(r"{before}\graphicspath{{{{sub/}}}}");
            let folders = graphicspath_folders_by_use([(&*text, RawUse::Dropped)], true);
            assert_eq!(!folders.is_empty(), found, "{text}");
        }
    }
}
