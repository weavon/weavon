//! The `weavon` program.

use weavon_cli::subcommands::Subcommand;

fn main() {
    if let Some(code) = weavon_cli::try_fast_version() {
        if code == 0 {
            return;
        }
        std::process::exit(code);
    }
    // The `dist` profile aborts on a panic, so a panic does not reach the
    // join of the conversion thread. The hook prints the message as the
    // default hook does and ends the process with 62, the Pandoc exit code
    // of an internal error. A profile that unwinds keeps the default hook:
    // the join gives 62, and the server answers 500 and continues.
    #[cfg(panic = "abort")]
    {
        let print = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            print(info);
            std::process::exit(62);
        }));
    }
    // Pandoc decodes each argument with replacement characters, so an
    // argument that is not UTF-8 is not an error.
    // Server dispatch also uses the executable name.
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let args = weavon_cli::memory::child::enter(args);
    if converts_one_document(&args) {
        weavon_alloc::arena::open();
    }
    std::process::exit(weavon_cli::main_with_args(args));
}

/// Returns `true` when `args` ask for one conversion, which ends the process.
/// A batch or a Lua filter that only a settings file names is not in `args`,
/// so it can use the arena. The fixed size of the arena bounds its memory.
fn converts_one_document(args: &[String]) -> bool {
    let Some((program, rest)) = args.split_first() else {
        return false;
    };
    let name = std::path::Path::new(program).file_stem();
    name.is_some_and(|name| name == "weavon" || name == "pandoc")
        && !rest.iter().any(|arg| {
            Subcommand::from_name(arg).is_some()
                || Subcommand::from_alias(arg).is_some()
                || matches!(arg.as_str(), "server" | "serve" | "lua")
                || arg.ends_with(".lua")
                || ["__weavon", "-L", "--lua", "--output-d"]
                    .iter()
                    .any(|start| arg.starts_with(start))
        })
}

#[cfg(test)]
mod tests {
    use super::converts_one_document;

    fn converts(line: &str) -> bool {
        let args: Vec<String> = line.split(' ').map(str::to_owned).collect();
        converts_one_document(&args)
    }

    #[test]
    fn only_the_command_line_of_one_conversion_opens_the_arena() {
        for line in [
            "weavon",
            "/usr/bin/pandoc -f markdown -t html a.md -o b.html",
            "weavon convert a.docx -o a.md",
            "weavon --compat=pandoc -s a.md b.md",
        ] {
            assert!(converts(line), "{line}");
        }
        for line in [
            "weavon serve",
            "weavon --compat=pandoc server --port 0",
            "weavon --json lsp",
            "weavon mcp",
            "weavon watch a.md -o a.html",
            "weavon preview a.md",
            "weavon build docs",
            "weavon scan a.md",
            "weavon __weavon-worker conversion 1",
            "weavon a.md b.md --output-dir=out",
            "weavon lua a.lua",
            "weavon a.md -L filter.lua",
            "weavon a.md --lua-filter filter",
            "weavon a.md -t writer.lua",
            "weavon-server",
            "pandoc-server.cgi",
            "pandoc-lua a",
        ] {
            assert!(!converts(line), "{line}");
        }
    }
}
