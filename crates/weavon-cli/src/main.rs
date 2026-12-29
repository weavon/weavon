//! The `weavon` program.

use weavon_cli::subcommands::Subcommand;

fn main() {
    if let Some(code) = weavon_cli::try_fast_version() {
        if code == 0 {
            return;
        }
        std::process::exit(code);
    }
    let args = weavon_cli::memory::child::enter_os(std::env::args_os().collect());
    if converts_one_document(&args) {
        weavon_alloc::arena::open();
    }
    std::process::exit(weavon_cli::main_executable(args));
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
        && !Subcommand::is_command(rest)
        && !rest.iter().any(|arg| {
            arg.ends_with(".lua")
                || ["__weavon", "-L", "--lua", "--output-d"]
                    .iter()
                    .any(|start| arg.starts_with(start))
        })
        && !rest
            .iter()
            .take_while(|arg| arg.as_str() != "--")
            .any(|arg| arg == "--watch")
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
            "weavon a.md -o edit",
            "weavon a.md grep",
            "weavon -- read",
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
            "weavon --watch a.md -o a.html",
            "weavon convert --watch a.md -o a.html",
            "weavon a.md -o a.html --watch",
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
