use std::io::{Read, Write};
use weavon_base::{
    BudgetError, Fuel,
    hash::Digest32,
    json::{JsonError, JsonKind as K, JsonRef as J, JsonValue},
};
use weavon_companion_ipc::{
    Error as Ipc,
    frame::{MAX_HEADER, PREFIX},
    protocol::{Grant, PROTOCOL},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Unsupported,
    Limit,
    Io,
}
pub type Result<T> = std::result::Result<T, Error>;
use Error::*;

impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Io
    }
}
impl From<BudgetError> for Error {
    fn from(_: BudgetError) -> Self {
        Limit
    }
}
impl From<JsonError> for Error {
    fn from(e: JsonError) -> Self {
        if matches!(e, JsonError::Budget(_)) {
            Limit
        } else {
            Invalid
        }
    }
}
impl From<Ipc> for Error {
    fn from(e: Ipc) -> Self {
        match e {
            Ipc::Budget(_)
            | Ipc::BodyLimit
            | Ipc::RecordLimit
            | Ipc::DecodedLimit
            | Ipc::SuffixLimit => Limit,
            _ => Invalid,
        }
    }
}

pub(crate) fn check(valid: bool) -> Result<()> {
    valid.then_some(()).ok_or(Invalid)
}
pub(crate) fn field<'a>(v: J<'a>, name: &str) -> Result<J<'a>> {
    v.get(name).ok_or(Invalid)
}
pub(crate) fn shape(v: J<'_>, n: usize) -> Result<()> {
    check(v.kind() == K::Object(n))
}
pub(crate) fn text(v: J<'_>) -> Result<&str> {
    if let K::String(s) = v.kind() {
        Ok(s)
    } else {
        Err(Invalid)
    }
}
pub(crate) fn string<'a>(v: J<'a>, name: &str) -> Result<&'a str> {
    text(field(v, name)?)
}
pub(crate) fn digest(v: J<'_>, name: &str) -> Result<Digest32> {
    Digest32::from_hex(string(v, name)?).map_err(|_| Invalid)
}
pub(crate) fn number(v: J<'_>, name: &str) -> Result<u64> {
    if let K::Number(s) = field(v, name)?.kind() {
        s.parse().map_err(|_| Invalid)
    } else {
        Err(Invalid)
    }
}
pub(crate) fn items(v: J<'_>) -> Result<impl ExactSizeIterator<Item = J<'_>>> {
    let K::Array(n) = v.kind() else {
        return Err(Invalid);
    };
    Ok((0..n).map(move |i| v.element(i).unwrap_or(v)))
}
pub(crate) fn quote(s: &str) -> String {
    use std::fmt::Write;
    let mut q = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                q.push('\\');
                q.push(c)
            }
            '\0'..='\u{1f}' => {
                let _ = write!(q, "\\u{:04x}", c as u32);
            }
            _ => q.push(c),
        }
    }
    q.push('"');
    q
}

fn job_grant(h: J<'_>, id: u32) -> Result<Grant> {
    shape(h, 9)?;
    check(string(h, "t")? == "job" && number(h, "id")? == u64::from(id))?;
    let positive = |k| number(h, k).and_then(|n| if n == 0 { Err(Invalid) } else { Ok(n) });
    Ok(Grant {
        max_out: positive("max_out")?,
        bytes: positive("bytes")?,
        steps: positive("steps")?,
        depth: positive("depth")?.try_into().map_err(|_| Invalid)?,
        ms: positive("ms")?,
    })
}

pub(crate) fn fuel(g: Grant) -> Fuel {
    Fuel::new(
        g.bytes.min(crate::MAX_BYTES) as usize,
        g.steps.min(usize::MAX as u64) as usize,
        g.depth.min(96).into(),
    )
}

fn up_to(input: impl Read, n: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(n).map_err(|_| Limit)?;
    input.take(n as u64).read_to_end(&mut data)?;
    Ok(data)
}
fn exactly(input: impl Read, n: usize) -> Result<Vec<u8>> {
    let data = up_to(input, n)?;
    if data.len() < n {
        return Err(Io);
    }
    Ok(data)
}

struct Head {
    json: JsonValue,
    body: u64,
}

fn head(mut input: impl Read) -> Result<Option<Head>> {
    let prefix = up_to(&mut input, PREFIX)?;
    if prefix.is_empty() {
        return Ok(None);
    }
    let (header, body) = prefix.split_first_chunk().ok_or(Io)?;
    let header = u32::from_le_bytes(*header) as usize;
    let body = u64::from_le_bytes(body.try_into().map_err(|_| Io)?);
    check((1..=MAX_HEADER).contains(&header))?;
    let json = JsonValue::parse_bytes(
        &exactly(input, header)?,
        &mut Fuel::new(2 << 20, 2 << 20, 32),
    )?;
    Ok(Some(Head { json, body }))
}

pub(crate) struct Body<'a> {
    pub(crate) input: &'a mut dyn Read,
    pub len: usize,
}
impl Body<'_> {
    pub fn read(self, cap: usize) -> Result<Vec<u8>> {
        if self.len > cap {
            return Err(Limit);
        }
        exactly(self.input, self.len)
    }
}

fn send(out: &mut impl Write, h: &str, body: &[u8]) -> Result<()> {
    out.write_all(&(h.len() as u32).to_le_bytes())?;
    out.write_all(&(body.len() as u64).to_le_bytes())?;
    out.write_all(h.as_bytes())?;
    out.write_all(body)?;
    out.flush()?;
    Ok(())
}

pub(crate) struct Job<'a> {
    pub op: &'a str,
    pub meta: J<'a>,
    pub body: Body<'a>,
    pub grant: Grant,
    pub config: Option<(J<'a>, &'a str)>,
}

/// Serve sequential jobs on a host-authenticated connection. A failed job ends the session.
pub fn serve(mut input: impl Read, mut output: impl Write, config: Option<&str>) -> Result<()> {
    let settings = config
        .map(|s| JsonValue::parse(s, &mut Fuel::new(8 << 20, 16 << 20, 32)))
        .transpose()?;
    let cfg = settings.as_ref().map(JsonValue::root);
    let hello = head(&mut input)?.ok_or(Invalid)?;
    let h = hello.json.root();
    shape(h, 3)?;
    check(
        hello.body == 0
            && string(h, "t")? == "hello"
            && string(h, "protocol")? == PROTOCOL
            && string(h, "core")? == env!("CARGO_PKG_VERSION"),
    )?;
    let ops = crate::dispatch::operations(cfg)?;
    let advertised = ops.iter().map(|op| quote(op)).collect::<Vec<_>>().join(",");
    send(
        &mut output,
        &format!(
            r#"{{"t":"ready","protocol":"{PROTOCOL}","name":"{}","version":"{}","ops":[{advertised}]}}"#,
            crate::PEER,
            env!("CARGO_PKG_VERSION")
        ),
        &[],
    )?;
    let mut id = 1_u32;
    while let Some(next) = head(&mut input)? {
        let start = std::time::Instant::now();
        let h = next.json.root();
        let grant = job_grant(h, id)?;
        let op = string(h, "op")?;
        let meta = field(h, "meta")?;
        let mut f = fuel(grant);
        let (bytes, steps) = (f.bytes_left(), f.steps_left());
        let result = (|| {
            if !ops.contains(&op) {
                return Err(Unsupported);
            }
            if next.body > crate::MAX_BODY as u64 {
                return Err(Limit);
            }
            let len = next.body as usize;
            f.reserve(len)?;
            let job = Job {
                op,
                meta,
                body: Body {
                    input: &mut input,
                    len,
                },
                grant,
                config: cfg.zip(config),
            };
            let out = crate::dispatch::run(job, &mut f)?;
            if out.len() as u64 > grant.max_out
                || start.elapsed().as_millis() > u128::from(grant.ms)
            {
                return Err(Limit);
            }
            Ok(out)
        })();
        let code = match result {
            Ok(out) => {
                let used = bytes - f.bytes_left();
                let work = steps - f.steps_left();
                send(
                    &mut output,
                    &format!(r#"{{"t":"done","id":{id},"bytes_used":{used},"steps_used":{work}}}"#),
                    &out,
                )?;
                id = id.checked_add(1).ok_or(Invalid)?;
                continue;
            }
            Err(Limit) => "limit",
            Err(Unsupported) => "unsupported",
            Err(Invalid) => "invalid",
            Err(Io) => return Err(Io),
        };
        return send(
            &mut output,
            &format!(r#"{{"t":"fail","id":{id},"code":"{code}"}}"#),
            &[],
        );
    }
    Ok(())
}
