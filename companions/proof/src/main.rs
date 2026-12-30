#![forbid(unsafe_code)]

use std::{io, process::ExitCode};

fn main() -> ExitCode {
    let config = std::env::var("WEAVON_PROOF_CONFIG").ok();
    let result =
        weavon_proof_service::serve(io::stdin().lock(), io::stdout().lock(), config.as_deref());
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}
