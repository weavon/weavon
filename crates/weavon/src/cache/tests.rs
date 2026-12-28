use std::time::{Duration, SystemTime};

use weavon_core::{
    FetchRequest, FetchResponse, Host, ProcessOutput, ProcessRequest, StandardStream,
};

use super::cached_host::read_bounded;
use super::*;

/// A folder in the temporary folder that the test removes at the end.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!(
            "weavon-cache-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn file(&self, name: &str, contents: &str) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, contents).unwrap();
        path.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn set_modified(path: &str, time: SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

#[test]
fn threads_share_one_entry_for_one_file_version() {
    let dir = TempDir::new("threads");
    let path = dir.file("style.css", "body { color: red }");
    let cache = BatchCache::new();
    let results: Vec<Arc<[u8]>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let cache = Arc::clone(&cache);
                let path = path.clone();
                scope.spawn(move || {
                    let mut bytes = cache.get_or_load_bytes(&path).unwrap();
                    for _ in 1..10 {
                        bytes = cache.get_or_load_bytes(&path).unwrap();
                    }
                    bytes
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for bytes in &results {
        assert_eq!(&**bytes, b"body { color: red }");
    }
    let stats = cache.stats();
    assert_eq!(stats.hits + stats.misses, 80);
    assert!(stats.hits >= 72, "{stats:?}");
    assert_eq!(stats.entries, 1);
    // A later read gives the bytes of the shared entry.
    let again = cache.get_or_load_bytes(&path).unwrap();
    assert!(results.iter().any(|bytes| Arc::ptr_eq(bytes, &again)));
}

#[test]
fn a_new_modification_time_or_length_gives_a_new_entry() {
    let dir = TempDir::new("mtime");
    let path = dir.file("a.csl", "one");
    let early = SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800);
    set_modified(&path, early);
    let cache = BatchCache::new();
    assert_eq!(&*cache.get_or_load_bytes(&path).unwrap(), b"one");
    // The same length and a new time.
    std::fs::write(&path, "two").unwrap();
    set_modified(&path, early + Duration::from_secs(5));
    assert_eq!(&*cache.get_or_load_bytes(&path).unwrap(), b"two");
    // A new length.
    std::fs::write(&path, "three").unwrap();
    assert_eq!(&*cache.get_or_load_bytes(&path).unwrap(), b"three");
    assert_eq!(&*cache.get_or_load_bytes(&path).unwrap(), b"three");
    let stats = cache.stats();
    assert_eq!((stats.hits, stats.misses), (1, 3));
    assert!(cache.get_or_load_bytes(dir.0.join("missing")).is_err());
}

#[test]
fn templates_compile_once_and_recompile_after_a_change() {
    let dir = TempDir::new("template");
    let path = dir.file("t.html", "\u{feff}<b>$x$</b>\r\n");
    let cache = BatchCache::new();
    let mut no_partials = |_: &str| -> Result<String> { Err(Error::Template("none".into())) };
    let first = cache
        .get_or_compile_template(&path, 64, &mut no_partials)
        .unwrap();
    let second = cache
        .get_or_compile_template(&path, 64, &mut no_partials)
        .unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(first.source(), "<b>$x$</b>\n");
    std::fs::write(&path, "<i>$x$</i>\n").unwrap();
    let third = cache
        .get_or_compile_template(&path, 64, &mut no_partials)
        .unwrap();
    assert_eq!(third.source(), "<i>$x$</i>\n");
    std::fs::write(&path, "$if(x)$").unwrap();
    assert!(matches!(
        cache.get_or_compile_template(&path, 64, &mut no_partials),
        Err(Error::Template(_))
    ));
}

#[test]
fn a_template_with_partials_is_not_kept() {
    let dir = TempDir::new("partials");
    let path = dir.file("t.html", "$part()$");
    let cache = BatchCache::new();
    let mut calls = 0;
    let mut load = |_: &str| -> Result<String> {
        calls += 1;
        Ok("p".to_owned())
    };
    cache.get_or_compile_template(&path, 64, &mut load).unwrap();
    cache.get_or_compile_template(&path, 64, &mut load).unwrap();
    assert_eq!(calls, 2);
}

#[test]
fn parsed_values_are_shared_per_type() {
    let dir = TempDir::new("parsed");
    let path = dir.file("refs.txt", "a\nb\nc\n");
    let cache = BatchCache::new();
    let mut parses = 0;
    for _ in 0..3 {
        let lines = cache
            .get_or_parse(&path, |bytes| {
                parses += 1;
                Ok(bytes.split(|b| *b == b'\n').count())
            })
            .unwrap();
        assert_eq!(*lines, 4);
    }
    let text = cache
        .get_or_parse(&path, |bytes| {
            Ok(String::from_utf8_lossy(bytes).into_owned())
        })
        .unwrap();
    assert_eq!(*text, "a\nb\nc\n");
    assert_eq!(parses, 1);
}

#[cfg(feature = "citeproc")]
#[test]
fn bibliographies_parse_once() {
    let dir = TempDir::new("bib");
    let path = dir.file("refs.bib", "@book{key, title={T}, year={2020}}\n");
    let cache = BatchCache::new();
    let mut context = weavon_core::Context::pure();
    let format = weavon_citeproc::filter::BibFormat::BibTeX;
    let first = cache
        .get_or_parse_references(&path, format, &mut context)
        .unwrap();
    let second = cache
        .get_or_parse_references(&path, format, &mut context)
        .unwrap();
    assert_eq!(first.len(), 1);
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn the_cached_host_keeps_a_file_from_its_second_read() {
    let dir = TempDir::new("host");
    let input = dir.file("input.md", "# Input\n");
    let shared = dir.file("template.html", "$body$\n");
    let cache = BatchCache::new();
    let mut host = CachedHost::new(weavon_core::NativeHost, Arc::clone(&cache));
    assert_eq!(host.read_file(&input).unwrap(), b"# Input\n");
    assert_eq!(cache.stats().entries, 0);
    for _ in 0..3 {
        assert_eq!(host.read_file(&shared).unwrap(), b"$body$\n");
    }
    assert_eq!(cache.stats().entries, 1);
    assert_eq!(cache.stats().hits, 1);
    let error = host.read_file_limited(&shared, 2).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
    assert!(host.read_file(&dir.file("x", "")).unwrap().is_empty());
    assert!(host.read_file("/no/such/weavon/file").is_err());
}

#[test]
fn the_byte_budget_stops_new_entries() {
    let dir = TempDir::new("budget");
    let small = dir.file("small.css", "0123456789");
    let large = dir.file("large.css", "0123456789abcdef");
    let cache = BatchCache::with_budget(20);
    for _ in 0..2 {
        assert_eq!(&*cache.get_or_load_bytes(&small).unwrap(), b"0123456789");
    }
    assert_eq!(cache.stats().entries, 1);
    // The second file does not fit in the rest of the budget, so the cache
    // reads it each time and keeps no entry for it.
    for _ in 0..2 {
        assert_eq!(
            &*cache.get_or_load_bytes(&large).unwrap(),
            b"0123456789abcdef"
        );
    }
    let stats = cache.stats();
    assert_eq!(stats.entries, 1);
    assert_eq!((stats.hits, stats.misses), (1, 3));
}

#[test]
fn a_folder_is_not_a_cache_key() {
    let dir = TempDir::new("folder");
    let error = FileKey::of(&dir.0).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[cfg(unix)]
#[test]
fn a_device_gets_the_refusal_of_the_inner_host() {
    let cache = BatchCache::new();
    let mut host = CachedHost::new(weavon_core::NativeHost, Arc::clone(&cache));
    let error = host.read_file_limited("/dev/zero", 16).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(cache.stats().entries, 0);
}

#[test]
fn relative_paths_use_the_working_directory_of_the_inner_host() {
    let dir = TempDir::new("relative");
    dir.file("shared.css", "inner");
    let cache = BatchCache::new();
    let mut inner = weavon_core::ScopedNativeHost::new();
    inner
        .set_working_directory(&dir.0.to_string_lossy())
        .unwrap();
    let mut host = CachedHost::new(inner, Arc::clone(&cache));
    for _ in 0..3 {
        assert_eq!(host.read_file("shared.css").unwrap(), b"inner");
        assert_eq!(host.read_file_limited("shared.css", 5).unwrap(), b"inner");
    }
    assert_eq!(cache.stats().entries, 1);
}

#[test]
fn a_read_policy_confines_each_file_read_but_not_a_font() {
    let dir = TempDir::new("policy");
    let outside = dir.file("outside.css", "outside");
    let font = dir.file("outside.ttf", "font");
    std::fs::create_dir(dir.0.join("root")).unwrap();
    let inside = dir.file("root/inside.css", "inside");
    let named = dir.file("named.css", "named");
    let policy = weavon_core::CapabilityPolicy::deny_all()
        .allow_read_root(dir.0.join("root").to_string_lossy())
        .allow_read_file(&named);
    let cache = BatchCache::new();
    let mut host = CachedHost::new(weavon_core::ScopedNativeHost::new(), cache);
    assert_eq!(host.read_file(&outside).unwrap(), b"outside");
    let mut host = host.with_read_policy(policy);
    for (path, text) in [(&inside, "inside"), (&named, "named")] {
        assert_eq!(host.read_file(path).unwrap(), text.as_bytes());
        assert!(host.file_exists(path));
    }
    for result in [
        host.read_file(&outside),
        host.read_file_limited(&outside, 99),
        host.read_regular_file(&outside, None),
    ] {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }
    assert!(!host.file_exists(&outside));
    assert_eq!(host.read_font(&font, 99).unwrap(), b"font");

    let parent = dir.0.to_string_lossy();
    let made = host.create_temporary_directory(&parent, "made").unwrap();
    let output = format!("{made}/output.pdf");
    host.write_file(&output, b"pdf").unwrap();
    assert_eq!(host.read_file(&output).unwrap(), b"pdf");
    assert!(host.read_file(&outside).is_err());
}

#[test]
fn a_sandboxed_inner_host_does_not_use_the_cache() {
    let dir = TempDir::new("sandboxed");
    let path = dir.file("secret.css", "real");
    let cache = BatchCache::new();
    let mut host = CachedHost::new(weavon_core::PureHost::sandboxed(), Arc::clone(&cache));
    assert!(host.read_file(&path).is_err());
    assert!(host.read_file_limited(&path, 100).is_err());
    let stats = cache.stats();
    assert_eq!((stats.hits, stats.misses, stats.entries), (0, 0, 0));
}

#[test]
fn parse_warnings_go_to_each_context() {
    let dir = TempDir::new("warnings");
    let path = dir.file("refs.txt", "a\n");
    let cache = BatchCache::new();
    let mut parses = 0;
    let mut contexts = [weavon_core::Context::pure(), weavon_core::Context::pure()];
    for context in &mut contexts {
        let value = cache
            .get_or_parse_with_context(&path, context, |bytes, context| {
                parses += 1;
                context.report(LogMessage::IgnoredElement("x".into()));
                context.emit_diagnostic(weavon_core::Diagnostic::warning("W_TEST", "w"));
                Ok(bytes.len())
            })
            .unwrap();
        assert_eq!(*value, 2);
    }
    assert_eq!(parses, 1);
    for context in &contexts {
        assert_eq!(context.log(), [LogMessage::IgnoredElement("x".into())]);
        assert_eq!(context.diagnostics().len(), 1);
        assert_eq!(context.diagnostics()[0].code, "W_TEST");
    }
}

/// A network host that answers each URL from a table of redirects and
/// records each request that it gets.
#[derive(Default)]
struct RedirectHost {
    requests: Arc<std::sync::Mutex<Vec<(String, u32)>>>,
}

impl Host for RedirectHost {
    fn supports_single_hop_fetch(&self) -> bool {
        true
    }

    fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
        self.requests
            .lock()
            .unwrap()
            .push((request.url.to_owned(), request.max_redirects));
        let redirect = |target: &str| FetchResponse {
            status: 302,
            body: Vec::new(),
            content_type: None,
            final_url: request.url.into(),
            location: Some(target.into()),
        };
        Ok(match request.url {
            "https://allowed.test/start" => redirect("https://allowed.test/next"),
            "https://allowed.test/next" => redirect("https://evil.test/secret"),
            "https://allowed.test/good" => redirect("/done"),
            "https://allowed.test/done" => FetchResponse {
                status: 200,
                body: b"ok".to_vec(),
                content_type: Some("text/plain".into()),
                final_url: request.url.into(),
                location: None,
            },
            _ => FetchResponse {
                status: 200,
                body: b"secret".to_vec(),
                content_type: None,
                final_url: request.url.into(),
                location: None,
            },
        })
    }
}

fn policy_over_cache(
    requests: &Arc<std::sync::Mutex<Vec<(String, u32)>>>,
) -> weavon_core::PolicyHost<CachedHost<RedirectHost>> {
    let inner = RedirectHost {
        requests: Arc::clone(requests),
    };
    weavon_core::PolicyHost::new(
        CachedHost::new(inner, BatchCache::new()),
        weavon_core::CapabilityPolicy::deny_all().allow_network_host("allowed.test"),
    )
}

// Without `CachedHost::fetch`, the default `fetch` calls `fetch_url`, and the
// inner host follows each redirect without a check of the policy.
#[test]
fn a_policy_host_over_the_cache_checks_each_redirect() {
    let requests = Arc::default();
    let mut host = policy_over_cache(&requests);
    let error = host
        .fetch(&FetchRequest::new("https://allowed.test/start", &[]))
        .unwrap_err();
    assert!(
        matches!(&error, Error::Http { url, .. } if url == "https://evil.test/secret"),
        "{error:?}"
    );
    assert_eq!(
        *requests.lock().unwrap(),
        [
            ("https://allowed.test/start".to_owned(), 0),
            ("https://allowed.test/next".to_owned(), 0),
        ]
    );
}

#[test]
fn a_policy_host_over_the_cache_follows_permitted_redirects() {
    let requests = Arc::default();
    let mut host = policy_over_cache(&requests);
    let response = host
        .fetch(&FetchRequest::new("https://allowed.test/good", &[]))
        .unwrap();
    assert_eq!(response.body, b"ok");
    assert_eq!(response.final_url, "https://allowed.test/done");
    assert_eq!(requests.lock().unwrap().len(), 2);
}

#[test]
fn the_cache_gives_each_fetch_to_the_inner_host() {
    let requests = Arc::default();
    let inner = RedirectHost {
        requests: Arc::clone(&requests),
    };
    let mut host = CachedHost::new(inner, BatchCache::new());
    let request = FetchRequest::new("https://allowed.test/start", &[]).no_redirects();
    let response = host.fetch(&request).unwrap();
    assert!(response.is_redirect());
    assert_eq!(
        response.location.as_deref(),
        Some("https://allowed.test/next")
    );
    assert_eq!(
        *requests.lock().unwrap(),
        [("https://allowed.test/start".to_owned(), 0)]
    );
}

#[test]
fn template_source_and_digest_caches_avoid_recompilation_across_threads() {
    let cache = BatchCache::new();
    let source = "<html><title>$title$</title><body>$body$</body></html>";
    let results: Vec<Arc<Template>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let cache = Arc::clone(&cache);
                scope.spawn(move || {
                    let mut none =
                        |_: &str| -> Result<String> { Err(Error::Template("none".into())) };
                    let mut tpl = cache
                        .get_or_compile_template_source("book.html", source, 64, &mut none)
                        .unwrap();
                    for _ in 0..4 {
                        tpl = cache
                            .get_or_compile_template_source("book.html", source, 64, &mut none)
                            .unwrap();
                    }
                    tpl
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let first = &results[0];
    for tpl in &results {
        assert_eq!(tpl.source(), source);
    }
    let again = cache
        .get_or_compile_template_source("book.html", source, 64, &mut |_| {
            Err(Error::Template("none".into()))
        })
        .unwrap();
    assert!(results.iter().any(|tpl| Arc::ptr_eq(tpl, &again)));
    let stats = cache.stats();
    assert!(stats.hits >= 25, "{stats:?}");
    assert_eq!(stats.entries, 1);

    // Changing source produces a distinct digest and recompiles.
    let updated = cache
        .get_or_compile_template_source("book.html", "<main>$body$</main>", 64, &mut |_| {
            Err(Error::Template("none".into()))
        })
        .unwrap();
    assert!(!Arc::ptr_eq(first, &updated));
    assert_eq!(updated.source(), "<main>$body$</main>");

    // Digest-keyed cache skips partial loader completely on hits.
    let mut partial_loads = 0usize;
    let first_with_partial = cache
        .get_or_compile_template_by_digest(
            "shell.html",
            "digest-v1",
            "<style>$css()$</style>$body$",
            64,
            &mut |_| {
                partial_loads += 1;
                Ok("body{}".to_owned())
            },
        )
        .unwrap();
    let second_with_partial = cache
        .get_or_compile_template_by_digest(
            "shell.html",
            "digest-v1",
            "<style>$css()$</style>$body$",
            64,
            &mut |_| {
                partial_loads += 1;
                Ok("body{}".to_owned())
            },
        )
        .unwrap();
    assert!(Arc::ptr_eq(&first_with_partial, &second_with_partial));
    assert_eq!(partial_loads, 1);
}

#[cfg(feature = "citeproc")]
#[test]
fn csl_style_and_bibliography_parse_once() {
    let dir = TempDir::new("csl-bib");
    let bib = dir.file(
        "refs.bib",
        "@article{k1, author={A. Smith}, title={T}, year={2025}}\n",
    );
    let csl = dir.file(
        "mini.csl",
        r#"<style xmlns="http://purl.org/net/xbiblio/csl" class="in-text" version="1.0">
<info><title>Mini</title><id>http://example.org/mini</id></info>
<citation><layout><text variable="title"/></layout></citation>
<bibliography><layout><text variable="title"/></layout></bibliography>
</style>"#,
    );
    let cache = BatchCache::new();
    let mut ctx = weavon_core::Context::pure();
    let format = weavon_citeproc::filter::BibFormat::BibLaTeX;
    let b1 = cache
        .get_or_parse_references(&bib, format, &mut ctx)
        .unwrap();
    let b2 = cache
        .get_or_parse_references(&bib, format, &mut ctx)
        .unwrap();
    assert!(Arc::ptr_eq(&b1, &b2));
    assert_eq!(b1.len(), 1);

    let mut style = || {
        cache
            .get_or_parse_with_context(&csl, &mut ctx, |bytes, ctx| {
                weavon_citeproc::parse_style(ctx, std::str::from_utf8(bytes).unwrap())
            })
            .unwrap()
    };
    let s1 = style();
    let s2 = style();
    assert!(Arc::ptr_eq(&s1, &s2));
}

#[cfg(feature = "citeproc")]
#[test]
fn bibliography_cache_keys_separate_formats_and_settings() {
    let dir = TempDir::new("bib-key");
    let bib = dir.file(
        "refs.bib",
        "@article{k1, author={A. Smith}, title={T}, date={2025-04}}\n",
    );
    let cache = BatchCache::new();
    let mut ctx = weavon_core::Context::pure();
    let bibtex = cache
        .get_or_parse_references(&bib, weavon_citeproc::filter::BibFormat::BibTeX, &mut ctx)
        .unwrap();
    let biblatex = cache
        .get_or_parse_references(&bib, weavon_citeproc::filter::BibFormat::BibLaTeX, &mut ctx)
        .unwrap();
    assert!(
        !Arc::ptr_eq(&bibtex, &biblatex),
        "BibTeX and BibLaTeX parses of the same file must use separate cache keys"
    );
    let biblatex_again = cache
        .get_or_parse_references(&bib, weavon_citeproc::filter::BibFormat::BibLaTeX, &mut ctx)
        .unwrap();
    assert!(Arc::ptr_eq(&biblatex, &biblatex_again));

    // Changing parser depth setting creates a separate entry.
    ctx.limits.max_nesting_depth += 1;
    let biblatex_other_depth = cache
        .get_or_parse_references(&bib, weavon_citeproc::filter::BibFormat::BibLaTeX, &mut ctx)
        .unwrap();
    assert!(!Arc::ptr_eq(&biblatex, &biblatex_other_depth));
}

#[test]
fn template_gate_map_is_empty_after_concurrent_callers_leave_together() {
    use std::sync::Barrier;

    let cache = BatchCache::new();
    let threads = 8usize;
    let barrier = Barrier::new(threads);
    let key = CacheKey::Template(TemplateDigestKey {
        name: "gate.html".to_owned(),
        digest: "digest-gate".to_owned(),
        max_depth: 64,
    });
    for round in 0..2000 {
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    barrier.wait();
                    cache.with_template_gate(key.clone(), || ());
                });
            }
        });
        assert!(
            lock(&cache.template_gates).is_empty(),
            "round {round} left a gate in the map after all callers finished"
        );
    }
}

#[test]
fn concurrent_template_misses_single_flight_compile_once() {
    use std::sync::Barrier;
    use std::sync::atomic::AtomicUsize;

    let cache = BatchCache::new();
    let threads = 8usize;
    let barrier = Arc::new(Barrier::new(threads));
    let compiles = Arc::new(AtomicUsize::new(0));

    let results: Vec<Arc<Template>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let cache = Arc::clone(&cache);
                let barrier = Arc::clone(&barrier);
                let compiles = Arc::clone(&compiles);
                scope.spawn(move || {
                    barrier.wait();
                    cache
                        .get_or_compile_template_by_digest(
                            "single-flight.html",
                            "digest-sf",
                            "<style>$p()$</style>$body$",
                            64,
                            &mut |_| {
                                compiles.fetch_add(1, Ordering::SeqCst);
                                std::thread::sleep(Duration::from_millis(20));
                                Ok("body{}".to_owned())
                            },
                        )
                        .unwrap()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    assert_eq!(compiles.load(Ordering::SeqCst), 1);
    let stats = cache.stats();
    assert_eq!(stats.misses, 1);
    assert_eq!(stats.hits, (threads - 1) as u64);
    for tpl in &results[1..] {
        assert!(Arc::ptr_eq(&results[0], tpl));
    }
    assert!(
        lock(&cache.template_gates).is_empty(),
        "single-flight gate map must clean up after all callers finish"
    );

    // File-backed templates also single-flight and key on max_depth.
    let dir = TempDir::new("sf-file");
    let path = dir.file("t.html", "<p>$body$</p>");
    let file_cache = BatchCache::new();
    let barrier2 = Arc::new(Barrier::new(threads));
    let file_results: Vec<Arc<Template>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let cache = Arc::clone(&file_cache);
                let barrier = Arc::clone(&barrier2);
                let path = path.clone();
                scope.spawn(move || {
                    barrier.wait();
                    cache
                        .get_or_compile_template(&path, 64, &mut |_| {
                            Err(Error::Template("none".into()))
                        })
                        .unwrap()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for tpl in &file_results[1..] {
        assert!(Arc::ptr_eq(&file_results[0], tpl));
    }
    assert_eq!(file_cache.stats().hits, (threads - 1) as u64);
    let diff_depth = file_cache
        .get_or_compile_template(&path, 32, &mut |_| Err(Error::Template("none".into())))
        .unwrap();
    assert!(!Arc::ptr_eq(&file_results[0], &diff_depth));
}

#[test]
fn cached_host_forwards_run_process_until_and_read_regular_file() {
    struct ProbeHost {
        saw_deadline: bool,
        saw_cancel: bool,
        saw_regular_read: bool,
    }
    impl Host for ProbeHost {
        fn is_sandboxed(&self) -> bool {
            true
        }
        fn read_regular_file(
            &mut self,
            _path: &str,
            _max_bytes: Option<usize>,
        ) -> io::Result<Vec<u8>> {
            self.saw_regular_read = true;
            Ok(b"regular".to_vec())
        }
        fn run_process_until(
            &mut self,
            _request: &ProcessRequest<'_>,
            deadline: Option<std::time::Instant>,
            cancel: Option<&weavon_core::CancelToken>,
        ) -> io::Result<ProcessOutput> {
            self.saw_deadline = deadline.is_some();
            self.saw_cancel = cancel.is_some();
            Ok(ProcessOutput {
                exit_code: 0,
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        }
    }
    let mut host = CachedHost::new(
        ProbeHost {
            saw_deadline: false,
            saw_cancel: false,
            saw_regular_read: false,
        },
        BatchCache::new(),
    );
    assert_eq!(
        host.read_regular_file("a.txt", Some(16)).unwrap(),
        b"regular"
    );
    assert!(host.inner.saw_regular_read);
    let cancel = weavon_core::CancelToken::new();
    let request = ProcessRequest {
        program: "true",
        arguments: &[],
        input: b"",
        working_directory: None,
        environment: &[],
        max_stdout_bytes: None,
        max_stderr_bytes: None,
    };
    host.run_process_until(&request, Some(std::time::Instant::now()), Some(&cancel))
        .unwrap();
    assert!(host.inner.saw_deadline);
    assert!(host.inner.saw_cancel);
}

#[test]
fn cached_host_read_regular_file_bounds_underlying_reads() {
    struct CountingZeroReader {
        bytes_read: usize,
    }
    impl io::Read for CountingZeroReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            buf.fill(b'x');
            self.bytes_read += buf.len();
            Ok(buf.len())
        }
    }
    let mut reader = CountingZeroReader { bytes_read: 0 };
    let err = read_bounded(&mut reader, Path::new("growing.txt"), Some(16)).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::FileTooLarge);
    assert_eq!(
        reader.bytes_read, 17,
        "bounded read must stop after limit + 1 bytes"
    );

    let dir = TempDir::new("bounded-regular");
    let path = dir.file("data.txt", "0123456789");
    let path_str = path.as_str();
    let cache = BatchCache::new();
    let mut host = CachedHost::new(weavon_core::NativeHost, Arc::clone(&cache));
    assert_eq!(
        host.read_regular_file(path_str, Some(10)).unwrap(),
        b"0123456789"
    );
    assert_eq!(
        host.read_regular_file(path_str, Some(10)).unwrap(),
        b"0123456789"
    );
    assert_eq!(
        host.read_regular_file(path_str, Some(9))
            .unwrap_err()
            .kind(),
        io::ErrorKind::FileTooLarge
    );
    assert_eq!(
        host.read_file_limited(path_str, 9).unwrap_err().kind(),
        io::ErrorKind::FileTooLarge
    );
}

#[test]
fn cached_host_passes_on_the_bytes_of_a_standard_stream() {
    struct StreamProbe(Vec<(StandardStream, Vec<u8>)>);
    impl Host for StreamProbe {
        fn write_standard_stream(&mut self, stream: StandardStream, bytes: &[u8]) {
            self.0.push((stream, bytes.to_vec()));
        }
    }
    let mut host = CachedHost::new(StreamProbe(Vec::new()), BatchCache::new());
    host.write_standard_stream(StandardStream::Output, b"out");
    host.write_standard_stream(StandardStream::Error, b"err");
    assert_eq!(
        host.inner.0,
        [
            (StandardStream::Output, b"out".to_vec()),
            (StandardStream::Error, b"err".to_vec()),
        ]
    );
}
