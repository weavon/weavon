//! The deadline and the cancel token of a conversion.

use weavon_testkit::format_tests::assert_readers_stop;

const READERS: &[(&str, &str)] = &[("pod", "=pod\n\ntext\n")];

#[test]
fn a_reader_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_readers_stop(weavon_pod::reader, READERS);
}
