use weavon::{CompatMode, Error};

use crate::{
    JsonMode, Result, app_err, exit_code, help, info, memory, native, opt_err, report, stderr,
    user_data_dir_text, version_requested, write_native_server_help, write_stdout_text,
};

pub(super) fn try_run(program: &str, rest: &[String]) -> Option<i32> {
    let variable = std::env::var(native::COMPAT_VARIABLE).ok();
    let dispatch = server_dispatch(program, rest, variable.as_deref())?;
    if matches!(dispatch, ServerDispatch::Http(CompatMode::Native, _)) && program != "weavon-server"
    {
        return None;
    }
    Some(match dispatch {
        ServerDispatch::Cgi(arguments) => {
            let result = if version_requested(arguments) {
                write_stdout_text(&info::version_text(
                    server_program(program),
                    &user_data_dir_text(),
                ))
            } else {
                memory::child_isolation().and_then(|isolation| {
                    weavon_server::run_cgi_with_isolation(&isolation)
                        .map_err(|error| app_err(&error.to_string()))
                })
            };
            server_result(result)
        }
        ServerDispatch::Http(mode, arguments) => run_server(program, mode, arguments),
        ServerDispatch::Invalid(error) => exit_code(Err(error.into()), None),
    })
}

#[derive(Debug, PartialEq)]
enum ServerDispatch<'a> {
    /// The CGI service. It is always in compat mode.
    Cgi(&'a [String]),
    /// The HTTP service in a mode, with the server arguments.
    Http(CompatMode, Vec<String>),
    /// A `weavon-server` command line with a bad `--compat` value.
    Invalid(Error),
}

/// Selects the server service from the program name and the arguments.
///
/// `pandoc-server` keeps its arguments and is always in compat mode. For
/// `weavon-server` and the `server` subcommand, the mode comes from
/// `--compat`, then `WEAVON_COMPAT` (`variable`), then the program name, as
/// for a conversion. So `weavon server` serves the native routes and
/// `pandoc server` and `weavon --compat=pandoc server` do not.
fn server_dispatch<'a>(
    program: &str,
    arguments: &'a [String],
    variable: Option<&str>,
) -> Option<ServerDispatch<'a>> {
    weavon::ast::match_name! { program,
        "weavon-server.cgi" | "pandoc-server.cgi" => Some(ServerDispatch::Cgi(arguments)),
        "pandoc-server" => Some(ServerDispatch::Http(
            CompatMode::Pandoc,
            arguments.to_vec(),
        )),
        "weavon-server" => Some(match native::resolve_mode(arguments, variable, program) {
            Ok((mode, rest)) => ServerDispatch::Http(mode, rest),
            Err(error) => ServerDispatch::Invalid(error),
        }),
        _ => {
            // A bad `--compat` value is an error of the conversion.
            let (mode, rest) = native::resolve_mode(arguments, variable, program).ok()?;
            let (command, rest) = rest.split_first()?;
            (command == "server" || (mode.is_native() && command == "serve"))
                .then(|| ServerDispatch::Http(mode, rest.to_vec()))
        }
    }
}

fn server_program(program: &str) -> &str {
    if weavon::ast::is_name!(program, "pandoc" | "pandoc-server" | "pandoc-server.cgi") {
        "pandoc"
    } else {
        "weavon"
    }
}

fn run_server(program: &str, mode: CompatMode, mut arguments: Vec<String>) -> i32 {
    let json = match mode.is_native().then(|| JsonMode::take(&mut arguments)) {
        Some(Err(error)) => return exit_code(Err(error), None),
        json => json.is_some_and(|json| json.is_ok_and(JsonMode::enabled)),
    };
    dispatch_http(program, mode, &arguments, json)
}

pub(super) fn dispatch_http(
    program: &str,
    mode: CompatMode,
    arguments: &[String],
    json: bool,
) -> i32 {
    use weavon_server::ServerCliAction;
    let parsed = if mode.is_native() {
        weavon_server::parse_native_server_args(arguments)
    } else {
        weavon_server::parse_server_args(arguments)
    };
    let result = match parsed {
        Ok(ServerCliAction::Run(config)) => memory::child_isolation().and_then(|isolation| {
            Ok(weavon_server::run_server(&weavon_server::ServerConfig {
                isolation,
                ..config.with_compat(mode)
            })?)
        }),
        Ok(ServerCliAction::Help(_)) if json => help::json(Some("server")).map(drop),
        Ok(ServerCliAction::Help(_)) if mode.is_native() => write_native_server_help(program),
        Ok(ServerCliAction::Help(text)) => write_stdout_text(&text),
        // Pandoc prints the text of `pandoc --version`.
        Ok(ServerCliAction::Version(_)) => write_stdout_text(&info::version_text(
            server_program(program),
            &user_data_dir_text(),
        )),
        Err(error) if json => Err(opt_err(&error.to_string())),
        Err(error) => {
            let _ = stderr::text(&error.to_string());
            return error.exit_code();
        }
    };
    if json && let Err(error) = &result {
        return report::exit(error);
    }
    server_result(result)
}

fn server_result(result: Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            let _ = stderr::text(&weavon::ast::join_text!(error, "\n"));
            error.exit_code()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{program_name, tests::args};

    #[test]
    fn server_dispatch_uses_the_executable_name_first() {
        use CompatMode::{Native, Pandoc};

        for (program, mode) in [
            ("/bin/weavon-server", Native),
            ("/bin/pandoc-server", Pandoc),
        ] {
            let named = args(&[program, "server", "--help"]);
            assert_eq!(
                server_dispatch(&program_name(&named), &named[1..], None),
                Some(ServerDispatch::Http(mode, named[1..].to_vec()))
            );
        }
        for program in ["/bin/weavon-server.cgi", "C:\\bin\\Pandoc-Server.CGI.EXE"] {
            let named = args(&[program, "server", "--help"]);
            assert_eq!(
                server_dispatch(&program_name(&named), &named[1..], Some("native")),
                Some(ServerDispatch::Cgi(&named[1..]))
            );
        }
        let subcommand = args(&["server", "--port=0"]);
        let port = args(&["--port=0"]);
        for (program, mode) in [
            ("weavon", Native),
            ("", Native),
            ("..", Native),
            ("pandoc", Pandoc),
        ] {
            assert_eq!(
                server_dispatch(program, &subcommand, None),
                Some(ServerDispatch::Http(mode, port.clone()))
            );
        }
        for ordinary in [
            &["--server"][..],
            &["--", "server"],
            &[],
            &["--compat=x", "server"],
        ] {
            assert_eq!(server_dispatch("weavon", &args(ordinary), None), None);
        }
    }

    #[test]
    fn server_mode_follows_the_compat_option_and_the_variable() {
        use CompatMode::{Native, Pandoc};

        let http = |mode, rest: &[&str]| Some(ServerDispatch::Http(mode, args(rest)));
        let compat = args(&["--compat=pandoc-3.14", "server", "--port=0"]);
        assert_eq!(
            server_dispatch("weavon", &compat, None),
            http(Pandoc, &["--port=0"])
        );
        let subcommand = args(&["server"]);
        assert_eq!(
            server_dispatch("weavon", &subcommand, Some("pandoc-3.14")),
            http(Pandoc, &[])
        );
        assert_eq!(
            server_dispatch("pandoc", &subcommand, Some("native")),
            http(Native, &[])
        );
        let option = args(&["--compat", "pandoc-3.14"]);
        assert_eq!(
            server_dispatch("weavon-server", &option, None),
            http(Pandoc, &[])
        );
        assert_eq!(
            server_dispatch("weavon-server", &[], Some("pandoc")),
            http(Pandoc, &[])
        );
        // `pandoc-server` does not know `--compat` and stays in compat mode.
        let native = args(&["--compat=native"]);
        assert_eq!(
            server_dispatch("pandoc-server", &native, Some("native")),
            http(Pandoc, &["--compat=native"])
        );
        assert!(matches!(
            server_dispatch("weavon-server", &args(&["--compat=x"]), None),
            Some(ServerDispatch::Invalid(Error::Option(_)))
        ));
    }
}
