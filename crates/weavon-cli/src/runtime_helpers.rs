use crate::opts;
use crate::settings::Settings;

thread_local! {
    static SANDBOX_WALK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) struct SandboxWalkGuard(bool);

impl Drop for SandboxWalkGuard {
    fn drop(&mut self) {
        SANDBOX_WALK.with(|flag| flag.set(self.0));
    }
}

pub(super) fn reset_sandbox_walk() -> SandboxWalkGuard {
    SandboxWalkGuard(SANDBOX_WALK.with(|flag| flag.replace(false)))
}

pub(super) fn set_sandbox_walk(active: bool) {
    SANDBOX_WALK.with(|flag| flag.set(active));
}

pub(crate) fn sandbox_walk_active() -> bool {
    SANDBOX_WALK.with(std::cell::Cell::get)
}

/// Returns the host of a conversion without `--sandbox`: the real system,
/// with the network policy and native SSRF guard of the conversion. Each
/// conversion has its own host, so the policy of one conversion does not
/// change another.
pub(crate) fn native_host(settings: &Settings, inputs: &[String]) -> weavon::GuardedNativeHost {
    weavon::GuardedNativeHost::for_mode(settings.native.mode, settings.native.offline, inputs)
}

#[inline(never)]
pub(crate) fn read_at_most(
    reader: &mut dyn std::io::Read,
    limit: u64,
    bytes: &mut Vec<u8>,
) -> std::io::Result<()> {
    use std::io::Read as _;
    reader.take(limit).read_to_end(bytes).map(|_| ())
}

pub(crate) fn start_thread(
    name: &str,
    stack_bytes: usize,
    work: Box<dyn FnOnce() + Send>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .stack_size(stack_bytes)
        .spawn(work)
}

#[inline(never)]
pub(crate) fn spawn_scoped<'scope, 'env>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    stack_bytes: Option<usize>,
    work: Box<dyn FnOnce() + Send + 'scope>,
) -> std::io::Result<std::thread::ScopedJoinHandle<'scope, ()>> {
    let mut builder = std::thread::Builder::new();
    if let Some(stack) = stack_bytes {
        builder = builder.stack_size(stack);
    }
    builder.spawn_scoped(scope, work)
}

pub(crate) fn cached_host(
    inner: Box<dyn weavon::Host>,
    cache: std::sync::Arc<weavon::cache::BatchCache>,
    policy: Option<weavon::CapabilityPolicy>,
) -> Box<dyn weavon::Host> {
    let layer = |lent| -> Box<dyn weavon::Host> {
        let host = weavon::cache::CachedHost::new(lent, cache);
        Box::new(match policy {
            Some(policy) => host.with_read_policy(policy),
            None => host,
        })
    };
    let take =
        |context: &mut weavon::Context| context.replace_host(weavon::PureHost::default().boxed());
    weavon::Context::new(inner).with_host_layer(layer, take)
}

/// Returns `true` when the command line turns on the sandbox: the last
/// `--sandbox` option has no value or a value other than `false`.
pub(crate) fn sandbox_requested(parsed: &opts::Parsed) -> bool {
    parsed
        .actions
        .iter()
        .rfind(|action| action.opt == opts::Opt::Sandbox)
        .is_some_and(|action| {
            !action
                .value
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case("false"))
        })
}
