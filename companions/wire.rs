use std::{
    io::{self, BufWriter, Read, Write},
    time::Instant,
};
use weavon_base::{
    BudgetError, Fuel,
    hash::{Digest32, Sha256},
    json::{JsonError, JsonKind as K, JsonRef as J, JsonValue},
};
use weavon_companion_ipc::{
    Error as Ipc,
    frame::{MAX_HEADER, PREFIX},
    protocol::{Grant, PROTOCOL},
    schema::Operation,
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

pub(crate) trait WireOutput {
    fn byte_len(&self) -> u64;
    fn write_bytes(&self, out: &mut impl Write) -> io::Result<()>;
}

impl WireOutput for Vec<u8> {
    fn byte_len(&self) -> u64 {
        self.len() as u64
    }
    fn write_bytes(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(self)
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
#[allow(dead_code, reason = "used by press hooks and calc")]
pub(crate) fn finite(s: &str) -> Result<f64> {
    let n: f64 = s.parse().map_err(|_| Invalid)?;
    check(n.is_finite())?;
    Ok(n)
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
                q.push(c);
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

fn core_compatible(core: &str) -> bool {
    matches!(core, env!("CARGO_PKG_VERSION") | "0.3.3")
}

fn result_schema(op: &str) -> Option<(&'static str, u64)> {
    match op {
        "pdf.brotli" => None,
        "pdf.glyphs" => Some(("glyphs", Operation::PdfGlyphs.limits().1)),
        "invoice.xml" => Some(("findings", Operation::InvoiceXml.limits().1)),
        "current.consolidate" => Some(("amendments", Operation::CurrentConsolidate.limits().1)),
        "chart.extract" => Some(("panels", Operation::ChartExtract.limits().1)),
        "report.rollover" => Some(("edits", Operation::ReportRollover.limits().1)),
        "ixbrl.check" => Some(("relationships", Operation::IxbrlCheck.limits().1)),
        "xlsx.calculate" => Some(("cells", Operation::XlsxCalculate.limits().1)),
        "living.link" | "living.list" | "living.remove" | "living.update" | "living.undo" => {
            Some(("result", 32 << 20))
        }
        _ => None,
    }
}

fn result_prefix(op: &str, key: &str, hash: &str) -> String {
    format!(
        r#"{{"op":{},"schema":1,"input_sha256":"{hash}","{key}":["#,
        quote(op)
    )
}

fn job_grant(h: J<'_>, id: u32, host_mode: bool) -> Result<Grant> {
    if host_mode {
        shape(h, 10)?;
        check(number(h, "schema")? == 1)?;
    } else {
        shape(h, 9)?;
    }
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

fn up_to(mut input: impl Read, n: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve(n.min(64 << 10)).map_err(|_| Limit)?;
    let mut chunk = [0u8; 16384];
    while data.len() < n {
        let want = (n - data.len()).min(chunk.len());
        let got = match input.read(&mut chunk[..want]) {
            Ok(0) => break,
            Ok(got) => got,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        data.try_reserve(got).map_err(|_| Limit)?;
        data.extend_from_slice(&chunk[..got]);
    }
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

/// The unread body of a job. Its length is already charged to the grant.
pub(crate) struct Body<'a> {
    input: &'a mut dyn Read,
    unread: &'a mut u64,
    input_hash: Option<&'a mut Sha256>,
    pub len: usize,
}
impl Body<'_> {
    pub fn read_capped(self, cap: usize) -> Result<Vec<u8>> {
        if self.len > cap {
            return Err(Limit);
        }
        *self.unread = 0;
        let bytes = exactly(self.input, self.len)?;
        if let Some(hash) = self.input_hash {
            hash.update(&bytes);
        }
        Ok(bytes)
    }
    #[allow(dead_code, reason = "used by press invoice streaming")]
    pub fn drain(mut self, mut each: impl FnMut(&[u8])) -> Result<()> {
        let mut block = [0u8; 16384];
        let mut left = self.len;
        *self.unread = 0;
        while left > 0 {
            let part = &mut block[..left.min(16384)];
            self.input.read_exact(part)?;
            if let Some(hash) = self.input_hash.as_mut() {
                hash.update(part);
            }
            each(part);
            left -= part.len();
        }
        Ok(())
    }
}

fn drain(input: &mut impl Read, mut left: u64) -> Result<()> {
    let mut block = [0u8; 16384];
    while left > 0 {
        let part = &mut block[..left.min(16384) as usize];
        input.read_exact(part)?;
        left -= part.len() as u64;
    }
    Ok(())
}

fn send(out: &mut impl Write, h: &str, body: u64) -> Result<()> {
    out.write_all(&(h.len() as u32).to_le_bytes())?;
    out.write_all(&body.to_le_bytes())?;
    out.write_all(h.as_bytes())?;
    Ok(())
}

pub(crate) struct Job<'a, 'b> {
    #[allow(
        dead_code,
        reason = "Press accepts different metadata for standalone jobs"
    )]
    pub host_mode: bool,
    #[allow(
        dead_code,
        reason = "Press checks the deadline before publishing a generation"
    )]
    pub started: Instant,
    pub op: &'b str,
    pub meta: J<'b>,
    pub body: Body<'b>,
    pub grant: Grant,
    pub config: Option<J<'a>>,
    #[allow(dead_code, reason = "used by press invoice binding")]
    pub raw_config: Option<&'a str>,
}

/// Standalone clients receive raw results. Hosts negotiate a map of operation
/// names to schema versions and receive results bound to the input digest.
pub fn serve(mut input: impl Read, output: impl Write, config: Option<&str>) -> Result<()> {
    let mut output = BufWriter::new(output);
    let settings = config
        .map(|s| JsonValue::parse(s, &mut Fuel::new(8 << 20, 16 << 20, 32)))
        .transpose()?;
    let cfg = settings.as_ref().map(JsonValue::root);
    let hello = head(&mut input)?.ok_or(Invalid)?;
    let h = hello.json.root();
    let host_mode = match h.kind() {
        K::Object(3) => false,
        K::Object(4) => true,
        _ => return Err(Invalid),
    };
    check(
        hello.body == 0
            && string(h, "t")? == "hello"
            && string(h, "protocol")? == PROTOCOL
            && core_compatible(string(h, "core")?),
    )?;
    let supported = crate::operations(cfg)?;
    let mut active_ops = Vec::new();
    let ready_ops_json = if host_mode {
        let offered = field(h, "ops")?;
        let K::Object(n) = offered.kind() else {
            return Err(Invalid);
        };
        check(n > 0)?;
        let mut pairs = Vec::new();
        for i in 0..n {
            let (name, _) = offered.field(i).ok_or(Invalid)?;
            check(number(offered, name)? == 1)?;
            if !supported.contains(&name) || (name != "pdf.brotli" && result_schema(name).is_none())
            {
                return Err(Unsupported);
            }
            active_ops.push(name);
            pairs.push(format!("{}:1", quote(name)));
        }
        format!("{{{}}}", pairs.join(","))
    } else {
        active_ops.extend_from_slice(&supported);
        let list = active_ops
            .iter()
            .map(|op| quote(op))
            .collect::<Vec<_>>()
            .join(",");
        format!("[{list}]")
    };
    send(
        &mut output,
        &format!(
            r#"{{"t":"ready","protocol":"{PROTOCOL}","name":"{}","version":"{}","ops":{ready_ops_json}}}"#,
            crate::PEER,
            env!("CARGO_PKG_VERSION")
        ),
        0,
    )?;
    output.flush()?;
    let mut id = 1_u32;
    while let Some(next) = head(&mut input)? {
        let start = Instant::now();
        let h = next.json.root();
        let grant = job_grant(h, id, host_mode)?;
        let op = string(h, "op")?;
        let meta = field(h, "meta")?;
        let mut f = fuel(grant);
        let bytes = f.bytes_left();
        let steps = f.steps_left();
        let mut unread = next.body;
        let schema = if host_mode { result_schema(op) } else { None };
        let mut input_hash = Sha256::new();
        let result = (|| {
            if !active_ops.contains(&op) {
                return Err(Unsupported);
            }
            if next.body > crate::MAX_BODY {
                return Err(Limit);
            }
            if let Some((_, limit)) = schema
                && grant.max_out > limit
            {
                return Err(Limit);
            }
            let key = schema.map(|(key, _)| key);
            let len = next.body as usize;
            f.reserve(len)?;
            // Include the envelope in the output limit before a job can publish changes.
            let mut payload = grant;
            if let Some(name) = key {
                let overhead = result_prefix(op, name, "").len() + 64 + 2;
                payload.max_out = grant.max_out.checked_sub(overhead as u64).ok_or(Limit)?;
            }
            let job = Job {
                host_mode,
                started: start,
                op,
                meta,
                body: Body {
                    input: &mut input,
                    unread: &mut unread,
                    input_hash: key.map(|_| &mut input_hash),
                    len,
                },
                grant: payload,
                config: cfg,
                raw_config: config,
            };
            let out = crate::dispatch(job, &mut f)?;
            let wrap = key.map(|key| result_prefix(op, key, &input_hash.finalize().to_string()));
            let total_len =
                out.byte_len() + wrap.as_ref().map_or(0, |prefix| prefix.len() as u64 + 2);
            if total_len > grant.max_out || start.elapsed().as_millis() > u128::from(grant.ms) {
                return Err(Limit);
            }
            Ok((out, wrap, total_len))
        })();
        let code = match result {
            Ok((out, wrap, total_len)) => {
                let used = bytes - f.bytes_left();
                let work = steps - f.steps_left();
                send(
                    &mut output,
                    &format!(r#"{{"t":"done","id":{id},"bytes_used":{used},"steps_used":{work}}}"#),
                    total_len,
                )?;
                if let Some(prefix) = &wrap {
                    output.write_all(prefix.as_bytes())?;
                }
                out.write_bytes(&mut output)?;
                if wrap.is_some() {
                    output.write_all(b"]}")?;
                }
                None
            }
            Err(Limit) => Some("limit"),
            Err(Unsupported) => Some("unsupported"),
            Err(Invalid) => Some("invalid"),
            Err(Io) => return Err(Io),
        };
        if let Some(code) = code {
            let answer = format!(r#"{{"t":"fail","id":{id},"code":"{code}"}}"#);
            send(&mut output, &answer, 0)?;
        }
        output.flush()?;
        if code.is_some() && (host_mode || !crate::CONTINUE_AFTER_FAILURE) {
            return Ok(());
        }
        if unread > grant.bytes.min(crate::MAX_BODY) {
            return Ok(());
        }
        match drain(&mut input, unread) {
            Err(_) if code.is_some() => return Ok(()),
            done => done?,
        }
        id = id.checked_add(1).ok_or(Invalid)?;
    }
    Ok(())
}
