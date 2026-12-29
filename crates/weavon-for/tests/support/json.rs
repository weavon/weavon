use std::error::Error;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

type Parsed<T> = Result<T, Box<dyn Error>>;

impl Json {
    pub(crate) fn parse(text: &str) -> Parsed<Self> {
        let mut reader = Reader {
            chars: text.chars().collect(),
            at: 0,
        };
        let value = reader.value()?;
        reader.space();
        match reader.peek() {
            None => Ok(value),
            Some(extra) => Err(format!("{extra:?} after the end of the value").into()),
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(fields) => fields.iter().find(|(name, _)| name == key).map(|f| &f.1),
            _ => None,
        }
    }

    pub(crate) fn at(&self, path: &[&str]) -> Parsed<&Self> {
        path.iter().try_fold(self, |value, key| {
            value
                .get(key)
                .ok_or_else(|| format!("no {key} in {path:?}").into())
        })
    }

    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn list(&self) -> &[Self] {
        match self {
            Self::List(items) => items,
            _ => &[],
        }
    }

    pub(crate) fn keys(&self) -> Vec<&str> {
        match self {
            Self::Object(fields) => fields.iter().map(|(name, _)| name.as_str()).collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn texts(&self) -> Vec<&str> {
        self.list().iter().filter_map(Self::text).collect()
    }
}

struct Reader {
    chars: Vec<char>,
    at: usize,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn next(&mut self) -> Parsed<char> {
        let found = self.peek().ok_or("the text ends inside a value")?;
        self.at += 1;
        Ok(found)
    }

    fn space(&mut self) {
        while self.peek().is_some_and(|c| " \t\r\n".contains(c)) {
            self.at += 1;
        }
    }

    fn expect(&mut self, text: &str) -> Parsed<()> {
        for wanted in text.chars() {
            let found = self.next()?;
            if found != wanted {
                return Err(format!("{found:?} where {wanted:?} must be, at {}", self.at).into());
            }
        }
        Ok(())
    }

    fn value(&mut self) -> Parsed<Json> {
        self.space();
        match self.peek().ok_or("a value is missing")? {
            'n' => self.expect("null").map(|()| Json::Null),
            't' => self.expect("true").map(|()| Json::Bool(true)),
            'f' => self.expect("false").map(|()| Json::Bool(false)),
            '"' => self.string().map(Json::Text),
            '[' => {
                let mut items = Vec::new();
                self.members('[', ']', |reader| {
                    items.push(reader.value()?);
                    Ok(())
                })?;
                Ok(Json::List(items))
            }
            '{' => {
                let mut fields: Vec<(String, Json)> = Vec::new();
                self.members('{', '}', |reader| {
                    reader.space();
                    let name = reader.string()?;
                    if fields.iter().any(|(other, _)| *other == name) {
                        return Err(format!("the key {name} appears two times").into());
                    }
                    reader.space();
                    reader.expect(":")?;
                    fields.push((name, reader.value()?));
                    Ok(())
                })?;
                Ok(Json::Object(fields))
            }
            _ => self.number(),
        }
    }

    fn members(
        &mut self,
        open: char,
        close: char,
        mut member: impl FnMut(&mut Self) -> Parsed<()>,
    ) -> Parsed<()> {
        self.expect(&open.to_string())?;
        self.space();
        if self.peek() == Some(close) {
            self.at += 1;
            return Ok(());
        }
        loop {
            member(self)?;
            self.space();
            match self.next()? {
                ',' => {}
                found if found == close => return Ok(()),
                found => return Err(format!("{found:?} between two members").into()),
            }
        }
    }

    fn string(&mut self) -> Parsed<String> {
        self.expect("\"")?;
        let mut text = String::new();
        loop {
            match self.next()? {
                '"' => return Ok(text),
                '\\' => {
                    let escaped = self.next()?;
                    text.push(match escaped {
                        '"' | '\\' | '/' => escaped,
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'u' => {
                            let digits: String =
                                (0..4).map(|_| self.next()).collect::<Parsed<_>>()?;
                            char::from_u32(u32::from_str_radix(&digits, 16)?)
                                .ok_or("a surrogate escape")?
                        }
                        other => return Err(format!("the escape {other:?}").into()),
                    });
                }
                control if control < ' ' => return Err("a raw control character".into()),
                other => text.push(other),
            }
        }
    }

    fn number(&mut self) -> Parsed<Json> {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_digit() || "+-.eE".contains(c))
        {
            self.at += 1;
        }
        let digits: String = self.chars[start..self.at].iter().collect();
        Ok(Json::Number(digits.parse()?))
    }
}
