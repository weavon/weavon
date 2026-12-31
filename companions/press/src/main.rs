#![forbid(unsafe_code)]

use std::{io, process::ExitCode};

fn main() -> ExitCode {
    let config = std::env::var("WEAVON_PRESS_CONFIG").ok();
    let result =
        weavon_press_service::serve(io::stdin().lock(), io::stdout().lock(), config.as_deref());
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}
