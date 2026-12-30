use super::{
    BudgetExceeded, Result, UnsupportedPdf,
    lexer::{Lexer, Token},
};
use crate::geometry::MAX_TEXT;
use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone, Default)]
pub(super) enum Encoding {
    #[default]
    Direct,
    WinAnsi,
    Identity(Rc<BTreeMap<u16, char>>),
}
fn code(lex: &mut Lexer<'_>) -> Result<u16> {
    match lex.required()? {
        Token::Text(bytes) => Ok(u16::from_be_bytes(
            bytes.try_into().map_err(|_| UnsupportedPdf)?,
        )),
        _ => Err(UnsupportedPdf),
    }
}
fn win_ansi(b: u8) -> Result<char> {
    let ch = match b {
        0x80..=0x9f => "€•‚ƒ„…†‡ˆ‰Š‹Œ•Ž••‘’“”•–—˜™š›œ•žŸ"
            .chars()
            .nth(usize::from(b - 0x80))
            .ok_or(UnsupportedPdf)?,
        0x7f => '•',
        0xa0 => ' ',
        0xad => '-',
        _ => char::from(b),
    };
    Ok(ch)
}
impl Encoding {
    pub fn cmap(data: &[u8]) -> Result<Self> {
        let mut lex = Lexer {
            data,
            pos: 0,
            left: 65_536,
        };
        let mut map = BTreeMap::new();
        let mut count = None;
        let mut space = false;
        let mut ended = false;
        while let Some(t) = lex.next()? {
            match t.word() {
                Some("begincodespacerange") if count == Some(1) && !space => {
                    if code(&mut lex)? != 0 || code(&mut lex)? != 65535 {
                        return Err(UnsupportedPdf);
                    }
                    lex.require("endcodespacerange")?;
                    space = true;
                }
                Some("beginbfrange") if space && !ended => {
                    for _ in 0..count.ok_or(UnsupportedPdf)? {
                        let from = code(&mut lex)?;
                        let to = code(&mut lex)?;
                        if from > to || lex.required()?.word() != Some("[") {
                            return Err(UnsupportedPdf);
                        }
                        for id in from..=to {
                            let ch =
                                char::from_u32(u32::from(code(&mut lex)?)).ok_or(UnsupportedPdf)?;
                            if ch.is_control() || map.insert(id, ch).is_some() {
                                return Err(UnsupportedPdf);
                            }
                        }
                        lex.require("]")?;
                    }
                    lex.require("endbfrange")?;
                }
                Some("endcmap") => ended = true,
                Some(
                    "usecmap"
                    | "beginbfchar"
                    | "begincodespacerange"
                    | "beginbfrange"
                    | "begincidrange"
                    | "begincidchar",
                ) => return Err(UnsupportedPdf),
                _ => {}
            }
            count = t.integer();
        }
        if !ended || map.is_empty() {
            return Err(UnsupportedPdf);
        }
        Ok(Self::Identity(Rc::new(map)))
    }
    pub fn text(&self, bytes: &[u8]) -> Result<String> {
        let text = match self {
            Self::Identity(map) => {
                let (codes, extra) = bytes.as_chunks::<2>();
                if !extra.is_empty() {
                    return Err(UnsupportedPdf);
                }
                codes
                    .iter()
                    .map(|&pair| {
                        map.get(&u16::from_be_bytes(pair))
                            .copied()
                            .ok_or(UnsupportedPdf)
                    })
                    .collect::<Result<String>>()?
            }
            _ if bytes.starts_with(&[0xfe, 0xff]) => {
                let (codes, extra) = bytes[2..].as_chunks::<2>();
                if !extra.is_empty() {
                    return Err(UnsupportedPdf);
                }
                char::decode_utf16(codes.iter().copied().map(u16::from_be_bytes))
                    .collect::<std::result::Result<String, _>>()
                    .map_err(|_| UnsupportedPdf)?
            }
            Self::WinAnsi => bytes
                .iter()
                .copied()
                .map(win_ansi)
                .collect::<Result<String>>()?,
            Self::Direct if bytes.is_ascii() => bytes.iter().copied().map(char::from).collect(),
            Self::Direct => return Err(UnsupportedPdf),
        };
        if text.len() > MAX_TEXT {
            return Err(BudgetExceeded);
        }
        if text.chars().any(char::is_control) {
            return Err(UnsupportedPdf);
        }
        Ok(text)
    }
}
