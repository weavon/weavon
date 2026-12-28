//! `weavon completions`: shell completion scripts for native mode.
//!
//! The scripts come from the option tables, the subcommand list and the
//! format lists of this program, so a new option or format needs no change
//! here. Weavon writes its own scripts. The scripts of Pandoc are GPL text.
//! `--bash-completion` keeps its compat-mode script.

use crate::Result;
use crate::cold_text::MessageId;
use crate::lists::{CollectVec as _, PushAll as _};
use std::fmt::Write as _;
use weavon::ast::SortCold as _;

use super::Subcommand;
use super::args::{Arg, Args};
use crate::info::{input_formats, output_formats};

const KNOWN: MessageId = text_id!("help");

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

/// The command that installs the script of each shell, as [`USAGE`] shows
/// it. `weavon setup` prints the line of the current shell.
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

/// What an option takes after its name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    /// A flag, or an option whose value can only follow `=`.
    None,
    /// A file or a folder.
    Path,
    /// Text that the script cannot complete.
    Text,
    /// One word of a fixed list.
    Words(Vec<&'static str>),
}

/// One option with all its spellings (`-f`, `--from`, `-r`, `--read`).
#[derive(Debug)]
struct Flag {
    names: Vec<String>,
    value: Value,
}

/// The things that the scripts complete.
struct Model {
    commands: Vec<(&'static str, &'static str)>,
    flags: Vec<Flag>,
}

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("completions", KNOWN, arguments);
    let mut shell = None;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name, _) => return Err(args.unknown(name)),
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
    crate::write_stdout(script(shell, &model()).as_bytes())?;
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

fn sorted(
    first: impl IntoIterator<Item = &'static str>,
    second: &[&'static str],
) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = first
        .into_iter()
        .chain(second.iter().copied())
        .collect_vec();
    names.sort_cold();
    names.dedup();
    names
}

/// Returns the completion of the value of an option.
fn value_of(long: &str, arg: Option<&'static str>) -> Value {
    match long {
        "from" => {
            return Value::Words(sorted(
                input_formats(),
                weavon::formats::native_reader_names(),
            ));
        }
        "to" => {
            return Value::Words(sorted(
                output_formats(),
                weavon::formats::native_writer_names(),
            ));
        }
        "pdf-engine" => {
            return Value::Words(sorted(
                weavon_pdf::PDF_ENGINES.iter().copied(),
                &[weavon_pdf::EMBEDDED_ENGINE],
            ));
        }
        _ => {}
    }
    match arg {
        None => Value::None,
        Some("FILE" | "PATH" | "SCRIPTPATH" | "STYLE|FILE" | "DIRECTORY" | "DIR") => Value::Path,
        Some(words)
            if words.contains('|')
                && words.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b"|-.".contains(&b)
                }) =>
        {
            Value::Words(words.split('|').collect_vec())
        }
        Some(_) => Value::Text,
    }
}

fn model() -> Model {
    let mut commands: Vec<(&'static str, &'static str)> = vec![(
        "convert",
        "Convert files or stdin (explicit alias for default action)",
    )];
    commands.push_all(
        Subcommand::ALL
            .iter()
            .filter(|command| !command.hidden())
            .filter(|command| super::index::built(**command))
            .map(|command| (command.name(), command.summary())),
    );
    if cfg!(feature = "server") {
        commands.push(super::SERVER);
    }
    let mut flags = vec![Flag {
        names: vec!["--compat".to_owned()],
        value: Value::Words(vec!["native", "pandoc-3.15", "pandoc-3.14", "pandoc-3.13"]),
    }];
    for def in crate::opts::OPTIONS {
        let arg = match def.arg() {
            crate::opts::Arg::Required(name) => Some(name),
            crate::opts::Arg::None | crate::opts::Arg::Optional(_) => None,
        };
        let names = def
            .short()
            .chars()
            .map(|c| format!("-{c}"))
            .chain(
                def.long_names()
                    .map(|name| weavon_data::concat2("--", name)),
            )
            .collect_vec();
        let value = value_of(def.first_long(), arg);
        flags.push(Flag { names, value });
    }
    for def in crate::native::native_options() {
        let names = def
            .short
            .map(|c| format!("-{c}"))
            .into_iter()
            .chain(std::iter::once(weavon_data::concat2("--", def.long)))
            .collect_vec();
        // An optional argument comes only after `=`, so the next word is
        // not its value.
        let value = if def.optional {
            Value::None
        } else {
            value_of(def.long, def.value)
        };
        flags.push(Flag { names, value });
    }
    Model { commands, flags }
}

fn script(shell: Shell, model: &Model) -> String {
    match shell {
        Shell::Bash => bash(model),
        Shell::Zsh => zsh(model),
        Shell::Fish => fish(model),
        Shell::Powershell => powershell(model),
    }
}

fn shell_names() -> String {
    SHELLS.map(|(name, _)| name).join(" ")
}

fn all_names(model: &Model) -> String {
    let names: Vec<&str> = model
        .flags
        .iter()
        .flat_map(|flag| flag.names.iter().map(String::as_str))
        .collect_vec();
    names.join(" ")
}

fn command_names(model: &Model) -> String {
    let names: Vec<&str> = model.commands.iter().map(|(name, _)| *name).collect_vec();
    names.join(" ")
}

fn bash(model: &Model) -> String {
    let mut cases = String::new();
    let mut takes_value = Vec::new();
    for flag in &model.flags {
        match &flag.value {
            Value::None => {}
            Value::Path | Value::Text => takes_value.extend(flag.names.iter().map(String::as_str)),
            Value::Words(words) => {
                cases.push_str(&say!(
                    "        {}) words=\"{}\" ;;\n",
                    flag.names.join("|"),
                    words.join(" ")
                ));
            }
        }
    }
    cases.push_str(&say!("        {}) return 0 ;;\n", takes_value.join("|")));
    crate::cold_text::get(crate::cold_text::COMPLETIONS_BASH)
        .replace("__CASES__", &cases)
        .replace("__OPTIONS__", &all_names(model))
        .replace("__COMMANDS__", &command_names(model))
        .replace("__SHELLS__", &shell_names())
}

fn zsh(model: &Model) -> String {
    let mut commands = String::new();
    for (name, summary) in &model.commands {
        let _ = writeln!(commands, "    '{name}:{summary}'");
    }
    let mut cases = String::new();
    let mut paths = Vec::new();
    let mut texts = Vec::new();
    for flag in &model.flags {
        match &flag.value {
            Value::None => {}
            Value::Path => paths.extend(flag.names.iter().map(String::as_str)),
            Value::Text => texts.extend(flag.names.iter().map(String::as_str)),
            Value::Words(words) => {
                cases.push_str(&say!(
                    "    ({}) compadd -- {}; return ;;\n",
                    flag.names.join("|"),
                    words.join(" ")
                ));
            }
        }
    }
    cases.push_str(&say!("    ({}) _files; return ;;\n", paths.join("|")));
    cases.push_str(&say!("    ({}) return 0 ;;\n", texts.join("|")));
    crate::cold_text::get(crate::cold_text::COMPLETIONS_ZSH)
        .replace("__COMMANDS__", &commands)
        .replace("__CASES__", &cases)
        .replace("__OPTIONS__", &all_names(model))
        .replace("__SHELLS__", &shell_names())
}

fn fish(model: &Model) -> String {
    let mut text =
        String::from("# Fish completion for weavon. Generated by `weavon completions fish`.\n");
    for (name, summary) in &model.commands {
        text.push_str(&say!(
            "complete -c weavon -n __fish_use_subcommand -a {} -d '{}'\n",
            name,
            summary
        ));
    }
    text.push_str(&say!(
        "complete -c weavon -n '__fish_seen_subcommand_from completions' -f -a '{}'\n",
        shell_names()
    ));
    for flag in &model.flags {
        text.push_str("complete -c weavon");
        for name in &flag.names {
            match name.strip_prefix("--") {
                Some(long) => {
                    let _ = write!(text, " -l {long}");
                }
                None => {
                    let _ = write!(text, " -s {}", &name[1..]);
                }
            }
        }
        match &flag.value {
            Value::None => {}
            Value::Path => text.push_str(" -r -F"),
            Value::Text => text.push_str(" -x"),
            Value::Words(words) => {
                let _ = write!(text, " -x -a '{}'", words.join(" "));
            }
        }
        text.push('\n');
    }
    text
}

fn powershell_list(words: &[&str]) -> String {
    let quoted: Vec<String> = words
        .iter()
        .map(|word| weavon_data::concat3("'", word, "'"))
        .collect_vec();
    weavon_data::concat3("@(", &(quoted.join(", ")), ")")
}

fn powershell(model: &Model) -> String {
    let mut commands = String::new();
    for (name, summary) in &model.commands {
        commands.push_str(&say!("        '{}' = '{}'\n", name, summary));
    }
    let names: Vec<&str> = model
        .flags
        .iter()
        .flat_map(|flag| flag.names.iter().map(String::as_str))
        .collect_vec();
    let mut cases = String::new();
    for flag in &model.flags {
        let names = powershell_list(&flag.names.iter().map(String::as_str).collect_vec());
        match &flag.value {
            Value::None => {}
            Value::Path | Value::Text => {
                cases.push_str(&say!("        { $_ -cin {} } { return }\n", names));
            }
            Value::Words(words) => {
                cases.push_str(&say!(
                    "        { $_ -cin {} } { $candidates = {}; break }\n",
                    names,
                    powershell_list(words)
                ));
            }
        }
    }
    crate::cold_text::get(crate::cold_text::COMPLETIONS_PS1)
        .replace("__COMMANDS__", &commands)
        .replace("__OPTIONS__", &powershell_list(&names))
        .replace("__CASES__", &cases)
        .replace(
            "__SHELLS__",
            &powershell_list(&SHELLS.map(|(name, _)| name)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag<'a>(model: &'a Model, name: &str) -> &'a Flag {
        model
            .flags
            .iter()
            .find(|flag| flag.names.iter().any(|n| n == name))
            .unwrap_or_else(|| panic!("{name} is in the model"))
    }

    #[test]
    fn the_model_maps_option_values_to_completions() {
        let model = model();
        let Value::Words(inputs) = &flag(&model, "--from").value else {
            panic!("--from completes words");
        };
        assert!(inputs.contains(&"markdown") && inputs.contains(&"obsidian"));
        let Value::Words(outputs) = &flag(&model, "-t").value else {
            panic!("-t completes words");
        };
        assert!(outputs.contains(&"html5") && outputs.contains(&"llm-markdown"));
        let Value::Words(engines) = &flag(&model, "--pdf-engine").value else {
            panic!("--pdf-engine completes words");
        };
        assert!(engines.contains(&"embedded") && engines.contains(&"typst"));
        assert_eq!(
            flag(&model, "--compat").value,
            Value::Words(vec!["native", "pandoc-3.15", "pandoc-3.14", "pandoc-3.13"])
        );
        assert_eq!(
            flag(&model, "--diagnostics").value,
            Value::Words(vec!["human", "json", "sarif"])
        );
        assert_eq!(
            flag(&model, "--filter-api").value,
            Value::Words(vec!["1.22", "1.24"])
        );
        assert_eq!(flag(&model, "-o").value, Value::Path);
        assert_eq!(flag(&model, "--lua-filter").value, Value::Path);
        assert_eq!(flag(&model, "-M").value, Value::Text);
        for name in [
            "--clean",
            "--main-content",
            "--math-svg",
            "-C",
            "--citeproc",
            "--sandbox",
        ] {
            assert_eq!(flag(&model, name).value, Value::None, "{name}");
        }
        assert_eq!(flag(&model, "-f").names, ["-f", "-r", "--from", "--read"]);
    }

    #[test]
    fn each_script_names_each_command_and_option() {
        let model = model();
        for (_, shell) in SHELLS {
            let text = script(shell, &model);
            for word in [
                "build",
                "watch",
                "doctor",
                "completions",
                "from",
                "pdf-engine",
            ] {
                assert!(text.contains(word), "{shell:?}: {word}");
            }
            assert!(text.contains("markdown_strict"), "{shell:?}");
            let code = model
                .commands
                .iter()
                .fold(text, |code, (_, summary)| code.replace(summary, ""));
            assert!(
                !code.contains("pandoc ") && !code.contains("_pandoc"),
                "{shell:?}"
            );
        }
        assert_eq!(parse_shell("zsh").ok(), Some(Shell::Zsh));
        assert!(parse_shell("tcsh").is_err());
    }

    #[test]
    fn the_usage_shows_each_install_command() {
        for (shell, command) in INSTALL {
            let command = crate::cold_text::message(command);
            assert!(parse_shell(shell).is_ok(), "{shell}");
            assert!(
                Subcommand::Completions
                    .usage()
                    .contains(&format!("  {shell:<12}{command}\n")),
                "{shell}"
            );
        }
    }
}
