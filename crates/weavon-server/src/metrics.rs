//! Server counters, the cancel tokens of running jobs, and the native
//! observability routes `/healthz` and `/metrics`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use weavon_core::CancelToken;

use crate::http::{Cors, Request, Response};

const HEALTH_TYPE: &str = "application/json; charset=utf-8";
const METRICS_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// Counters of the HTTP service. Each counter only increases, except
/// `in_flight`.
#[derive(Default)]
pub(crate) struct ServerMetrics {
    requests: AtomicU64,
    conversions: AtomicU64,
    errors: AtomicU64,
    timeouts: AtomicU64,
    rejected: AtomicU64,
    in_flight: AtomicU64,
}

impl ServerMetrics {
    /// Counts a request that a connection worker serves until the guard
    /// drops. A panic or an early return also drops the guard.
    pub(crate) fn enter(&self) -> InFlight<'_> {
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        InFlight(self)
    }

    /// Counts a response with status `status`.
    pub(crate) fn respond(&self, status: u16) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        if status >= 400 {
            self.errors.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Counts a job that the conversion pool completed.
    pub(crate) fn convert(&self) {
        self.conversions.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts a request that passed its deadline.
    pub(crate) fn timeout(&self) {
        self.timeouts.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts a request that got 503 because a queue was full.
    pub(crate) fn reject(&self) {
        self.rejected.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn timeouts(&self) -> u64 {
        self.timeouts.load(Ordering::Relaxed)
    }

    /// Writes the counters in the Prometheus text format 0.0.4.
    #[inline(never)]
    fn exposition(&self) -> String {
        let counters = [
            &self.requests,
            &self.conversions,
            &self.errors,
            &self.timeouts,
            &self.rejected,
            &self.in_flight,
        ];
        let spec = cold!(
            "weavon_requests_total\tcounter\tHTTP requests that got a response.\nweavon_conversions_total\tcounter\tJobs that the conversion pool completed.\nweavon_errors_total\tcounter\tResponses with a status of 400 or more.\nweavon_timeouts_total\tcounter\tRequests that passed the request deadline.\nweavon_rejected_503_total\tcounter\tRequests that got 503 because a queue was full.\nweavon_in_flight\tgauge\tRequests for which the server has not yet chosen a response."
        );
        let mut text = String::new();
        for (line, counter) in spec.lines().zip(counters) {
            let mut parts = line.split('\t');
            let (Some(name), Some(kind), Some(help)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let value = counter.load(Ordering::Relaxed).to_string();
            text.push_str(&weavon_data::concat_slices(&[
                "# HELP ",
                name,
                " ",
                help,
                "\n# TYPE ",
                name,
                " ",
                kind,
                "\n",
                name,
                " ",
                &value,
                "\n",
            ]));
        }
        text
    }
}

/// Decrements the in-flight gauge when it drops.
pub(crate) struct InFlight<'a>(&'a ServerMetrics);

impl InFlight<'_> {
    pub(crate) fn respond(self, status: u16) {
        self.0.respond(status);
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The cancel tokens of the jobs that run now. A server stop cancels each
/// of them, and each job that starts after the stop.
#[derive(Default)]
pub(crate) struct ActiveJobs {
    state: Mutex<Jobs>,
}

#[derive(Default)]
struct Jobs {
    next: u64,
    stopped: bool,
    tokens: Vec<(u64, CancelToken)>,
}

impl ActiveJobs {
    /// Records `token` until the guard drops.
    pub(crate) fn register(&self, token: &CancelToken) -> Registration<'_> {
        let mut jobs = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if jobs.stopped {
            token.cancel();
        }
        let id = jobs.next;
        jobs.next += 1;
        jobs.tokens.push((id, token.clone()));
        Registration { jobs: self, id }
    }

    /// Cancels each recorded token and each token that registers later.
    pub(crate) fn cancel_all(&self) {
        let mut jobs = self.state.lock().unwrap_or_else(|error| error.into_inner());
        jobs.stopped = true;
        for (_, token) in &jobs.tokens {
            token.cancel();
        }
    }
}

/// Removes a token from [`ActiveJobs`] when it drops.
pub(crate) struct Registration<'a> {
    jobs: &'a ActiveJobs,
    id: u64,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let mut jobs = self
            .jobs
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(pos) = jobs.tokens.iter().position(|(id, _)| *id == self.id) {
            jobs.tokens.swap_remove(pos);
        }
    }
}

/// Answers `/healthz` and `/metrics` in native mode, without the conversion
/// pool. Returns `None` for each other path.
pub(crate) fn route(
    request: &Request,
    metrics: &ServerMetrics,
    ready: impl FnOnce() -> bool,
    cors: Cors<'_>,
) -> Option<Response> {
    // The router answers a CORS preflight request.
    if request.method == "OPTIONS" {
        return None;
    }
    let mut response = if is_health(request) {
        health(request, ready)
    } else if path(request) != "/metrics" {
        return None;
    } else if is_read(request) {
        Response::with_body(200, METRICS_TYPE, metrics.exposition())
    } else {
        not_a_read()
    };
    response.cors(cors);
    Some(response)
}

fn path(request: &Request) -> &str {
    let path = request.target.split(['?', '#']).next().unwrap_or_default();
    path.strip_suffix('/').unwrap_or(path)
}

fn is_read(request: &Request) -> bool {
    matches!(request.method.as_str(), "GET" | "HEAD")
}

fn not_a_read() -> Response {
    let mut response = Response::empty(405);
    response.headers.push(("Allow".into(), "GET, HEAD".into()));
    response
}

pub(crate) fn is_health(request: &Request) -> bool {
    path(request) == "/healthz"
}

pub(crate) fn health(request: &Request, ready: impl FnOnce() -> bool) -> Response {
    if !is_read(request) {
        return not_a_read();
    }
    let (status, word) = if ready() {
        (200, "ok")
    } else {
        (503, "unavailable")
    };
    Response::with_body(
        status,
        HEALTH_TYPE,
        say!(
            r#"{"status":"{}","version":"{}","mode":"native"}"#,
            word,
            weavon::WEAVON_VERSION
        ),
    )
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn the_in_flight_gauge_drops_after_a_panic() {
        let metrics = ServerMetrics::default();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = metrics.enter();
            assert_eq!(metrics.in_flight.load(Ordering::Relaxed), 1);
            panic!("stop");
        }));
        assert!(result.is_err());
        assert_eq!(metrics.in_flight.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_stop_cancels_running_and_later_jobs() {
        let jobs = ActiveJobs::default();
        let running = CancelToken::new();
        let done = CancelToken::new();
        let _running = jobs.register(&running);
        drop(jobs.register(&done));
        jobs.cancel_all();
        assert!(running.is_cancelled());
        assert!(!done.is_cancelled());
        let later = CancelToken::new();
        let _later = jobs.register(&later);
        assert!(later.is_cancelled());
    }

    #[test]
    fn the_health_answer_is_503_when_no_conversion_can_start() {
        let request = Request {
            method: "GET".into(),
            target: "/healthz".into(),
            headers: Vec::new(),
            body: Vec::new(),
            keep_alive: false,
            http_1_1: true,
        };
        let metrics = ServerMetrics::default();
        let ready = route(&request, &metrics, || true, Cors::default()).unwrap();
        let unready = route(&request, &metrics, || false, Cors::default()).unwrap();
        assert_eq!((ready.status, unready.status), (200, 503));
        assert_eq!(
            String::from_utf8_lossy(&unready.body),
            format!(
                r#"{{"status":"unavailable","version":"{}","mode":"native"}}"#,
                weavon::WEAVON_VERSION
            )
        );
    }

    #[test]
    fn health_and_metrics_cors_headers_follow_allowed_origin() {
        let request = Request {
            method: "GET".into(),
            target: "/healthz".into(),
            headers: vec![("origin".into(), "https://app.example".into())],
            body: Vec::new(),
            keep_alive: false,
            http_1_1: true,
        };
        let metrics = ServerMetrics::default();
        let blocked = route(&request, &metrics, || true, Cors::default()).unwrap();
        assert!(
            blocked
                .headers
                .iter()
                .all(|(name, _)| !name.eq_ignore_ascii_case("Access-Control-Allow-Origin"))
        );
        let allowed = route(
            &request,
            &metrics,
            || true,
            Cors {
                origin: Some(crate::http::AllowedOrigin::Exact("https://app.example")),
                vary: true,
            },
        )
        .unwrap();
        assert!(allowed.headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("Access-Control-Allow-Origin")
                && value == "https://app.example"
        }));
        assert!(
            allowed
                .headers
                .iter()
                .any(|(name, value)| { name.eq_ignore_ascii_case("Vary") && value == "Origin" })
        );
    }

    #[test]
    fn the_exposition_has_help_and_type_lines() {
        let metrics = ServerMetrics::default();
        metrics.respond(200);
        metrics.respond(404);
        metrics.reject();
        let text = metrics.exposition();
        assert!(text.contains("# HELP weavon_requests_total "));
        assert!(text.contains("# TYPE weavon_requests_total counter\nweavon_requests_total 2\n"));
        assert!(text.contains("weavon_errors_total 1\n"));
        assert!(text.contains("weavon_rejected_503_total 1\n"));
        assert!(text.contains("# TYPE weavon_in_flight gauge\nweavon_in_flight 0\n"));
    }
}
