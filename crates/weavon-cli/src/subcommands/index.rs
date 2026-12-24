#[cfg(feature = "index")]
mod corpus;
#[cfg(feature = "index")]
mod find;
#[cfg(feature = "index")]
mod outputs;

use super::Subcommand;
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Job {
    Index,
    Grep,
    Read,
    Vault,
    Citations,
    Schema,
}

impl Job {
    #[cfg(not(feature = "index"))]
    fn command(self) -> &'static str {
        match self {
            Job::Index => "weavon index",
            Job::Grep => "weavon grep",
            Job::Read => "weavon read",
            Job::Vault => cold!("weavon build --to vault"),
            Job::Citations => cold!("weavon inspect --citations"),
            Job::Schema => cold!("weavon extract --schema"),
        }
    }
}

pub(super) fn summary(command: Subcommand) -> Option<&'static str> {
    Some(match command {
        Subcommand::Index => cold!("Build or update the search index of a folder"),
        Subcommand::Grep => cold!("Find the documents and blocks that hold words"),
        Subcommand::Read => cold!("Read a document or one part of it in a token limit"),
        _ => return None,
    })
}

pub(super) fn built(command: Subcommand) -> bool {
    cfg!(feature = "index")
        || !matches!(
            command,
            Subcommand::Index | Subcommand::Grep | Subcommand::Read
        )
}

pub(super) fn option_job(command: Subcommand, arguments: &[String]) -> Option<Job> {
    let mut options = arguments.iter().take_while(|arg| *arg != "--");
    match command {
        Subcommand::Build => asks_for_vault(options).then_some(Job::Vault),
        Subcommand::Inspect => options
            .any(|arg| arg == "--citations")
            .then_some(Job::Citations),
        Subcommand::Extract => options
            .any(|arg| arg == "--schema" || arg.starts_with("--schema="))
            .then_some(Job::Schema),
        _ => None,
    }
}

fn asks_for_vault<'a>(mut options: impl Iterator<Item = &'a String>) -> bool {
    while let Some(arg) = options.next() {
        let format = match arg.as_str() {
            "-t" | "--to" => options.next().map(String::as_str),
            arg if arg.starts_with("--") => arg.strip_prefix("--to="),
            arg => arg.strip_prefix("-t"),
        };
        if format == Some("vault") {
            return true;
        }
    }
    false
}

pub(super) fn run(job: Job, arguments: &[String]) -> Result<i32> {
    #[cfg(feature = "index")]
    return match job {
        Job::Index => find::index(arguments),
        Job::Grep => find::grep(arguments),
        Job::Read => find::read(arguments),
        Job::Vault => outputs::vault(arguments),
        Job::Citations => outputs::citations(arguments),
        Job::Schema => outputs::schema(arguments),
    };
    #[cfg(not(feature = "index"))]
    {
        let _ = arguments;
        Err(opt_err!(
            "{} needs the `index` feature. The default build has it, but this weavon program was built with `--no-default-features`.\nInstall the default build with `cargo install weavon-cli`, or add `--features index`.",
            job.command()
        ))
    }
}

pub(super) fn usage(job: Job) -> &'static str {
    #[cfg(feature = "index")]
    return find::usage(job);
    #[cfg(not(feature = "index"))]
    {
        let _ = job;
        cold!(
            "This weavon program has no `index` feature. The default build has it, but this program was built with `--no-default-features`.\nInstall the default build with `cargo install weavon-cli`, or add `--features index`.\n"
        )
    }
}

pub(super) fn options(command: Subcommand) -> &'static str {
    if !cfg!(feature = "index") {
        return "";
    }
    match command {
        Subcommand::Build => {
            cold!(
                "\
\x20     --to vault           Write an offline search page for a folder.
      --title TEXT         With --to vault, the title of the search page.
"
            )
        }
        Subcommand::Inspect => {
            cold!(
                "\
\x20     --citations      Print the citation graph of a folder.
  -t, --to FORMAT      With --citations, json or dot. The default is json.
  -o, --output FILE    With --citations, write to FILE.
"
            )
        }
        Subcommand::Extract => {
            cold!(
                "\
\x20     --schema SCHEMA     Print the fields of a JSON Schema as a JSON object.
"
            )
        }
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn only_the_vault_format_of_build_is_a_job_of_the_index() {
        for line in [
            "docs --to vault",
            "docs --to=vault",
            "docs -t vault",
            "docs -tvault",
            "-t vault docs",
        ] {
            assert_eq!(
                option_job(Subcommand::Build, &words(line)),
                Some(Job::Vault),
                "{line}"
            );
        }
        for line in ["docs --to html", "docs --toc", "-- --to vault", "vault"] {
            assert_eq!(option_job(Subcommand::Build, &words(line)), None, "{line}");
        }
    }

    #[test]
    fn citations_and_schema_are_jobs_of_their_commands_only() {
        let citations = words("docs --citations");
        let schema = words("--schema=s.json a.md");
        assert_eq!(
            option_job(Subcommand::Inspect, &citations),
            Some(Job::Citations)
        );
        assert_eq!(option_job(Subcommand::Extract, &schema), Some(Job::Schema));
        assert_eq!(option_job(Subcommand::Extract, &citations), None);
        assert_eq!(option_job(Subcommand::Inspect, &words("a.md")), None);
        assert_eq!(
            option_job(Subcommand::Inspect, &words("-- --citations")),
            None
        );
    }
}
