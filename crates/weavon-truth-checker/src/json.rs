use std::fmt::Write as _;

pub(crate) struct Writer {
    out: String,
    depth: usize,
    need_comma: bool,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Self {
            out: String::new(),
            depth: 0,
            need_comma: false,
        }
    }

    pub(crate) fn finish(mut self) -> String {
        self.out.push('\n');
        self.out
    }

    fn indent(&mut self, depth: usize) {
        for _ in 0..depth {
            self.out.push_str("  ");
        }
    }

    #[inline(never)]
    fn begin_entry(&mut self) {
        if self.need_comma {
            self.out.push(',');
        }
        self.out.push('\n');
        self.indent(self.depth);
        self.need_comma = true;
    }

    #[inline(never)]
    pub(crate) fn key(&mut self, name: &str) {
        self.begin_entry();
        weavon_base::json::push_string(
            &mut self.out,
            name,
            weavon_base::json::Escapes::ControlsHex,
        );
        self.out.push_str(": ");
    }

    #[inline(never)]
    pub(crate) fn str_val(&mut self, s: &str) {
        weavon_base::json::push_string(&mut self.out, s, weavon_base::json::Escapes::ControlsHex);
    }

    pub(crate) fn str_field(&mut self, name: &str, value: &str) {
        self.key(name);
        self.str_val(value);
    }

    pub(crate) fn i128_str_field(&mut self, name: &str, value: i128) {
        self.key(name);
        self.out.push('"');
        let _ = write!(self.out, "{value}");
        self.out.push('"');
    }

    pub(crate) fn i128_field(&mut self, name: &str, value: i128) {
        self.key(name);
        let _ = write!(self.out, "{value}");
    }

    pub(crate) fn f64_field(&mut self, name: &str, value: f64) {
        self.key(name);
        let _ = write!(self.out, "{value}");
    }

    pub(crate) fn obj(&mut self, body: impl FnOnce(&mut Self)) {
        self.out.push('{');
        let prev = self.need_comma;
        self.need_comma = false;
        self.depth += 1;
        body(self);
        self.depth -= 1;
        if self.need_comma {
            self.out.push('\n');
            self.indent(self.depth);
        }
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
        self.depth += 1;
        body(self);
        self.depth -= 1;
        if self.need_comma {
            self.out.push('\n');
            self.indent(self.depth);
        }
        self.out.push(']');
        self.need_comma = prev;
    }

    pub(crate) fn arr_field(&mut self, name: &str, body: impl FnOnce(&mut Self)) {
        self.key(name);
        self.arr(body);
    }

    pub(crate) fn item(&mut self, body: impl FnOnce(&mut Self)) {
        self.begin_entry();
        body(self);
    }
}
