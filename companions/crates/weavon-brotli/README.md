# Weavon Brotli

This crate decodes one raw Brotli stream for the press companion. It implements
[RFC 7932](https://www.rfc-editor.org/rfc/rfc7932.html) and the large windows in
[RFC 9841 section 6](https://www.rfc-editor.org/rfc/rfc9841.html#section-6).
It uses `no_std`, `alloc`, and `weavon-base`. The library does no file or process I/O.

## Decode a PDF filter stage

Pass the bytes after decryption and any earlier filters. The host applies the
predictor and subsequent filters to the result. A request carries one stream.
The host keeps the document, password, and path.

```rust
use weavon_base::Fuel;
use weavon_brotli::{BrotliLimits, decode};

let coded = [0x0b, 0, 0x80, b'a', 3];
let mut fuel = Fuel::new(32 << 20, 1_000_000, 16);
let limits = BrotliLimits::for_pdf(coded.len(), coded.len(), 4096)?;
assert_eq!(decode(&coded, limits, &mut fuel)?, b"a");
# Ok::<(), weavon_brotli::BrotliError>(())
```

[`BrotliLimits::for_pdf`] takes the coded stage length, the original encoded
stream length, and the smaller of the host and remaining document allowances.
Each input length must fit in 16 MiB. The maximum output is the smallest of
the allowance, 16 MiB, and 65,536 plus 128 times the shorter input length.
The host accounts for every filter and predictor, including failed attempts.
It supplies the stage's fuel grant and enforces the job deadline.

[`decode`] and [`decode_to`] also accept a byte cap as their second argument.
[`BrotliLimits`] defaults to a 16 MiB cap and a maximum window width of 62.
Both APIs reject nonzero padding. Set `allow_trailing` only if the caller
permits bytes after the first stream. Leave it false for PDF.

[`decode`] returns bytes after the entire stream passes validation. It uses the
output as history. [`decode_to`] sends provisional chunks of at most 64 KiB.
It grows a circular history buffer up to the smaller of the window and the
output cap. A large window declaration alone allocates no history.
Discard all provisional chunks on any error. A sink can return
[`BrotliError::Writer`] to stop decoding.

[`Fuel`] charges capacity growth before each allocation. Steps cover the coded
input, declared output, meta-blocks, prefix tables, symbols, context maps,
and transformed words. Failed decodes retain their charges.

## Verify the decoder

Run `cargo test --offline` for the stored streams and grammar cases.
The release tests include 100,000 deterministic mutations.
The dictionary bytes come from RFC 7932 Appendix A. See `NOTICE.md` for the
data licence. The tests check SHA-256 and all 121 Appendix B transformations.
The transform fixture contains a length byte and the oracle output for each
form of the first ten-byte word, in transform order.

On macOS, run `cargo run --release --offline --example oracle_differential`
from the crate directory. The example uses `/opt/homebrew/bin/brotli` to
compress the generated inputs. It checks both APIs against the input bytes,
then runs a separate benchmark process under `/usr/bin/time -l`.
Five batches time the decoder on PDF content operators. Each batch checks
every result after timing. The peak resident size includes the benchmark
process and its buffers. To regenerate the stored `.br` files, append
`-- --write-fixtures` to the command.
