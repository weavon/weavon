#![forbid(unsafe_code)]
use std::{
    env, fs,
    io::{self, BufRead, Write},
    time::Instant,
};
use weavon_base::{Fuel, hash::Sha256, json::JsonValue};
use weavon_proof_service::{Batch, Result};

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let config = fs::read(args.next().ok_or(weavon_proof_service::Error::Invalid)?)?;
    let config = JsonValue::parse_bytes(&config, &mut Fuel::new(8 << 20, 16 << 20, 32))?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut count = 0;
    let mut batch = Batch::default();
    let mut args = args.peekable();
    let stream = args.peek().is_some_and(|s| s == "--paths");
    let paths: Box<dyn Iterator<Item = io::Result<std::ffi::OsString>>> = if stream {
        Box::new(io::stdin().lock().lines().map(|p| p.map(Into::into)))
    } else {
        Box::new(args.map(Ok))
    };
    for path in paths {
        let path = path?;
        let start = Instant::now();
        let source = fs::read(&path)?;
        let mut f = Fuel::new(2 << 30, 200_000_000_000, 64);
        let result = batch
            .check(&source, 0, config.root(), &mut f)
            .and_then(|bundle| bundle.write_to(&mut out, &mut f));
        let len = match result {
            Ok(n) => n,
            Err(e) if stream && e != weavon_proof_service::Error::Io => {
                write!(out, r#"{{"error":"{e:?}"}}"#)?;
                0
            }
            Err(e) => return Err(e),
        };
        out.write_all(b"\n")?;
        out.flush()?;
        eprintln!(
            "{}\t{}\t{}\t{}\t{}",
            Sha256::digest(&source),
            source.len(),
            len,
            start.elapsed().as_micros(),
            (2usize << 30) - f.bytes_left()
        );
        count += 1;
    }
    if count == 0 {
        return Err(weavon_proof_service::Error::Invalid);
    }
    Ok(())
}
