use std::fmt::Write as _;
use weavon_base::json::{Escapes, push_string};

pub(crate) struct Writer {
    out: String,
    need_comma: bool,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Self {
            out: String::new(),
            need_comma: false,
        }
    }

    pub(crate) fn finish(self) -> String {
        self.out
    }

    fn sep(&mut self) {
        if self.need_comma {
            self.out.push(',');
        }
        self.need_comma = true;
    }

    #[inline(never)]
    pub(crate) fn key(&mut self, name: &str) {
        self.sep();
        push_string(&mut self.out, name, Escapes::ControlsHex);
        self.out.push(':');
    }

    #[inline(never)]
    pub(crate) fn str_val(&mut self, s: &str) {
        push_string(&mut self.out, s, Escapes::ControlsHex);
    }

    pub(crate) fn str_field(&mut self, name: &str, value: &str) {
        self.key(name);
        self.str_val(value);
    }

    pub(crate) fn opt_str_field(&mut self, name: &str, value: Option<&str>) {
        if let Some(v) = value {
            self.str_field(name, v);
        }
    }

    pub(crate) fn null_field(&mut self, name: &str) {
        self.key(name);
        self.out.push_str("null");
    }

    pub(crate) fn bool_val(&mut self, value: bool) {
        self.out.push_str(if value { "true" } else { "false" });
    }

    pub(crate) fn usize_field(&mut self, name: &str, value: usize) {
        self.key(name);
        let _ = write!(self.out, "{value}");
    }

    #[inline(never)]
    pub(crate) fn f64_val(&mut self, value: f64) {
        if value.is_finite() {
            let _ = write!(self.out, "{value}");
        } else {
            self.out.push_str("null");
        }
    }

    pub(crate) fn obj(&mut self, body: impl FnOnce(&mut Self)) {
        self.out.push('{');
        let prev = self.need_comma;
        self.need_comma = false;
        body(self);
        self.out.push('}');
        self.need_comma = prev;
    }

    pub(crate) fn obj_field(&mut self, name: &str, body: impl FnOnce(&mut Self)) {
        self.key(name);
        self.obj(body);
    }

    pub(crate) fn arr(&mut self, body: impl FnOnce(&mut Self)) {
        self.out.push('[');
        let prev = self.need_comma;
        self.need_comma = false;
        body(self);
        self.out.push(']');
        self.need_comma = prev;
    }

    pub(crate) fn arr_field(&mut self, name: &str, body: impl FnOnce(&mut Self)) {
        self.key(name);
        self.arr(body);
    }

    pub(crate) fn item(&mut self, body: impl FnOnce(&mut Self)) {
        self.sep();
        body(self);
    }
}
