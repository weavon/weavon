use mlua::{Lua, Table, Value};

use super::null;
use crate::peek::PeekError;
use crate::push;

pub(super) enum LuaParseErr {
    Syntax,
    Error(PeekError),
}

impl From<PeekError> for LuaParseErr {
    fn from(err: PeekError) -> Self {
        LuaParseErr::Error(err)
    }
}

impl From<mlua::Error> for LuaParseErr {
    fn from(err: mlua::Error) -> Self {
        LuaParseErr::Error(err.into())
    }
}

/// Direct-to-Lua JSON parser: streams JSON values straight into Lua tables and
/// strings so Lua's own memory limit bounds memory without building a duplicate
/// Rust `Json` tree.
pub(super) struct LuaParser<'a> {
    lua: &'a Lua,
    bytes: &'a [u8],
    at: usize,
    max_depth: usize,
    steps: usize,
    list_mt: Option<Table>,
}

impl<'a> LuaParser<'a> {
    pub(super) fn new(lua: &'a Lua, text: &'a str, max_depth: usize) -> Self {
        Self {
            lua,
            bytes: text.as_bytes(),
            at: 0,
            max_depth,
            steps: 0,
            list_mt: None,
        }
    }

    fn tick(&mut self) -> Result<(), LuaParseErr> {
        self.steps = self.steps.saturating_add(1);
        if self.steps.is_multiple_of(1024) {
            crate::runtime::charge_host_work(self.lua, 1024).map_err(LuaParseErr::Error)?;
        }
        Ok(())
    }

    fn list_metatable(&mut self) -> Result<Table, LuaParseErr> {
        if let Some(mt) = &self.list_mt {
            return Ok(mt.clone());
        }
        let mt = push::metatable(self.lua, "List")?;
        self.list_mt = Some(mt.clone());
        Ok(mt)
    }

    pub(super) fn document(&mut self) -> Result<Value, LuaParseErr> {
        let value = self.value(0)?;
        self.space();
        if self.at == self.bytes.len() {
            Ok(value)
        } else {
            Err(LuaParseErr::Syntax)
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn literal(&mut self, word: &str, value: Value) -> Result<Value, LuaParseErr> {
        if self.bytes.get(self.at..self.at + word.len()) == Some(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            Err(LuaParseErr::Syntax)
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, LuaParseErr> {
        if depth > self.max_depth {
            return Err(LuaParseErr::Syntax);
        }
        crate::bridge::ensure_stack(0)?;
        self.tick()?;
        self.space();
        match self.peek().ok_or(LuaParseErr::Syntax)? {
            b'n' => self.literal("null", null()),
            b't' => self.literal("true", Value::Boolean(true)),
            b'f' => self.literal("false", Value::Boolean(false)),
            b'"' => {
                let s = self.string_bytes()?;
                Ok(Value::String(self.lua.create_string(&s)?))
            }
            b'[' => {
                self.at += 1;
                let table = self.lua.create_table()?;
                table.set_metatable(Some(self.list_metatable()?))?;
                self.space();
                if self.peek() == Some(b']') {
                    self.at += 1;
                    return Ok(Value::Table(table));
                }
                let mut index = 0usize;
                loop {
                    let item = self.value(depth + 1)?;
                    index = index.saturating_add(1);
                    push::raw_set_index(&table, index, item)?;
                    self.space();
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b']') => {
                            self.at += 1;
                            return Ok(Value::Table(table));
                        }
                        _ => return Err(LuaParseErr::Syntax),
                    }
                }
            }
            b'{' => {
                self.at += 1;
                let table = self.lua.create_table()?;
                self.space();
                if self.peek() == Some(b'}') {
                    self.at += 1;
                    return Ok(Value::Table(table));
                }
                loop {
                    self.space();
                    if self.peek() != Some(b'"') {
                        return Err(LuaParseErr::Syntax);
                    }
                    let key_bytes = self.string_bytes()?;
                    self.space();
                    if self.peek() != Some(b':') {
                        return Err(LuaParseErr::Syntax);
                    }
                    self.at += 1;
                    let item = self.value(depth + 1)?;
                    let lua_key = self.lua.create_string(&key_bytes)?;
                    // Aeson rule: first of two equal keys wins. No JSON value
                    // decodes to Lua `nil` (`null` is `pandoc.json.null`).
                    if matches!(table.raw_get::<Value>(lua_key.clone())?, Value::Nil) {
                        table.raw_set(lua_key, item)?;
                    }
                    self.space();
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(Value::Table(table));
                        }
                        _ => return Err(LuaParseErr::Syntax),
                    }
                }
            }
            _ => self.number(),
        }
    }

    fn number(&mut self) -> Result<Value, LuaParseErr> {
        let start = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        let digits = |parser: &mut Self| {
            let begin = parser.at;
            while matches!(parser.peek(), Some(b'0'..=b'9')) {
                parser.at += 1;
            }
            parser.at - begin
        };
        let whole_start = self.at;
        let whole = digits(self);
        if whole == 0 || (whole > 1 && self.bytes.get(whole_start) == Some(&b'0')) {
            return Err(LuaParseErr::Syntax);
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if digits(self) == 0 {
                return Err(LuaParseErr::Syntax);
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if digits(self) == 0 {
                return Err(LuaParseErr::Syntax);
            }
        }
        let text = std::str::from_utf8(self.bytes.get(start..self.at).ok_or(LuaParseErr::Syntax)?)
            .map_err(|_| LuaParseErr::Syntax)?;
        text.parse::<f64>()
            .map(|number| Value::Number(number + 0.0))
            .map_err(|_| LuaParseErr::Syntax)
    }

    fn hex4(&mut self) -> Result<u32, LuaParseErr> {
        let text = self
            .bytes
            .get(self.at..self.at + 4)
            .ok_or(LuaParseErr::Syntax)?;
        let text = std::str::from_utf8(text).map_err(|_| LuaParseErr::Syntax)?;
        let value = u32::from_str_radix(text, 16).map_err(|_| LuaParseErr::Syntax)?;
        self.at += 4;
        Ok(value)
    }

    fn string_bytes(&mut self) -> Result<Vec<u8>, LuaParseErr> {
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let byte = self.peek().ok_or(LuaParseErr::Syntax)?;
            self.at += 1;
            match byte {
                b'"' => {
                    if std::str::from_utf8(&out).is_err() {
                        return Err(LuaParseErr::Syntax);
                    }
                    return Ok(out);
                }
                b'\\' => {
                    let escape = self.peek().ok_or(LuaParseErr::Syntax)?;
                    self.at += 1;
                    let c = match escape {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let first = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&first)
                                && self.bytes.get(self.at..self.at + 2) == Some(b"\\u")
                            {
                                let save = self.at;
                                self.at += 2;
                                let second = self.hex4()?;
                                if (0xDC00..0xE000).contains(&second) {
                                    0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                                } else {
                                    self.at = save;
                                    return Err(LuaParseErr::Syntax);
                                }
                            } else {
                                first
                            };
                            char::from_u32(code).ok_or(LuaParseErr::Syntax)?
                        }
                        _ => return Err(LuaParseErr::Syntax),
                    };
                    out.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                0..0x20 => return Err(LuaParseErr::Syntax),
                other => out.push(other),
            }
            if out.len().is_multiple_of(4096) {
                self.tick()?;
                crate::tree::check_can_alloc_lua(self.lua, out.capacity())?;
            }
        }
    }
}
