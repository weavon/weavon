use std::time::{Duration, Instant};
use weavon_base::{Fuel, hash::Sha256};
use weavon_companion_ipc::{
    EDITOR_MAX_BODY, Error, FrameDecoder, Result, decode_frame, encode_frame,
    protocol::{Identity, Installation, JobMeta, Message, Operation, Peer, Sender, Session},
    records::{
        InvoiceDescriptor, MAX_XML, Record, RecordLimits, encode_records, verify_invoice_xml,
    },
};

pub(crate) const ROUNDS: usize = 10_000;

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub(crate) rounds: usize,
    pub(crate) body_bytes: usize,
    pub(crate) fuel_bytes: usize,
    pub(crate) fuel_steps: usize,
    pub(crate) encode: Duration,
    pub(crate) slice: Duration,
    pub(crate) stream: Duration,
    pub(crate) compare: Duration,
    pub(crate) invoice: Duration,
    pub(crate) elapsed: Duration,
}

pub(crate) fn matches_wire(wire: &[u8], header: &[u8], body: &[u8]) -> bool {
    let h = header.len();
    let b = body.len();
    wire.len() == 12 + h + b
        && (0..4).all(|i| wire[i] == (h >> (8 * i)) as u8)
        && (0..8).all(|i| wire[4 + i] == ((b as u64) >> (8 * i)) as u8)
        && &wire[12..12 + h] == header
        && &wire[12 + h..] == body
}

impl Stats {
    fn round(
        &mut self,
        header: &[u8],
        body: &[u8],
        grant: u64,
        chunk: usize,
        fuel: &mut Fuel,
    ) -> Result<()> {
        let start = Instant::now();
        let wire = encode_frame(header, body, grant, fuel)?;
        self.encode += start.elapsed();

        let start = Instant::now();
        let slice = decode_frame(&wire, grant, fuel)?;
        self.slice += start.elapsed();

        let start = Instant::now();
        let mut decoder = FrameDecoder::new(grant, fuel);
        for part in wire.chunks(chunk) {
            decoder.feed(part)?;
        }
        let stream = decoder.finish()?;
        self.stream += start.elapsed();

        let start = Instant::now();
        assert!(matches_wire(&wire, header, body));
        assert_eq!(slice.header(), header);
        assert_eq!(slice.body(), body);
        assert_eq!(stream.header(), slice.header());
        assert_eq!(stream.body(), slice.body());
        assert_eq!(stream.into_wire(), wire);
        self.compare += start.elapsed();
        self.rounds += 1;
        self.body_bytes += body.len();
        Ok(())
    }

    fn invoice_round(&mut self, fuel: &mut Fuel) -> Result<()> {
        let mut xml = vec![b' '; MAX_XML as usize];
        xml[..3].copy_from_slice(b"<i>");
        xml[MAX_XML as usize - 4..].copy_from_slice(b"</i>");
        let schema = vec![b'x'; 1024 * 1024];
        let member = Record {
            key: Sha256::digest(&schema),
            bytes: &schema,
        };
        let map = format!(r#"{{"test/schema.xsd":"{}"}}"#, member.key);
        let pin = Sha256::digest(map.as_bytes());
        let mut records = [
            member,
            Record {
                key: pin,
                bytes: map.as_bytes(),
            },
        ];
        records.sort_unstable_by_key(|r| r.key);
        let limits = RecordLimits {
            max_record: 1024 * 1024,
            max_suffix: 2 * 1024 * 1024,
        };
        let size = (72 + schema.len() + map.len()) as u64;
        let descriptor = InvoiceDescriptor {
            scenario: "test",
            closure_sha256: pin,
            declared_closure_bytes: size,
        };
        let grant = descriptor.body_grant(32 * 1024 * 1024)?;
        let body = encode_records(&xml, &records, limits, grant, fuel)?;
        let header = format!(
            r#"{{"t":"job","id":1,"op":"invoice.xml","schema":1,"max_out":4096,"bytes":67108864,"steps":67108864,"depth":32,"ms":1000,"meta":{{"scenario":"test","closure_sha256":"{pin}","closure_bytes":{size}}}}}"#
        );
        self.round(header.as_bytes(), &body, grant, 65536, fuel)?;

        let start = Instant::now();
        let identity = Identity {
            peer: Peer::Press,
            version: "0.4.0",
            generation: 1,
            executable_sha256: Sha256::digest(b"fixture"),
        };
        let installed = Installation {
            actual: identity,
            signature_valid: true,
            revoked: false,
            host_version_supported: true,
        };
        let mut session = Session::new("0.4.0", identity, &[Operation::InvoiceXml], installed)?;
        for (sender, header) in [
            (
                Sender::Host,
                r#"{"t":"hello","protocol":"companion-ipc-v1","core":"0.4.0","ops":{"invoice.xml":1}}"#,
            ),
            (
                Sender::Companion,
                r#"{"t":"ready","protocol":"companion-ipc-v1","name":"press","version":"0.4.0","ops":{"invoice.xml":1}}"#,
            ),
        ] {
            let wire = encode_frame(header.as_bytes(), &[], 0, fuel)?;
            session.accept(sender, &decode_frame(&wire, 0, fuel)?)?;
        }
        let wire = encode_frame(
            header.as_bytes(),
            &body,
            session.body_grant(Sender::Host, grant),
            fuel,
        )?;
        let frame = decode_frame(&wire, grant, fuel)?;
        let Message::Job {
            meta: JobMeta::InvoiceXml(meta),
            ..
        } = session.accept(Sender::Host, &frame)?
        else {
            return Err(Error::UnexpectedMessage);
        };
        let checked = verify_invoice_xml(frame.body(), meta, descriptor, limits, fuel)?;
        assert_eq!(checked.xml, xml);
        assert_eq!(checked.member("test/schema.xsd"), Some(schema.as_slice()));
        let reply = encode_frame(
            br#"{"t":"done","id":1,"bytes_used":1048576,"steps_used":1048576}"#,
            format!(
                r#"{{"op":"invoice.xml","schema":1,"input_sha256":"{}","findings":[]}}"#,
                Sha256::digest(&body)
            )
            .as_bytes(),
            4096,
            fuel,
        )?;
        session.accept(Sender::Companion, &decode_frame(&reply, 4096, fuel)?)?;
        session.finish(true)?;
        self.invoice = start.elapsed();
        Ok(())
    }
}

pub(crate) fn run() -> Result<Stats> {
    let start = Instant::now();
    let mut stats = Stats::default();
    const BUDGET: usize = 1024 * 1024 * 1024;
    let mut fuel = Fuel::new(BUDGET, BUDGET, 32);
    let mut random = 0x439e_9f11_u32;
    let mut data = [0; 4096];
    for byte in &mut data {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        *byte = (random >> 24) as u8;
    }
    for i in 0..ROUNDS - 2 {
        let n = (i * 1031) % 4096;
        let chunk = [1, 2, 7, 11, 12, 13, 61, 255, 1024, 4096][i % 10];
        let header = format!(r#"{{"protocol":"editor.v1","index":{i},"text":"α"}}"#);
        stats.round(
            header.as_bytes(),
            &data[..n],
            EDITOR_MAX_BODY,
            chunk,
            &mut fuel,
        )?;
    }
    stats.invoice_round(&mut fuel)?;
    let editor = vec![0xa5; EDITOR_MAX_BODY as usize];
    stats.round(
        br#"{"protocol":"editor.v1","receipt":{"moves":[]},"formula_deltas":[]}"#,
        &editor,
        EDITOR_MAX_BODY,
        65536,
        &mut fuel,
    )?;
    stats.elapsed = start.elapsed();
    stats.fuel_bytes = BUDGET - fuel.bytes_left();
    stats.fuel_steps = BUDGET - fuel.steps_left();
    assert_eq!(stats.rounds, ROUNDS);
    Ok(stats)
}
