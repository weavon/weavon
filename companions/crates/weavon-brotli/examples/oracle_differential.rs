#[path = "../tests/support/mod.rs"]
mod support;

use std::{
    env, fs,
    io::{self, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use support::{CHAIN, mixed, noise, pages, repeated};
use weavon_base::{
    Fuel,
    deflate::{self, Encoding},
};
use weavon_brotli::{decode, decode_to};

const ORACLE: &str = "/opt/homebrew/bin/brotli";
const BYTES: usize = 32 << 20;
const STEPS: usize = 250_000_000;

fn oracle(data: &[u8], quality: u8, window: u8) -> io::Result<Vec<u8>> {
    let mut command = Command::new(ORACLE);
    command.args(["-c", "-q", &quality.to_string()]);
    if window > 24 {
        command.arg(format!("--large_window={window}"));
    } else {
        command.args(["-w", &window.to_string()]);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("no oracle stdin"))?;
    let response = thread::scope(|scope| {
        let sender = scope.spawn(move || stdin.write_all(data));
        let output = child.wait_with_output()?;
        sender
            .join()
            .map_err(|_| io::Error::other("oracle input thread"))??;
        Ok::<_, io::Error>(output)
    })?;
    if !response.status.success() {
        return Err(io::Error::other(format!(
            "oracle exited with {}",
            response.status
        )));
    }
    Ok(response.stdout)
}

fn fuel() -> Fuel {
    Fuel::new(BYTES, STEPS, 16)
}

fn verify(input: &[u8], plain: &[u8]) -> Result<(), String> {
    let actual = decode(input, plain.len(), &mut fuel()).map_err(|e| format!("decode {e:?}"))?;
    if actual != plain {
        return Err("incorrect decoded bytes".into());
    }
    let mut position = 0;
    let count = decode_to(input, plain.len(), &mut fuel(), |part| {
        let end = position + part.len();
        if part.is_empty() || part.len() > 65536 || plain.get(position..end) != Some(part) {
            return Err(weavon_brotli::BrotliError::Writer);
        }
        position = end;
        Ok(())
    })
    .map_err(|e| format!("decode_to at {position} {e:?}"))?;
    if count != plain.len() || position != count {
        return Err("incorrect streamed length".into());
    }
    Ok(())
}

fn fixtures() -> io::Result<()> {
    let write = |name: &str, bytes: &[u8], q, w| {
        let coded = oracle(bytes, q, w)?;
        fs::write(format!("tests/fixtures/{name}.br"), coded)
    };
    for q in 0..=11 {
        write(&format!("q{q}"), &mixed(), q, 22)?;
    }
    write("empty", b"", 11, 22)?;
    write("one", b"a", 5, 22)?;
    write("noise", &noise(4096), 3, 15)?;
    write("repeated", &repeated(), 5, 10)?;
    write("pages", &pages(14_000), 5, 20)?;
    write("large", &mixed(), 9, 30)?;
    write("text", CHAIN, 11, 18)?;
    let zlib = deflate::encode_zlib(CHAIN, Encoding::Fixed, &mut fuel())
        .map_err(|e| io::Error::other(format!("{e:?}")))?;
    write("zlib", &zlib, 11, 18)
}

fn differential() -> Result<(), String> {
    let cases = [
        ("empty", vec![]), ("one", vec![255]), ("plain", b"abc".to_vec()),
        ("text", mixed()), ("noise", noise(4096)), ("page", pages(120)),
        ("zero", vec![0; 8192]), ("binary", (0..=255).cycle().take(3000).collect()),
        ("json", (0..95).map(|n| format!("{{\"name\":\"東京\",\"page\":{n}}}\n")).collect::<String>().into_bytes()),
        ("repeat", b" x".repeat(6000)),
        ("signed", (0i16..4096).flat_map(|n| (n % 77 - 38).to_le_bytes()).collect()),
        ("dictionary", b"The information is available on the website. International DEVELOPMENT and research.\n".repeat(24)),
    ];
    if verify(&[0x3b], b"x").is_ok() || verify(&[], b"").is_ok() {
        return Err("negative controls unexpectedly passed".into());
    }
    let mut count = 0;
    let mut large_headers = 0;
    let mut bytes = 0;
    for quality in 0..=11 {
        for window in 10..=30 {
            for (name, plain) in &cases {
                let coded = oracle(plain, quality, window).map_err(|e| e.to_string())?;
                verify(&coded, plain)
                    .map_err(|e| format!("{name} q={quality} lgwin={window} {e}"))?;
                count += 1;
                large_headers += usize::from(coded.first() == Some(&0x11));
                bytes += plain.len();
            }
        }
    }
    println!(
        "streams={count} q=0..11 lgwin=10..24 large_window=25..30 large_headers={large_headers} decoded_bytes={bytes} vector_and_writer_matches={count} errors=0"
    );
    Ok(())
}

fn benchmark(rounds: usize) -> Result<(), String> {
    let plain = pages(14_000);
    let coded = &fs::read("tests/fixtures/pages.br").map_err(|e| e.to_string())?;
    verify(coded, &plain)?;
    let mut times = [Duration::ZERO; 5];
    for (run, elapsed) in times.iter_mut().enumerate() {
        let mut bytes = 0;
        let mut steps = 0;
        for _ in 0..rounds {
            let mut grant = fuel();
            let start = Instant::now();
            let output = decode(coded, plain.len(), &mut grant);
            *elapsed += start.elapsed();
            let output = output.map_err(|e| format!("benchmark {e:?}"))?;
            if output != plain {
                return Err("timed output mismatch".into());
            }
            bytes += BYTES - grant.bytes_left();
            steps += STEPS - grant.steps_left();
        }
        println!(
            "run={} ms={:.3} MB/s={:.3} fuel_bytes={} fuel_steps={}",
            run + 1,
            elapsed.as_secs_f64() * 1000.,
            rate(plain.len() * rounds, *elapsed),
            bytes / rounds,
            steps / rounds
        );
    }
    times.sort();
    let size = plain.len() * rounds;
    println!(
        "runs=5 decodes_per_run={rounds} coded={} plain={} median_ms={:.3} range_ms={:.3}..{:.3} median_MB/s={:.3} range_MB/s={:.3}..{:.3} errors=0",
        coded.len(),
        plain.len(),
        times[2].as_secs_f64() * 1000.,
        times[0].as_secs_f64() * 1000.,
        times[4].as_secs_f64() * 1000.,
        rate(size, times[2]),
        rate(size, times[4]),
        rate(size, times[0])
    );
    Ok(())
}

fn rate(size: usize, time: Duration) -> f64 {
    size as f64 / time.as_secs_f64() / 1_000_000.
}

fn measure() -> Result<(), String> {
    let executable = env::current_exe().map_err(|e| e.to_string())?;
    let result = Command::new("/usr/bin/time")
        .arg("-l")
        .arg(executable)
        .arg("--bench-only")
        .stdout(Stdio::inherit())
        .output()
        .map_err(|e| e.to_string())?;
    let counters = String::from_utf8_lossy(&result.stderr);
    if !result.status.success() {
        return Err(counters.into_owned());
    }
    let rss = counters
        .lines()
        .find(|line| line.contains("maximum resident set size"))
        .and_then(|line| line.split_whitespace().next())
        .ok_or("missing peak RSS")?;
    println!("peak_rss_bytes={rss}");
    for line in counters
        .lines()
        .filter(|line| line.contains("real ") || line.contains("involuntary context switches"))
    {
        println!("{}", line.trim());
    }
    Ok(())
}

fn main() -> Result<(), String> {
    match env::args().nth(1).as_deref() {
        Some("--write-fixtures") => fixtures().map_err(|e| e.to_string()),
        Some("--bench-only") => benchmark(16),
        Some("--profile") => benchmark(160),
        None => {
            differential()?;
            measure()
        }
        _ => Err("use --write-fixtures, --bench-only, --profile, or no arguments".into()),
    }
}
