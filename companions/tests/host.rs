use super::{fuel, serve};
use weavon_base::hash::Sha256;
use weavon_companion_ipc::{
    Request, decode_frame, encode_frame,
    protocol::{Grant, Identity, Installation, JobMeta, Message, Sender, Session},
};

pub fn run(core: &str, config: &str, meta: JobMeta<'_>, body: &[u8]) -> Vec<u8> {
    let ops = [meta.operation()];
    let signed = Identity {
        peer: ops[0].owner(),
        version: env!("CARGO_PKG_VERSION"),
        generation: 1,
        executable_sha256: Sha256::digest(b"test peer"),
    };
    let installed = Installation {
        actual: signed,
        signature_valid: true,
        revoked: false,
        host_version_supported: true,
    };
    let mut session = Session::new(core, signed, &ops, installed).unwrap();
    let grant = Grant {
        max_out: 8 << 20,
        bytes: 256 << 20,
        steps: 500_000_000,
        depth: 64,
        ms: 30_000,
    };
    let request = Request { meta, body, grant };
    let frame =
        |h: String, b: &[u8]| encode_frame(h.as_bytes(), b, grant.bytes, &mut fuel()).unwrap();
    let hello = frame(session.hello(), &[]);
    let job = frame(request.header().unwrap(), body);
    let mut replies = Vec::new();
    let input = [hello.as_slice(), job.as_slice()].concat();
    serve(input.as_slice(), &mut replies, Some(config)).unwrap();
    let prefix = u32::from_le_bytes(replies[..4].try_into().unwrap()) as usize;
    let (ready, result) = replies.split_at(12 + prefix);
    for (sender, bytes) in [
        (Sender::Host, hello.as_slice()),
        (Sender::Companion, ready),
        (Sender::Host, job.as_slice()),
    ] {
        let frame = decode_frame(bytes, grant.bytes, &mut fuel()).unwrap();
        session.accept(sender, &frame).unwrap();
    }
    let result = decode_frame(result, grant.max_out, &mut fuel()).unwrap();
    let reply = session.accept(Sender::Companion, &result).unwrap();
    assert!(matches!(reply, Message::Done { .. }), "{reply:?}");
    session.finish(true).unwrap();
    result.body().to_vec()
}
