//! The deadline, the cancel token and the output limit of a conversion.

use std::time::Instant;
use weavon_core::{
    CancelToken, Context, Error, Reader, ReaderOptions, Sources, default_extensions,
};

const READERS: &[(&str, &str)] = &[("pod", "=pod\n\ntext\n")];

fn stopped() -> [(Context, Error); 2] {
    let mut late = Context::pure();
    late.set_deadline(Some(Instant::now()));
    let token = CancelToken::new();
    token.cancel();
    let mut cancelled = Context::pure();
    cancelled.set_cancel_token(Some(token));
    [(late, Error::Timeout), (cancelled, Error::Cancelled)]
}

#[test]
fn a_reader_stops_at_the_deadline_and_at_the_cancel_token() {
    for (format, text) in READERS {
        let Some(Reader::Text(reader)) = weavon_pod::reader(format) else {
            unreachable!("no text reader for {format}");
        };
        let mut options = ReaderOptions::default();
        options.extensions = default_extensions(format);
        for spans in [false, true] {
            for (mut context, error) in stopped() {
                context.set_track_source_spans(spans);
                let result = reader.read(&Sources::from_text(*text), &options, &mut context);
                assert_eq!(result.map(|_| ()), Err(error), "{format}");
            }
        }
    }
}
