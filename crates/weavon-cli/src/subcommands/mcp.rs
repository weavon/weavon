//! `weavon mcp`: the Model Context Protocol server.

use crate::Result;

#[cfg(not(feature = "server"))]
#[inline(never)]
pub(super) fn run(_arguments: &[String]) -> Result<i32> {
    Err(app_err!("weavon mcp needs the `server` feature"))
}

#[cfg(feature = "server")]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    use std::time::Duration;
    use weavon::memory::MemoryLimit;
    use weavon_server::mcp::{MAX_INPUT_MIB, McpConfig, McpServer, bind_mcp_http, run_mcp_stdio};

    use super::args::{Arg, Args};

    let mut args = Args::new("mcp", arguments);
    let mut config = McpConfig {
        root: Some(".".into()),
        token: std::env::var("WEAVON_MCP_TOKEN")
            .ok()
            .filter(|t| !t.is_empty()),
        ..McpConfig::default()
    };
    let mut in_place = false;
    let (mut http, mut sandbox) = (None, false);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name) => weavon::ast::match_name! { name,
                "--http" => http = Some(args.text()?),
                "--token" => {
                    let token = args.text()?;
                    if token.trim().is_empty() {
                        return Err(opt_err!("weavon mcp: --token cannot be empty"));
                    }
                    config.token = Some(token.to_owned());
                },
                "--root" => config.root = Some(args.text()?.into()),
                "--timeout" => {
                    config.timeout = Duration::from_secs(args.number()? as u64)
                },
                "--max-input" => {
                    let mebibytes = args.number()? as u64;
                    if mebibytes == 0 {
                        return Err(opt_err!("weavon mcp: --max-input must be 1 or more"));
                    }
                    if mebibytes > MAX_INPUT_MIB {
                        return Err(opt_err!("weavon mcp: --max-input must be at most {}, the largest value whose limits fit in memory", display: MAX_INPUT_MIB));
                    }
                    config.max_input = mebibytes << 20;
                },
                "--max-memory" => {
                    let value = args.text()?;
                    let limit = MemoryLimit::parse_mib(value).map_err(|message| {
                        opt_err!("weavon mcp: {}", message)
                    })?;
                    config.max_memory = Some(limit);
                },
                "--sandbox" | "--allow-write" | "--allow-in-place" | "--allow-network" => {
                    args.flag()?;
                    match name {
                        "--sandbox" => sandbox = true,
                        "--allow-write" => config.allow_write = true,
                        "--allow-in-place" => in_place = true,
                        _ => config.allow_network = true,
                    }
                },
                _ => return Err(args.unknown()),
            },
            Arg::Positional(input) => return Err(args.extra(input)),
        }
    }
    if crate::native::offline_from_env() || sandbox {
        config.allow_network = false;
    }
    if sandbox {
        config.root = None;
    }
    let fail = |error: std::io::Error| app_err!("weavon mcp: {}", display: error);
    config.isolation = crate::memory::child_isolation()?;
    let root_label = config
        .root
        .as_ref()
        .map(|path| {
            std::fs::canonicalize(path)
                .unwrap_or_else(|_| path.clone())
                .display()
                .to_string()
        })
        .unwrap_or_else(|| "none (--sandbox)".to_owned());
    let has_token = config.token.is_some();
    let auth_label = if has_token { "bearer" } else { "off" };
    let server = McpServer::with_scan(config, super::check::Report::injection)
        .map_err(fail)?
        .with_in_place(in_place);
    let Some(addr) = http else {
        run_mcp_stdio(&server).map_err(fail)?;
        return Ok(0);
    };
    if !weavon_server::sse::is_loopback_authority(addr) {
        return Err(opt_err!(
            "weavon mcp: --http needs a loopback address, not '{}'",
            addr
        ));
    }
    let handle = bind_mcp_http(server, addr).map_err(fail)?;
    super::document::note(&say!(
        "weavon mcp: listening on http://{}/mcp",
        display: handle.local_addr()
    ));
    super::document::note(&say!("weavon mcp: root={} auth={}", root_label, auth_label));
    if !has_token {
        super::document::note(cold!(
            "weavon mcp: warning: no auth token set; local processes can read files under root (set WEAVON_MCP_TOKEN or pass --sandbox)"
        ));
    }
    while !crate::termination::interrupted() && !handle.is_finished() {
        std::thread::park_timeout(Duration::from_millis(50));
    }
    handle.shutdown();
    Ok(0)
}
