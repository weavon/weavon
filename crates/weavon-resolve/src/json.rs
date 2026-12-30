use std::fmt::{self, Write as _};

use weavon_base::json::{Escapes, push_string};

pub(crate) struct Writer {
    out: String,
    need_comma: bool,
}

impl Writer {
    pub(crate) fn new_object() -> Self {
        Self {
            out: String::from("{"),
            need_comma: false,
        }
    }

    pub(crate) fn finish_line(mut self) -> String {
        self.out.push_str("}\n");
        self.out
    }

    fn sep(&mut self) {
        if self.need_comma {
            self.out.push(',');
        }
        self.need_comma = true;
    }

    #[inline(never)]
    fn key(&mut self, key: &str) {
        self.sep();
        push_string(&mut self.out, key, Escapes::ControlsHex);
        self.out.push(':');
    }

    #[inline(never)]
    fn str_val(&mut self, text: &str) {
        push_string(&mut self.out, text, Escapes::ControlsHex);
    }

    #[inline(never)]
    fn display_val(&mut self, value: &dyn fmt::Display) {
        let mut buf = String::new();
        let _ = write!(buf, "{value}");
        self.str_val(&buf);
    }

    #[inline(never)]
    fn f64_val(&mut self, value: f64) {
        let _ = write!(self.out, "{}", if value == 0.0 { 0.0 } else { value });
    }

    #[inline(never)]
    pub(crate) fn str(&mut self, key: &str, value: &str) {
        self.key(key);
        self.str_val(value);
    }

    #[inline(never)]
    pub(crate) fn display(&mut self, key: &str, value: &dyn fmt::Display) {
        self.key(key);
        self.display_val(value);
    }

    #[inline(never)]
    pub(crate) fn bool(&mut self, key: &str, value: bool) {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
    }

    #[inline(never)]
    pub(crate) fn i64(&mut self, key: &str, value: i64) {
        self.key(key);
        let _ = write!(self.out, "{value}");
    }

    #[inline(never)]
    pub(crate) fn f64(&mut self, key: &str, value: f64) {
        self.key(key);
        self.f64_val(value);
    }

    #[inline(never)]
    pub(crate) fn begin_obj(&mut self, key: &str) {
        self.key(key);
        self.out.push('{');
        self.need_comma = false;
    }

    #[inline(never)]
    pub(crate) fn end_obj(&mut self) {
        self.out.push('}');
        self.need_comma = true;
    }

    #[inline(never)]
    pub(crate) fn begin_arr(&mut self, key: &str) {
        self.key(key);
        self.out.push('[');
        self.need_comma = false;
    }

    #[inline(never)]
    pub(crate) fn end_arr(&mut self) {
        self.out.push(']');
        self.need_comma = true;
    }

    #[inline(never)]
    pub(crate) fn arr_obj(&mut self) {
        self.sep();
        self.out.push('{');
        self.need_comma = false;
    }

    #[inline(never)]
    pub(crate) fn arr_display(&mut self, value: &dyn fmt::Display) {
        self.sep();
        self.display_val(value);
    }

    #[inline(never)]
    pub(crate) fn arr_f64(&mut self, value: f64) {
        self.sep();
        self.f64_val(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_escape_quotes_and_control_characters() {
        let mut w = Writer::new_object();
        w.str("s", "a\"\\\n\u{1}\u{7f}é");
        assert_eq!(w.finish_line(), "{\"s\":\"a\\\"\\\\\\n\\u0001\\u007fé\"}\n");
    }

    #[test]
    fn numbers_have_one_form() {
        let mut w = Writer::new_object();
        w.begin_arr("n");
        for n in [-0.0, 612.0, 0.0004, 1e21] {
            w.arr_f64(n);
        }
        w.end_arr();
        assert_eq!(
            w.finish_line(),
            "{\"n\":[0,612,0.0004,1000000000000000000000]}\n"
        );
    }

    #[test]
    fn absent_fields_are_not_written() {
        let mut w = Writer::new_object();
        w.bool("a", true);
        assert_eq!(w.finish_line(), "{\"a\":true}\n");
    }
}
