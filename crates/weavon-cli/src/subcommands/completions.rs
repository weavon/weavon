use crate::Result;
use crate::cold_text::MessageId;
use weavon::ast::SortCold as _;

use super::args::{Arg, Args};
use super::topic;
use crate::info::{input_formats, output_formats};

/// The shells that have a script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shell {
    Bash,
    Zsh,
    Fish,
    Powershell,
}

const SHELLS: [(&str, Shell); 4] = [
    ("bash", Shell::Bash),
    ("zsh", Shell::Zsh),
    ("fish", Shell::Fish),
    ("powershell", Shell::Powershell),
];

pub(super) const INSTALL: [(&str, MessageId); 4] = [
    (
        "bash",
        text_id!("weavon completions bash > ~/.local/share/bash-completion/completions/weavon"),
    ),
    (
        "zsh",
        text_id!("weavon completions zsh > \"${fpath[1]}/_weavon\""),
    ),
    (
        "fish",
        text_id!("weavon completions fish > ~/.config/fish/completions/weavon.fish"),
    ),
    (
        "powershell",
        text_id!("weavon completions powershell >> $PROFILE"),
    ),
];

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("completions", arguments);
    let mut shell = None;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(_) => return Err(args.unknown()),
            Arg::Positional(word) if shell.is_none() => shell = Some(parse_shell(word)?),
            Arg::Positional(word) => return Err(args.extra(word)),
        }
    }
    let shell = shell.ok_or_else(|| {
        opt_err!(
            "weavon completions: a SHELL is necessary (bash, zsh, fish or powershell).\n\
             Try weavon completions --help for more information."
        )
    })?;
    crate::write_output(script(shell).as_bytes())?;
    Ok(0)
}

fn parse_shell(word: &str) -> Result<Shell> {
    SHELLS
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, shell)| *shell)
        .ok_or_else(|| {
            opt_err!(
                "weavon completions: unknown shell '{}'. Use bash, zsh, fish or powershell.\n\
                 Try weavon completions --help for more information.",
                word
            )
        })
}

fn script(shell: Shell) -> &'static str {
    match shell {
        Shell::Bash=>cold!("_weavon() {
  local line
  COMPREPLY=()
  while IFS= read -r line; do COMPREPLY+=(\"$line\"); done < <(weavon __complete \"${COMP_WORDS[@]:1:COMP_CWORD}\")
}
complete -o default -F _weavon weavon
"),
        Shell::Zsh=>cold!("#compdef weavon
local -a suggestions
suggestions=(\"${(@f)$(weavon __complete \"${words[@]:1:$((CURRENT-1))}\")}\")
compadd -- \"${suggestions[@]}\" || _files
"),
        Shell::Fish=>cold!("function __weavon
    set -l words (commandline -opc)
    command weavon __complete $words[2..] \"$(commandline -ct)\"
end
complete -c weavon -a '(__weavon)'
"),
        Shell::Powershell=>cold!("Register-ArgumentCompleter -Native -CommandName 'weavon' -ScriptBlock {
  param($wordToComplete, $commandAst, $cursorPosition)
  $tokens = @($commandAst.CommandElements | Select-Object -Skip 1 | Where-Object { $_.Extent.EndOffset -lt $cursorPosition } | ForEach-Object { $_.Extent.Text })
  weavon __complete @tokens \"$wordToComplete\"
}
"),
    }
}

#[cold]
#[inline(never)]
pub(crate) fn complete(args: &[String]) -> Result<i32> {
    let (prefix, prior) = args
        .split_last()
        .map_or(("", &[][..]), |(last, rest)| (last.as_str(), rest));
    if prior.iter().any(|s| s == "--") {
        return Ok(0);
    }
    let prior = super::registry::command_args(match prior {
        [rest @ .., last] if last == "=" => rest,
        _ => prior,
    });
    let (inline, prefix) = prefix.split_once('=').map_or(("", prefix), |(k, v)| (k, v));
    let prev = if inline.is_empty() {
        prior.last().map_or("", String::as_str)
    } else {
        inline
    };
    let root = prior.first().map_or("convert", String::as_str);
    let matched = super::complete_path(prior);
    let mut out = String::new();
    let mut add = |s: &str| {
        if !s.is_empty() && s.starts_with(prefix) {
            if !inline.is_empty() {
                out.push_str(inline);
                out.push('=');
            }
            out.push_str(s);
            out.push('\n');
        }
    };
    if prev.starts_with('-') && (super::takes_value(root, prev) || prev == "--compat") {
        let mut values = "";
        let mut specificity = 0u8;
        let path = matched.map_or("", |(canonical, _)| canonical);
        let handler = matched.map_or(root, |(_, handler)| handler);
        for line in topic("choices").lines() {
            if let Some((key, list)) = line.split_once('\t')
                && let Some((scope, flag)) = key.rsplit_once(' ')
                && flag == prev
            {
                let rank = if !path.is_empty() && scope == path {
                    3
                } else if scope == root || scope == handler {
                    2
                } else if scope == "*" {
                    1
                } else {
                    0
                };
                if rank > specificity {
                    specificity = rank;
                    values = list;
                }
            }
        }
        let mut formats = Vec::new();
        match values {
            "inputs" => {
                formats.extend(input_formats());
                formats.extend_from_slice(weavon::formats::native_reader_names());
            }
            "outputs" => {
                formats.extend(output_formats());
                formats.extend_from_slice(weavon::formats::native_writer_names());
            }
            "engines" => {
                formats.extend_from_slice(&weavon_pdf::PDF_ENGINES);
                formats.push(weavon_pdf::EMBEDDED_ENGINE);
            }
            _ => {
                for s in values.split(' ') {
                    add(s);
                }
            }
        }
        formats.sort_cold();
        formats.dedup();
        for s in formats {
            add(s);
        }
    } else if prefix.starts_with('-') {
        let flags = if let Some((path, handler)) = matched {
            let scoped = topic(&weavon_data::concat2("flags +", path));
            if !scoped.is_empty() {
                scoped
            } else {
                let handler_scoped = topic(&weavon_data::concat2("flags +", handler));
                if !handler_scoped.is_empty() {
                    handler_scoped
                } else {
                    topic(&weavon_data::concat2("flags ", handler))
                }
            }
        } else if root.starts_with('-') || prior.is_empty() || !super::words().any(|w| w == root) {
            topic("flags convert")
        } else {
            topic(&weavon_data::concat2("flags ", root))
        };
        for s in flags.split(' ') {
            add(s);
        }
    } else if prev == "completions" {
        for (name, _) in SHELLS {
            add(name);
        }
    } else {
        let parent = match prior {
            [first, rest @ ..] if first == "help" => rest,
            _ => prior,
        }
        .join(" ");
        for path in topic("paths").lines() {
            let (base, word) = path.rsplit_once(' ').unwrap_or(("", path));
            if base == parent {
                add(word);
            }
        }
    }
    crate::write_output(out.as_bytes())?;
    Ok(0)
}
