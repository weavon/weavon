//! The deadline, the cancel token and the output limit of a conversion.

use weavon_testkit::format_tests::{
    assert_readers_stop, assert_writers_keep_the_output_limit, assert_writers_stop, paragraphs,
};

const READERS: &[(&str, &str)] = &[("rtf", "{\\rtf1 text\\par}")];
const WRITERS: &[&str] = &["rtf"];

#[test]
fn a_reader_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_readers_stop(weavon_rtf::reader, READERS);
}

#[test]
fn a_writer_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_writers_stop(weavon_rtf::writer, WRITERS, &[paragraphs()]);
}

#[test]
fn a_writer_keeps_the_output_limit() {
    assert_writers_keep_the_output_limit(weavon_rtf::writer, WRITERS, &paragraphs());
}
