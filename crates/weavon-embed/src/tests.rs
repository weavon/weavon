use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use flate2::{Compression, write::GzEncoder};
use weavon_core::{Context, Error, Host, LogMessage, MediaItem, PureHost, Result, Text};

use crate::embed_resources;

const PNG: &str = "data:image/png;base64,eA==";

fn files(entries: &[(&str, &[u8])]) -> Context {
    Context::new(Box::new(PureHost {
        files: entries
            .iter()
            .map(|(path, data)| ((*path).into(), data.to_vec()))
            .collect(),
        ..PureHost::default()
    }))
}

#[test]
fn embedding_stops_at_an_expired_deadline() {
    let mut context = files(&[("p.png", b"x")]);
    context.set_deadline(Some(std::time::Instant::now()));
    assert!(matches!(
        embed_resources("<img src='p.png'>", &mut context),
        Err(Error::Timeout)
    ));
}

#[test]
fn renders_entities_raw_text_and_empty_tags() -> Result<()> {
    let mut ctx = Context::pure();
    let cases = [
        (
            "<?xml version='1.0'?><p alt='' title='&copy=2'>&nbsp;&apos;<![CDATA[<b>]]></p>\n",
            "<?xml version=\"1.0\" ?><p alt title=\"©=2\">\u{a0}&#39;&lt;b&gt;</p>\n",
        ),
        (
            "<IMG></IMG><path id='x'/><use href='#x'/><div/><meta></META>\n",
            "<IMG /><path id=\"x\" /><use href=\"#x\" /><div></div><meta></META>\n",
        ),
        (
            "<SCRIPT>if (a < b && b > c) {}</SCRIPT><style>f</STYLE>&amp;</style>&amp;\n",
            "<SCRIPT>if (a < b && b > c) {}</SCRIPT><style>f</STYLE>&</style>&amp;\n",
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(embed_resources(input, &mut ctx)?, expected);
    }
    assert!(ctx.log().is_empty());
    Ok(())
}

#[test]
fn rewrites_only_selected_tag_attributes() -> Result<()> {
    let mut ctx = files(&[("p.png", b"x")]);
    let attrs = "src poster data-src data-background-image srcset data-srcset data href xlink:href style background data-background-video data-background-iframe SRC";
    for tag in [
        "img", "IMG", "LINK", "SCRIPT", "object", "a", "image", "link", "script",
    ] {
        let mut input = format!("<{tag}");
        let mut expected = format!("<{tag}");
        let mut expected_attrs = Vec::new();
        for name in attrs.split_whitespace() {
            input.push_str(&format!(" {name}='p.png'"));
            let fetched = match tag {
                "link" => name == "href",
                "script" => name == "src",
                _ => matches!(
                    name,
                    "src" | "poster" | "data-src" | "data-background-image"
                ),
            };
            let value = if fetched { PNG } else { "p.png" };
            let attr = format!(" {name}=\"{value}\"");
            if (tag, name) == ("link", "href") {
                expected_attrs.insert(0, attr);
            } else {
                expected_attrs.push(attr);
            }
        }
        input.push('>');
        expected.push_str(&expected_attrs.concat());
        expected.push('>');
        assert_eq!(embed_resources(&input, &mut ctx)?, expected);
    }
    let input = "<!--<img src=p.png>--><noscript><img src=p.png></noscript>";
    let expected = format!("<!--<img src=p.png>--><noscript><img src=\"{PNG}\"></noscript>");
    assert_eq!(embed_resources(input, &mut ctx)?, expected);
    let input = "<link src=\"p.png\"><script poster=\"p.png\"></script>";
    assert_eq!(embed_resources(input, &mut ctx)?, input);
    Ok(())
}

#[test]
fn inlines_stylesheets_or_keeps_link_attributes() -> Result<()> {
    let mut ctx = files(&[
        ("theme.css", b"a{}"),
        ("weird.css", b"'</STYLE>'"),
        ("raw.unknown", b"a{}"),
        ("icon.png", b"x"),
    ]);
    let cases = [
        (
            "<link id=i rel=icon href=theme.css></link>",
            "<style type=\"text/css\">a{}</style>".into(),
        ),
        (
            "<link id=i media='' href=theme.css />",
            "<style type=\"text/css\">a{}</style>".into(),
        ),
        (
            "<link rel=stylesheet href=raw.unknown>",
            "<style type=\"text/css\">a{}</style>".into(),
        ),
        (
            "<link id=i media=print href=theme.css />",
            "<link href=\"data:text/css;charset=utf-8,a%7B%7D\" id=\"i\" media=\"print\" />".into(),
        ),
        (
            "<link href=weird.css>",
            "<link href=\"data:text/css;charset=utf-8,%27%3C%2FSTYLE%3E%27\">".into(),
        ),
        (
            "<link rel=STYLESHEET href=icon.png />",
            format!("<link href=\"{PNG}\" rel=\"STYLESHEET\" />"),
        ),
        (
            "<link id=i href=data:,a href=data:,b>",
            "<link href=\"data:,a\" id=\"i\">".into(),
        ),
        (
            "<link id=i href='#part'>",
            "<link id=\"i\" href=\"#part\">".into(),
        ),
        (
            "<link id=i href=missing.css>",
            "<link id=\"i\" href=\"missing.css\">".into(),
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(embed_resources(input, &mut ctx)?, expected);
    }
    Ok(())
}

#[test]
fn inlines_scripts_only_when_the_close_tag_is_next_and_safe() -> Result<()> {
    let mut ctx = files(&[
        ("plain.js", b"\xef\xbb\xbfvar x=1;\r\n"),
        ("unsafe.js", b"'</ScRiPtfoo>'"),
        ("script.x", b"a"),
    ]);
    let cases = [
        (
            "<script async id=a src=plain.js type=x></script>",
            "<script type=\"x\">var x=1;\n</script>",
        ),
        (
            "<script src=plain.js type='' />",
            "<script type>var x=1;\n</script>",
        ),
        (
            "<script src=unsafe.js></script>",
            "<script src=\"data:text/javascript;charset=utf-8,%27%3C%2FScRiPtfoo%3E%27\"></script>",
        ),
        (
            "<script defer src=plain.js>x</script>",
            "<script src=\"data:text/javascript;charset=utf-8,var%20x%3D1%3B%0A\" defer>x</script>",
        ),
        (
            "<script src=script.x type=text/ecmascript></script>",
            "<script src=\"data:text/ecmascript;charset=utf-8,a\" type=\"text/ecmascript\"></script>",
        ),
        (
            "<script id=a src=data:,a></script>",
            "<script src=\"data:,a\" id=\"a\"></script>",
        ),
        (
            "<SCRIPT id=a src=plain.js></SCRIPT>",
            "<SCRIPT id=\"a\" src=\"data:text/javascript;charset=utf-8,var%20x%3D1%3B%0A\"></SCRIPT>",
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(embed_resources(input, &mut ctx)?, expected);
    }
    Ok(())
}

#[test]
fn encodes_text_and_binary_data_uris() -> Result<()> {
    let mut ctx = files(&[
        ("t.txt", "\u{feff}é\r\n~-_.!*()'\u{feff} ".as_bytes()),
        ("t.x", b"x"),
        ("p%41.png", b"x"),
    ]);
    let input = "<img src='t.txt?x#f'><img type='text/plain; foo=bar' src=t.x><img type=TEXT/PLAIN src=t.x><img type='' src=t.x><img src='p%2541.png?x#f'><img src='DATA:,hi'><img src='DATA:text/plain;base64,YQ'><img src='DATA:text/plain;charset=x,hi%21'>";
    let expected = format!(
        concat!(
            "<img src=\"data:text/plain;charset=utf-8,%C3%A9%0A~-_.%21%2A%28%29%27%EF%BB%BF%20\">",
            "<img type=\"text/plain; foo=bar\" src=\"data:text/plain; foo=bar,x\">",
            "<img type=\"TEXT/PLAIN\" src=\"data:TEXT/PLAIN;base64,eA==\">",
            "<img type src=\"data:application/octet-stream;base64,eA==\">",
            "<img src=\"{}\"><img src=\"data:;base64,aGk=\">",
            "<img src=\"data:text/plain;charset=utf-8,a\"><img src=\"data:text/plain;charset=x,hi%21\">",
        ),
        PNG
    );
    assert_eq!(embed_resources(input, &mut ctx)?, expected);
    Ok(())
}

#[test]
fn processes_css_bytes_and_resolves_nested_imports() -> Result<()> {
    let mut ctx = files(&[
        ("assets/c/a.css", b"/* drop */a{ content:\"/*x*/q   w\"; }\r\n\t@import'../b.css';\n@import url('../b.css') print;\n/* open\n"),
        ("assets/c/../b.css", b".b{src:myurl( '../p.png' )}\n"),
        ("assets/c/../../p.png", b"x"),
        ("p.png", b"x"),
    ]);
    ctx.state.resource_path = vec!["missing".into(), "assets".into(), ".".into()];
    let html = "<link href=c/a.css><style>\t \nurl( \" missing \" ) url( #frag ) url( 'data:,x' ) Url(p.png) url(p.png) url(no-end\u{c}\u{b}</style><STYLE>url(p.png)</STYLE>";
    let expected = format!(
        concat!(
            "<style type=\"text/css\">a{{ content:\"q w\"; }}.b{{src:myurl({})}}\n\n",
            "@import url(data:text/css;charset=utf-8,.b%7Bsrc%3Amyurl%28data%3Aimage%2Fpng%3Bbase64%2CeA%3D%3D%29%7D%0A) print;\n",
            "/* open\n</style><style>\turl(\"missing\") url(#frag) url('data:,x') Url(p.png) url({}) url(no-end\u{c}\u{b}</style>",
            "<STYLE>url(p.png)</STYLE>",
        ),
        PNG, PNG
    );
    assert_eq!(embed_resources(html, &mut ctx)?, expected);
    Ok(())
}

#[test]
fn css_references_to_stylesheets_expand_and_stop_at_cycles() -> Result<()> {
    let mut ctx = files(&[
        ("a.css", b"a{}\r\n\t b{src:url(a.css)}"),
        ("./a.css", b"a{}\r\n\t b{src:url(a.css)}"),
    ]);
    assert_eq!(
        embed_resources("<img src=a.css>", &mut ctx)?,
        "<img src=\"data:text/css;charset=utf-8,a%7B%7Db%7Bsrc%3Aurl%28a.css%29%7D\">"
    );
    assert!(
        matches!(ctx.log().last(), Some(LogMessage::CouldNotFetchResource(url, detail))
        if url == "./a.css" && detail == "the CSS resources form a cycle")
    );
    Ok(())
}

#[test]
fn keeps_import_rules_when_a_cycle_or_depth_limit_stops_expansion() -> Result<()> {
    let mut ctx = files(&[
        ("c/self.css", b"@import './self.css';"),
        ("c/./self.css", b"@import './self.css';"),
        ("c/one.css", b"@import 'two.css';"),
        ("c/two.css", b"@import 'one.css';"),
    ]);
    assert_eq!(
        embed_resources("<link href=c/self.css><link href=c/one.css>", &mut ctx)?,
        "<style type=\"text/css\">@import './self.css';</style><style type=\"text/css\">@import 'one.css';</style>"
    );
    assert_eq!(ctx.log().iter().filter(|message| matches!(message,
        LogMessage::CouldNotFetchResource(_, detail) if detail == "the @import rules form a cycle"
    )).count(), 2);
    ctx.limits.max_nesting_depth = 0;
    assert_eq!(
        embed_resources("<link href=c/one.css>", &mut ctx)?,
        "<style type=\"text/css\">@import 'two.css';</style>"
    );
    assert!(
        matches!(ctx.log().last(), Some(LogMessage::CouldNotFetchResource(url, detail))
        if url == "c/two.css" && detail == "too many nested @import rules")
    );
    Ok(())
}

#[test]
fn stops_after_a_bounded_number_of_css_expansions() {
    let mut ctx = Context::pure();
    for level in 0..40 {
        let next = level + 1;
        ctx.media.insert(
            format!("c{level}.css"),
            MediaItem {
                mime_type: "text/css".into(),
                contents: format!("@import 'c{next}.css';@import 'c{next}.css';").into_bytes(),
            },
        );
    }
    ctx.media.insert(
        "c40.css",
        MediaItem {
            mime_type: "text/css".into(),
            contents: b"/* empty */".to_vec(),
        },
    );
    assert_eq!(
        embed_resources("<style>@import 'c0.css';</style>", &mut ctx),
        Err(Error::App(
            "The embedded resources exceed the size limit.".into()
        ))
    );
}

#[test]
fn preserves_unterminated_css_without_rescanning_its_suffix() -> Result<()> {
    let css = format!("{}{}", "/*x".repeat(50_000), "@import url(".repeat(50_000));
    let html = format!("<style>{css}</style>");
    assert_eq!(embed_resources(&html, &mut Context::pure())?, html);
    Ok(())
}

#[test]
fn caches_successes_and_failures_by_url_and_hint() -> Result<()> {
    let mut ctx = files(&[("p.png", b"x")]);
    embed_resources(
        "<img src=p.png poster=p.png><style>url(p.png) url(nope)</style><img src=nope type=''><link href=nope type=x><script src=nope type=x></script>",
        &mut ctx,
    )?;
    assert_eq!(
        ctx.log(),
        [
            LogMessage::LoadedResource("p.png".into(), "p.png".into()),
            LogMessage::CouldNotFetchResource("nope".into(), "".into()),
            LogMessage::CouldNotFetchResource("nope".into(), "".into()),
        ]
    );
    Ok(())
}

struct Sandbox;

impl Host for Sandbox {
    fn is_sandboxed(&self) -> bool {
        true
    }
}

#[test]
fn sandbox_allows_the_media_bag_and_data_uris() -> Result<()> {
    let mut ctx = Context::new(Box::new(Sandbox));
    ctx.media.insert(
        "css/bag.css",
        MediaItem {
            mime_type: "text/css".into(),
            contents: b"a{src:url(../p.png)}".to_vec(),
        },
    );
    ctx.media.insert(
        "p.png",
        MediaItem {
            mime_type: "image/png".into(),
            contents: b"x".to_vec(),
        },
    );
    let html = "<link href='css/./bag.css?q#f'><img src='sub/../p.png?q#f'><img src='DATA:,hi'><img src='data:,x'><img src='#f'><img src='http://host/a'><img src='ftp://host/a'><img src='file:///missing'><img src='file:missing'>";
    let expected = format!(
        "<style type=\"text/css\">a{{src:url({PNG})}}</style><img src=\"{PNG}\"><img src=\"data:;base64,aGk=\"><img src=\"data:,x\"><img src=\"#f\"><img src=\"http://host/a\"><img src=\"ftp://host/a\"><img src=\"file:///missing\"><img src=\"file:missing\">"
    );
    assert_eq!(embed_resources(html, &mut ctx)?, expected);
    assert_eq!(
        ctx.log(),
        ["http://host/a", "ftp://host/a", "/missing", "missing"]
            .map(|path| LogMessage::CouldNotFetchResource(path.into(), "".into()))
    );
    Ok(())
}

#[test]
fn invalid_utf8_and_unreadable_file_urls_are_fatal() {
    let mut ctx = files(&[
        ("bad.txt", b"abc\xe9"),
        ("bad.bin", b"\xe9"),
        ("bad.js", b"\xe9"),
    ]);
    let invalid =
        Error::Io("Cannot decode byte '\\xe9': Data.Text.Encoding: Invalid UTF-8 stream".into());
    for html in [
        "<img src=bad.txt>",
        "<link rel=stylesheet href=bad.bin>",
        "<script src=bad.js></script>",
    ] {
        assert_eq!(embed_resources(html, &mut ctx), Err(invalid.clone()));
    }
    assert_eq!(
        embed_resources(
            "<img src='file://localhost/path with space.png?x#f'>",
            &mut ctx
        ),
        Err(Error::Io(
            "/path with space.png: withBinaryFile: does not exist (No such file or directory)"
                .into()
        ))
    );
}

#[test]
fn local_query_prefers_exact_filename_and_falls_back_to_stripped_path() -> Result<()> {
    let mut both = files(&[("a.png", b"base"), ("a.png?q#f", b"exact")]);
    let out = embed_resources("<img src='a.png?q#f'>", &mut both)?;
    assert!(out.contains("ZXhhY3Q="), "{out}");

    let mut only_base = files(&[("a.png", b"base")]);
    let out = embed_resources("<img src='a.png?q#f'>", &mut only_base)?;
    assert!(out.contains("data:image/png;base64,YmFzZQ=="), "{out}");

    let mut neither = files(&[]);
    let out = embed_resources("<img src='a.png?q#f'>", &mut neither)?;
    assert_eq!(out, "<img src=\"a.png?q#f\">");
    assert_eq!(
        neither.log(),
        [LogMessage::CouldNotFetchResource("a.png".into(), "".into())]
    );
    Ok(())
}

#[test]
fn native_file_uri_rejects_non_local_authority_and_malformed_escapes() -> Result<()> {
    let mut ctx = files(&[("/w/a b.png", b"x"), ("/w/%ZZ.png", b"y")]);
    ctx.set_compat_mode(weavon_core::CompatMode::Native);
    let out = embed_resources(
        "<img src='file://server.example/w/a%20b.png'><img src='file:///w/%ZZ.png'><img src='file://LOCALHOST/w/a%20b.png'>",
        &mut ctx,
    )?;
    assert_eq!(
        out,
        format!(
            "<img src=\"file://server.example/w/a%20b.png\"><img src=\"file:///w/%ZZ.png\"><img src=\"{PNG}\">"
        )
    );
    Ok(())
}

fn gzip(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes)?;
    encoder.finish()
}

#[test]
fn limits_individual_resources_and_the_total_embedded_size()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let bomb = gzip(&[b'x'; 10_000])?;
    let compressed = gzip(b"x")?;
    let mut ctx = files(&[
        ("big.png", b"123456789"),
        ("bomb.png.gz", &bomb),
        ("p.png.gz", &compressed),
    ]);
    ctx.limits.max_resource_size = 8;
    ctx.media.insert(
        "bag.png.gz",
        MediaItem {
            mime_type: "image/PNG".into(),
            contents: compressed,
        },
    );
    assert_eq!(
        embed_resources(
            "<img src=big.png><img src=bomb.png.gz><img src=p.png.gz><img src=bag.png.gz>",
            &mut ctx
        )?,
        format!(
            "<img src=\"big.png\"><img src=\"bomb.png.gz\"><img src=\"{PNG}\"><img src=\"data:image/PNG;base64,eA==\">"
        ),
    );
    assert_eq!(ctx.log().iter().filter(|message| matches!(message,
        LogMessage::CouldNotFetchResource(_, detail) if detail == "the resource exceeds the size limit"
    )).count(), 2);
    ctx.limits.max_embedded_size = PNG.len() as u64;
    assert_eq!(
        embed_resources("<img src=p.png.gz>", &mut ctx)?,
        format!("<img src=\"{PNG}\">")
    );
    let error = Err(Error::App(
        "The embedded resources exceed the size limit.".into(),
    ));
    assert_eq!(
        embed_resources("<img src=p.png.gz poster=p.png.gz>", &mut ctx),
        error
    );
    assert_eq!(
        embed_resources("<style>url(p.png.gz) url(p.png.gz)</style>", &mut ctx),
        error
    );
    Ok(())
}

#[test]
fn bounds_decoded_cache_bytes_even_when_svg_is_not_embedded()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let compressed = gzip(&[b'x'; 256])?;
    let mut ctx = files(&[("a.svgz", &compressed), ("b.svgz", &compressed)]);
    ctx.limits.max_embedded_size = 300;
    let image = "<img class='inline-svg' src=a.svgz>";
    assert_eq!(
        embed_resources(&image.repeat(2), &mut ctx)?,
        "<img class=\"inline-svg\">".repeat(2)
    );
    assert_eq!(
        embed_resources(
            &format!("{image}<img class='inline-svg' src=b.svgz>"),
            &mut ctx
        ),
        Err(Error::App(
            "The embedded resources exceed the size limit.".into()
        ))
    );
    Ok(())
}

type Requests = Arc<Mutex<Vec<(Text, Vec<(Text, Text)>)>>>;

struct MockHttp {
    requests: Requests,
    compressed: Vec<u8>,
}

impl Host for MockHttp {
    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(Text, Text)],
    ) -> Result<(Vec<u8>, Option<Text>)> {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((url.into(), headers.to_vec()));
        let (bytes, mime) = match url {
            "https://example.test/a/b/redirect.css" => (
                b"a{src:url(../../rel?q=1#f)}".to_vec(),
                Some("text/css; charset=utf-8"),
            ),
            "https://example.test/rel?q=1" => (b"x".to_vec(), Some("image/PNG")),
            "https://example.test/no-type.png" => (b"hi".to_vec(), None),
            "https://example.test/zip.svgz" => (self.compressed.clone(), None),
            _ => {
                return Err(Error::Http {
                    url: url.into(),
                    message: "Mock request failed.".into(),
                });
            }
        };
        Ok((bytes, mime.map(weavon_ast::Text::new)))
    }
}

#[test]
fn http_preserves_response_mime_and_resolves_css_from_the_request_url()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let requests = Requests::default();
    let mut ctx = Context::new(Box::new(MockHttp {
        requests: requests.clone(),
        compressed: gzip(b"<svg/>")?,
    }));
    ctx.state.source_url = Some("https://example.test/input.md".into());
    ctx.state.request_headers = vec![("X-Test".into(), "value".into())];
    let html = "<link href='https://example.test/a/b/redirect.css#f'><img src='//example.test/no-type.png'><img src='https://example.test/no-type.png' type='text/plain'><img src='https://example.test/zip.svgz'>";
    let expected = concat!(
        "<style type=\"text/css\">a{src:url(data:image/PNG;base64,eA==)}</style>",
        "<img src=\"data:application/octet-stream;base64,aGk=\">",
        "<img src=\"data:text/plain;charset=utf-8,hi\" type=\"text/plain\">",
        "<img src=\"data:application/octet-stream;base64,PHN2Zy8+\">",
    );
    assert_eq!(embed_resources(html, &mut ctx)?, expected);
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(
        requests
            .iter()
            .map(|(url, _)| url.as_str())
            .collect::<Vec<_>>(),
        [
            "https://example.test/a/b/redirect.css",
            "https://example.test/rel?q=1",
            "https://example.test/no-type.png",
            "https://example.test/no-type.png",
            "https://example.test/zip.svgz",
        ]
    );
    for (_, headers) in requests.iter() {
        assert_eq!(
            headers,
            &[
                ("X-Test".into(), "value".into()),
                ("User-Agent".into(), "pandoc/3.15".into())
            ]
        );
    }
    assert!(
        ctx.log()
            .iter()
            .all(|message| matches!(message, LogMessage::Fetching(_)))
    );
    Ok(())
}

#[test]
fn duplicate_inline_svg_points_to_the_last_generated_id() -> Result<()> {
    let resource = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" version="1.1" viewBox="-.5 0 40 25"><path /></svg>"#;
    let mut ctx = files(&[("art.svg", resource), ("copy.svg", resource)]);
    let digest = weavon_archive::media::sha1_hex(resource);
    let id = format!("svg_{}", &digest[..20]);
    let input = r#"<img src="art.svg" class="inline-svg" alt="Art"><img src="copy.svg" class="inline-svg" alt="Art">"#;
    assert_eq!(
        embed_resources(input, &mut ctx)?,
        format!(
            concat!(
                "<svg role=\"img\" aria-label=\"Art\" alt=\"Art\" viewBox=\"-.5 0 40 25\" width=\"40\" height=\"25\">",
                "<use href=\"#{0}\" width=\"100%\" height=\"100%\" /></svg>",
                "<svg id=\"{0}\" role=\"img\" aria-label=\"Art\" alt=\"Art\" viewBox=\"-.5 0 40 25\" width=\"40\" height=\"25\">",
                "<path /></svg>"
            ),
            id
        )
    );
    Ok(())
}

#[test]
fn duplicate_inline_svg_prefers_the_last_image_id() -> Result<()> {
    let mut ctx = files(&[("art.svg", br#"<svg width="40" height="25"><g /></svg>"#)]);
    let input = r#"<img id="first" src="art.svg" class="inline-svg" alt="A"><img id="last" src="art.svg" class="inline-svg" alt="B">"#;
    assert_eq!(
        embed_resources(input, &mut ctx)?,
        concat!(
            "<svg role=\"img\" aria-label=\"A\" alt=\"A\" width=\"40\" height=\"25\" viewBox=\"0 0 40 25\">",
            "<use href=\"#last\" width=\"100%\" height=\"100%\" /></svg>",
            "<svg id=\"last\" role=\"img\" aria-label=\"B\" alt=\"B\" width=\"40\" height=\"25\" viewBox=\"0 0 40 25\"><g></g></svg>"
        )
    );
    Ok(())
}

#[test]
fn inline_svg_prefixes_ids_fragment_links_and_paint_references() -> Result<()> {
    let mut ctx = files(&[("art.svg", br##"<svg width="50pt" height="25pt" viewBox="0 0 50 25"><defs><clipPath id="clip"><path /></clipPath></defs><use href="#clip" xlink:href="#clip" clip-path="url(#clip)" /></svg>"##)]);
    let input = r#"<img src="art.svg" class="inline-svg" id="art">"#;
    assert_eq!(
        embed_resources(input, &mut ctx)?,
        concat!(
            "<svg id=\"art\" role=\"img\" width=\"50pt\" height=\"25pt\" viewBox=\"0 0 50 25\">",
            "<defs><clipPath id=\"art_clip\"><path /></clipPath></defs>",
            "<use href=\"#art_clip\" xlink:href=\"#art_clip\" clip-path=\"url(#art_clip)\" /></svg>"
        )
    );
    Ok(())
}

#[test]
fn inline_svg_keeps_the_svg_class_and_merges_image_attributes() -> Result<()> {
    let mut ctx = files(&[(
        "art.svg",
        br#"<svg id="art" class="artwork" width="50pt" height="25pt" viewBox="0 0 50 25"></svg>"#,
    )]);
    let input =
        r#"<img class="extra inline-svg" src="art.svg" width="40" alt="A" aria-label="Label" />"#;
    assert_eq!(
        embed_resources(input, &mut ctx)?,
        concat!(
            "<svg id=\"art\" role=\"img\" width=\"40\" alt=\"A\" aria-label=\"Label\" height=\"25pt\"",
            " viewBox=\"0 0 50 25\" class=\"extra inline-svg artwork\"></svg>"
        )
    );
    Ok(())
}

#[test]
fn embeds_dat_and_shtml_with_oracle_mime_types() -> Result<()> {
    let mut ctx = files(&[("a.dat", b"hello"), ("a.shtml", b"hello world")]);
    assert_eq!(
        embed_resources(r#"<img src="a.dat"><img src="a.shtml">"#, &mut ctx)?,
        concat!(
            "<img src=\"data:chemical/x-mopac-input;base64,aGVsbG8=\">",
            "<img src=\"data:text/html;charset=utf-8,hello%20world\">"
        )
    );
    Ok(())
}

#[test]
fn missing_absolute_path_returns_io_error_after_relative_warning() {
    let mut ctx = Context::pure();
    let error = embed_resources(
        r#"<img src=" img/pixel.png "><img src="/img/pixel.png">"#,
        &mut ctx,
    );
    assert!(matches!(error, Err(Error::Io(message))
        if message == "/img/pixel.png: withBinaryFile: does not exist (No such file or directory)"));
    assert!(
        matches!(ctx.log(), [LogMessage::CouldNotFetchResource(url, detail)]
        if url == " img/pixel.png " && detail.is_empty())
    );
}

#[test]
fn exact_url_in_media_bag_skips_network_fetch() -> Result<()> {
    let mut ctx = Context::pure();
    let url = "https://cdn.example/pic.png?w=100";
    ctx.media.insert(
        url,
        MediaItem {
            mime_type: "image/png".into(),
            contents: b"PNG!".to_vec(),
        },
    );
    let out = embed_resources(&format!(r#"<img src="{url}">"#), &mut ctx)?;
    assert_eq!(out, r#"<img src="data:image/png;base64,UE5HIQ==">"#);
    assert!(ctx.log().is_empty());
    Ok(())
}

#[test]
fn relative_urls_resolve_against_source_url() -> Result<()> {
    let requests = Requests::default();
    let mut ctx = Context::new(Box::new(MockHttp {
        requests: requests.clone(),
        compressed: Vec::new(),
    }));
    ctx.state.source_url = Some("https://example.test/dir/page.html".into());
    let out = embed_resources(r#"<img src="../no-type.png">"#, &mut ctx)?;
    assert_eq!(
        out,
        r#"<img src="data:application/octet-stream;base64,aGk=">"#
    );
    let requests = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(
        requests
            .iter()
            .map(|(url, _)| url.as_str())
            .collect::<Vec<_>>(),
        ["https://example.test/no-type.png"]
    );
    Ok(())
}

#[test]
fn a_type_hint_names_only_an_extension_that_pandoc_does_not_know() -> Result<()> {
    let mut ctx = files(&[("a.yaml", b"x"), ("a.so", b"x"), ("a.pem", b"x")]);
    let input =
        r#"<img src="a.yaml" type="image/png"><img src="a.so" type="image/png"><img src="a.pem">"#;
    let expected = concat!(
        r#"<img src="data:image/png;base64,eA==" type="image/png">"#,
        r#"<img src="data:application/octet-stream;base64,eA==" type="image/png">"#,
        r#"<img src="data:application/x-x509-ca-cert;base64,eA==">"#,
    );
    assert_eq!(embed_resources(input, &mut ctx)?, expected);
    Ok(())
}

fn size_limit() -> Result<String> {
    Err(Error::App(
        "The embedded resources exceed the size limit.".into(),
    ))
}

fn soon() -> Option<std::time::Instant> {
    Some(std::time::Instant::now() + std::time::Duration::from_secs(60))
}

struct CancelOnRead {
    token: weavon_core::CancelToken,
    contents: Vec<u8>,
}

impl Host for CancelOnRead {
    fn read_file(&mut self, _path: &str) -> io::Result<Vec<u8>> {
        self.token.cancel();
        Ok(self.contents.clone())
    }

    fn fetch_url(
        &mut self,
        _url: &str,
        _headers: &[(Text, Text)],
    ) -> Result<(Vec<u8>, Option<Text>)> {
        self.token.cancel();
        Ok((self.contents.clone(), None))
    }
}

fn embed_and_cancel(html: &str, contents: Vec<u8>) -> Result<String> {
    let token = weavon_core::CancelToken::new();
    let mut ctx = Context::new(Box::new(CancelOnRead {
        token: token.clone(),
        contents,
    }));
    ctx.set_cancel_token(Some(token));
    embed_resources(html, &mut ctx)
}

#[test]
fn cancellation_stops_svg_expansion_and_gzip_decoding() -> io::Result<()> {
    let svg = b"<svg><g/></svg>".to_vec();
    assert_eq!(
        embed_and_cancel("<img class=inline-svg src=a.svg>", svg.clone()),
        Err(Error::Cancelled)
    );
    assert_eq!(
        embed_and_cancel("<img src=a.svgz>", gzip(&svg)?),
        Err(Error::Cancelled)
    );
    Ok(())
}

#[test]
fn cancellation_during_a_read_stops_the_conversion() {
    let large = vec![b'x'; 64 << 20];
    for (html, contents) in [
        ("<link rel=stylesheet href=a.css>", b"a{}".to_vec()),
        (
            "<link rel=stylesheet href=a.css>",
            b"a { b: url(c.png) }\n".repeat(1 << 16),
        ),
        ("<link rel=stylesheet href=a.css>", large.clone()),
        ("<style>@import 'a.css';</style>", large.clone()),
        ("<img src=a.png>", b"x".to_vec()),
        ("<img src=a.png>", large.clone()),
        ("<img src=a.txt>", large.clone()),
        ("<script src=a.js></script>", b"f()".to_vec()),
        ("<script src=a.js></script>", large),
        ("<img src=a.svg>", b"<svg/>".to_vec()),
        ("<img src='https://example.test/a.png'>", b"x".to_vec()),
    ] {
        assert_eq!(
            embed_and_cancel(html, contents).map(|output| output.len()),
            Err(Error::Cancelled),
            "{html}"
        );
    }
}

#[test]
fn a_css_scan_without_rules_stops_on_cancellation() {
    let token = weavon_core::CancelToken::new();
    token.cancel();
    let mut ctx = Context::pure();
    ctx.set_cancel_token(Some(token));
    let result = crate::css::process(
        &vec![b'x'; 64 << 20],
        &crate::css::Base::Document,
        None,
        &mut crate::fetch::Fetcher::new(&mut ctx, None),
    );
    assert_eq!(
        result.map(|(css, _)| css.len()).map_err(Error::from),
        Err(Error::Cancelled)
    );
}

#[test]
fn many_distinct_references_finish_before_the_deadline() -> Result<()> {
    let html: String = (0..100_000)
        .map(|index| format!("<img src=\"m/{index}\">"))
        .collect();
    let mut ctx = Context::pure();
    ctx.set_deadline(soon());
    assert_eq!(embed_resources(&html, &mut ctx)?, html);
    assert_eq!(ctx.log().len(), 100_000);
    Ok(())
}

#[test]
fn repeated_and_wide_inline_svgs_finish_before_the_deadline() -> Result<()> {
    let attributes: String = (0..20_000)
        .map(|index| format!(" a{index}=\"1\""))
        .collect();
    let mut ctx = files(&[
        (
            "wide.svg",
            format!("<svg{attributes} a0=\"2\"><g></g></svg>").as_bytes(),
        ),
        (
            "open.svg",
            format!("<svg>{}", "<g></g>".repeat(10_000)).as_bytes(),
        ),
    ]);
    ctx.set_deadline(soon());
    assert_eq!(
        embed_resources("<img class=inline-svg id=i src=wide.svg>", &mut ctx)?,
        format!("<svg id=\"i\" role=\"img\"{attributes}><g></g></svg>")
    );
    assert_eq!(
        embed_resources(
            &"<img class=inline-svg src=open.svg>".repeat(5_000),
            &mut ctx
        )?,
        "<img class=\"inline-svg\">".repeat(5_000)
    );
    Ok(())
}

#[test]
fn an_svg_identifier_prefix_counts_against_the_size_limit() -> Result<()> {
    let body = "<g id=\"a\" fill=\"url(#a) url(#a)\" />".repeat(100);
    let mut ctx = files(&[("a.svg", format!("<svg>{body}</svg>").as_bytes())]);
    let html = format!("<img class=inline-svg id={} src=a.svg>", "p".repeat(1000));
    let output = embed_resources(&html, &mut ctx)?;
    ctx.limits.max_embedded_size = output.len() as u64;
    assert_eq!(embed_resources(&html, &mut ctx)?, output);
    ctx.limits.max_embedded_size -= 1;
    assert_eq!(embed_resources(&html, &mut ctx), size_limit());
    ctx.limits.max_embedded_size = 5_000;
    assert_eq!(embed_resources(&html, &mut ctx), size_limit());
    Ok(())
}

#[test]
fn css_input_counts_against_the_size_limit_when_it_gives_no_output() -> Result<()> {
    let mut ctx = files(&[("c.css", format!("/*{}*/", "x".repeat(1000)).as_bytes())]);
    ctx.limits.max_embedded_size = 3_500;
    let link = "<link rel=stylesheet href=c.css>";
    assert_eq!(
        embed_resources(&link.repeat(3), &mut ctx)?,
        "<style type=\"text/css\"></style>".repeat(3)
    );
    assert_eq!(embed_resources(&link.repeat(4), &mut ctx), size_limit());
    Ok(())
}

#[test]
fn css_base_paths_count_against_the_size_limit() -> Result<()> {
    let path = format!("{}c.css", "d/".repeat(500));
    let css: String = (0..100).map(|index| format!("url(m{index})")).collect();
    let mut ctx = files(&[(&path, css.as_bytes())]);
    ctx.limits.max_embedded_size = 200_000;
    let html = format!("<link rel=stylesheet href={path}>");
    assert_eq!(
        embed_resources(&html, &mut ctx)?,
        format!("<style type=\"text/css\">{css}</style>")
    );
    ctx.limits.max_embedded_size = 50_000;
    assert_eq!(embed_resources(&html, &mut ctx), size_limit());
    Ok(())
}

#[test]
fn discarded_decompressed_bytes_count_against_the_size_limit() -> io::Result<()> {
    let bomb = gzip(&[b'x'; 10_000])?;
    let mut damaged = gzip(&[b'x'; 900])?;
    damaged.truncate(damaged.len() - 8);
    let mut ctx = files(&[("bomb.png.gz", &bomb), ("bad.png.gz", &damaged)]);
    ctx.limits.max_resource_size = 1_000;
    ctx.limits.max_embedded_size = 2_500;
    for (file, warnings) in [("bomb.png.gz", 2), ("bad.png.gz", 2)] {
        let html = |count| -> String {
            (0..count)
                .map(|index| format!("<img src=\"{file}?{index}\">"))
                .collect()
        };
        ctx.take_log_from(0);
        assert_eq!(embed_resources(&html(2), &mut ctx), Ok(html(2)));
        assert_eq!(
            ctx.log()
                .iter()
                .filter(|message| matches!(message, LogMessage::CouldNotFetchResource(..)))
                .count(),
            warnings
        );
        assert_eq!(embed_resources(&html(4), &mut ctx), size_limit());
    }
    Ok(())
}

#[test]
fn an_oversized_gzip_resource_does_not_use_the_embedded_size_limit() -> io::Result<()> {
    let html = "<img src=\"bomb.png.gz\"><img src=\"p.png\">";
    for limit in [1_000, 65_536] {
        let bomb = gzip(&vec![b'x'; 10 * limit])?;
        let mut from_media = files(&[("p.png", b"x")]);
        from_media.media.insert(
            "bomb.png.gz",
            MediaItem {
                mime_type: "image/png".into(),
                contents: bomb.clone(),
            },
        );
        for mut ctx in [
            files(&[("bomb.png.gz", &bomb), ("p.png", b"x")]),
            from_media,
        ] {
            ctx.limits.max_resource_size = limit as u64;
            ctx.limits.max_embedded_size = limit as u64;
            assert_eq!(
                embed_resources(html, &mut ctx),
                Ok(format!("<img src=\"bomb.png.gz\"><img src=\"{PNG}\">"))
            );
            let warnings: Vec<_> = ctx
                .log()
                .iter()
                .filter(|message| matches!(message, LogMessage::CouldNotFetchResource(..)))
                .collect();
            assert_eq!(
                warnings,
                [&LogMessage::CouldNotFetchResource(
                    "bomb.png.gz".into(),
                    "the resource exceeds the size limit".into()
                )]
            );
        }
    }
    Ok(())
}

#[test]
fn an_import_chain_expands_to_the_default_depth_limit() -> Result<()> {
    let depth = Context::pure().limits.max_nesting_depth;
    let mut ctx = Context::pure();
    for level in 0..=depth {
        let css = format!("@import '{}.css';l{level}{{}}", level + 1);
        ctx.media.insert(
            format!("{level}.css"),
            MediaItem {
                mime_type: "text/css".into(),
                contents: css.into_bytes(),
            },
        );
    }
    let output = embed_resources("<style>@import '0.css';</style>", &mut ctx)?;
    assert!(output.starts_with(&format!("<style>@import '{depth}.css';l{}{{}}", depth - 1)));
    assert!(output.ends_with("l1{}l0{}</style>"));
    Ok(())
}

#[test]
fn malformed_references_stay_as_text_and_values_stay_escaped() -> Result<()> {
    let mut ctx = files(&[
        (
            "a.css",
            b"url(\xff)\0url('p.png\")url(\"p.png' ) @import p.png; @import 'p.png' url(p.png",
        ),
        ("p.png", b"x"),
        ("t.x", b"<'\"&>\0\x7f"),
    ]);
    assert!(matches!(
        embed_resources("<img src=a.css>", &mut ctx),
        Err(Error::Io(_))
    ));
    assert_eq!(
        embed_resources(
            "<style>\0url('p.png\")url(\"p.png' ) @import p.png; @import 'p.png' url(p.png</style>",
            &mut ctx
        )?,
        "<style>\0url('p.png\")url(\"p.png') @import p.png; @import 'p.png' url(p.png</style>"
    );
    assert_eq!(
        embed_resources("<img src=t.x type='text/\"&lt;'>", &mut ctx)?,
        "<img src=\"data:text/&quot;&lt;;charset=utf-8,%3C%27%22%26%3E%00%7F\" type=\"text/&quot;&lt;\">"
    );
    Ok(())
}

#[test]
fn inline_svg_mismatched_style_case_cannot_leak_raw_text_state() -> Result<()> {
    let mut ctx = files(&[
        ("a.svg", b"<svg>&lt;<style></STYLE></svg>"),
        ("ok.svg", b"<svg>&lt;<g></g>&lt;</svg>"),
    ]);
    let leaked = embed_resources(
        "<img class=inline-svg id=i src=a.svg><p>&lt;img src=x onerror=pwn(1)&gt;</p>",
        &mut ctx,
    )?;
    assert!(!leaked.contains("<svg"), "{leaked}");
    assert!(
        leaked.contains("<p>&lt;img src=x onerror=pwn(1)&gt;</p>"),
        "{leaked}"
    );
    assert!(
        leaked.contains("src=\"data:image/svg+xml;base64,"),
        "{leaked}"
    );
    assert_eq!(
        embed_resources(
            "<script></SCRIPT>&lt;<img class=inline-svg id=i src=ok.svg>&lt;</script>&lt;",
            &mut ctx
        )?,
        "<script></SCRIPT><<svg id=\"i\" role=\"img\"><<g></g><</svg><</script>&lt;"
    );
    Ok(())
}

#[test]
fn inline_svg_rejects_uppercase_data_uri_and_active_svg_markup() -> Result<()> {
    let payload = "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciPjxzY3JpcHQ+YWxlcnQoMSk8L3NjcmlwdD48L3N2Zz4=";
    let upper = format!(r#"<img class="inline-svg" src="DATA:image/svg+xml;base64,{payload}">"#);
    for mode in [
        weavon_core::CompatMode::Native,
        weavon_core::CompatMode::Pandoc,
    ] {
        let mut ctx = Context::new(Box::new(Sandbox)).with_compat(mode);
        let out = embed_resources(&upper, &mut ctx)?;
        assert!(!out.contains("<script"), "{mode:?}: {out}");
        assert!(!out.contains("<svg"), "{mode:?}: {out}");
        assert!(out.contains("<img"), "{mode:?}: {out}");
    }

    let active_svgs = [
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><foreignObject><body onload=\"alert(1)\"/></foreignObject></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><a href=\"javascript:alert(1)\"><rect/></a></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><animate attributeName=\"href\" values=\"javascript:alert(1)\"/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style>&lt;img src=x onerror=alert(1)&gt;</style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style>&#60;img src=x onerror=alert(1)&#62;</style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style>&#x3c;img src=x onerror=alert(1)&#x3e;</style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style><![CDATA[<img src=x onerror=alert(1)>]]></style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style>&lt;svg onload=alert(1)&gt;</style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><STYLE>&lt;img src=x onerror=alert(1)&gt;</STYLE></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style></STYLE>&lt;img src=x onerror=alert(1)&gt;</svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style><!-- </style><img src=x onerror=alert(1)> --></style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><desc><xmp><!-- </xmp><img src=x onerror=alert(1)> --></xmp></desc></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><desc><noembed><!-- </noembed><img src=x onerror=alert(1)> --></noembed></desc></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><desc><noframes><!-- </noframes><img src=x onerror=alert(1)> --></noframes></desc></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><desc><noscript><!-- </noscript><img src=x onerror=alert(1)> --></noscript></desc></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><desc><textarea><!-- </textarea><img src=x onerror=alert(1)> --></textarea></desc></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><desc><title><!-- </title><img src=x onerror=alert(1)> --></title></desc></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><title><style><!-- </style><img src=x onerror=alert(1)> --></style></title></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- <img src=x onerror=alert(1)> --><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><feImage href=\"https://example.test/x.svg\"/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><use href=\"https://example.test/x.svg#id\"/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><use xlink:href=\"https://example.test/x.svg#id\"/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><use x:href=\"https://example.test/x.svg#id\"/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><pattern href=\"https://example.test/x.svg#id\"/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style></STYLE></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><Style></style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" a=\"\" =x=\"v onload=pwn('root') z\"><g></g></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><svg a=\"\" =x=\"v onload=pwn('child') z\"><g></g></svg></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><a a=\"\" =x=\"v href=javascript:pwn('a') z\"><rect width=\"10\" height=\"10\"/></a></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><a tabindex=\"0\" a=\"\" =x=\"v autofocus onfocus=pwn('focus') z\"><rect width=\"10\" height=\"10\"/></a></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style a=\"\" =x=\"v onload=pwn('style') z\">rect{fill:red}</style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" \"onload=\"pwn()\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" 'onload=\"pwn()\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" <x=\"1\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" /onload=\"pwn()\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" =\"onload=pwn()\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" a=\"1\" b=\"2\"=x=\"v onload=pwn() z\"><rect/></svg>".as_slice(),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" ö=\"1\"><rect/></svg>".as_bytes(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" :href=\"javascript:pwn()\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" x:=\"1\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" a:b:c=\"1\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" xml:onload=\"pwn()\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" xlink:onload=\"pwn()\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><a x:href=\"javascript:pwn()\"><rect/></a></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" srcdoc=\"&lt;script&gt;pwn()&lt;/script&gt;\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" formaction=\"javascript:pwn()\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><?xml-stylesheet type=\"text/xsl\" href=\"evil.xsl\"?><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!DOCTYPE svg><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!ENTITY x \"y\"><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!--><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!---><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!-----><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- a -- b --><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- a --!><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- a ---><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"></ x><rect/></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style>&amp;lt;img src=x onerror=pwn(1)&amp;gt;</style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style>a--!>b</style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style>a]]>b</style></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"></g></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><g></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><SVG></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><g></svg><script>pwn()</script></g></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><svg></svg><script>pwn()</script></svg>".as_slice(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><g><rect></g></rect></svg>".as_slice(),
    ];
    let mut non_sandbox_compat = files(&[(
        "raw-style.svg",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><style></STYLE>&lt;img src=x onerror=pwn('raw')&gt;</svg>",
    )]);
    let raw_style_out = embed_resources(
        r#"<img class="inline-svg" src="raw-style.svg">"#,
        &mut non_sandbox_compat,
    )?;
    assert!(!raw_style_out.contains("<svg"), "{raw_style_out}");
    assert!(
        !raw_style_out.contains("onerror=pwn('raw')"),
        "{raw_style_out}"
    );
    assert!(
        raw_style_out.contains("src=\"data:image/svg+xml;base64,"),
        "{raw_style_out}"
    );
    for mode in [
        weavon_core::CompatMode::Native,
        weavon_core::CompatMode::Pandoc,
    ] {
        for (idx, svg) in active_svgs.iter().enumerate() {
            let mut ctx = Context::new(Box::new(Sandbox)).with_compat(mode);
            ctx.media.insert(
                "evil.svg",
                MediaItem {
                    mime_type: "image/svg+xml".into(),
                    contents: svg.to_vec(),
                },
            );
            let out = embed_resources(r#"<img class="inline-svg" src="evil.svg">"#, &mut ctx)?;
            assert!(!out.contains("<svg"), "{mode:?} case {idx}: {out}");
            assert!(!out.contains("<script"), "{mode:?} case {idx}: {out}");
            assert!(!out.contains("onload="), "{mode:?} case {idx}: {out}");
            assert!(!out.contains("onerror="), "{mode:?} case {idx}: {out}");
            assert!(!out.contains("onfocus="), "{mode:?} case {idx}: {out}");
            assert!(!out.contains("javascript:"), "{mode:?} case {idx}: {out}");
            assert!(
                out.contains("src=\"data:image/svg+xml;base64,"),
                "{mode:?} case {idx}: {out}"
            );
        }

        let mut img_attr_ctx = Context::new(Box::new(Sandbox)).with_compat(mode);
        img_attr_ctx.media.insert(
            "ok.svg",
            MediaItem {
                mime_type: "image/svg+xml".into(),
                contents: b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"10\" height=\"10\"/></svg>".to_vec(),
            },
        );
        for bad_img in [
            r#"<img class="inline-svg" src="ok.svg" a="" =x="v onload=pwn('img') z">"#,
            r#"<img class="inline-svg" src="ok.svg" onload="pwn('img')">"#,
            r#"<img class="inline-svg" src="ok.svg" xml:onload="pwn('img')">"#,
        ] {
            let out = embed_resources(bad_img, &mut img_attr_ctx)?;
            assert!(!out.contains("<svg"), "{mode:?} {bad_img}: {out}");
            assert!(
                out.contains("src=\"data:image/svg+xml;base64,"),
                "{mode:?} {bad_img}: {out}"
            );
        }

        let dup_dirty_first = concat!(
            r#"<img class="inline-svg" src="ok.svg" a="" =x="v onload=pwn('dup') z">"#,
            r#"<img class="inline-svg" src="ok.svg">"#,
        );
        let out = embed_resources(dup_dirty_first, &mut img_attr_ctx)?;
        assert_eq!(out.matches("<svg").count(), 1, "{mode:?}: {out}");
        assert_eq!(
            out.matches("src=\"data:image/svg+xml;base64,").count(),
            1,
            "{mode:?}: {out}"
        );

        let dup_dirty_last = concat!(
            r#"<img class="inline-svg" src="ok.svg">"#,
            r#"<img class="inline-svg" src="ok.svg" a="" =x="v onload=pwn('dup') z">"#,
        );
        let out = embed_resources(dup_dirty_last, &mut img_attr_ctx)?;
        assert!(!out.contains("<svg"), "{mode:?}: {out}");
        assert!(!out.contains("<use"), "{mode:?}: {out}");
        assert_eq!(
            out.matches("src=\"data:image/svg+xml;base64,").count(),
            2,
            "{mode:?}: {out}"
        );
    }

    let mut clean_ctx =
        Context::new(Box::new(Sandbox)).with_compat(weavon_core::CompatMode::Native);
    clean_ctx.media.insert(
        "ok.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: concat!(
                "<?xml version=\"1.0\"?>",
                "<svg xmlns=\"http://www.w3.org/2000/svg\" a=\"\" b=\"c\" xml:space=\"preserve\">",
                "<title>Box</title><desc>A box</desc>",
                "<style>.b > rect { fill: red; }</style>",
                "<!-- safe note -->",
                "<defs><linearGradient id=\"g\"><stop offset=\"0\"/></linearGradient>",
                "<filter id=\"f\"><feGaussianBlur stdDeviation=\"1\"/></filter>",
                "<path id=\"p\" d=\"M0 0\"/></defs>",
                "<g class=\"b\"><rect width=\"10\" height=\"10\" fill=\"url(#g)\" style=\"fill:red\"/><use href=\"#p\"/></g>",
                "</svg>"
            )
            .as_bytes()
            .to_vec(),
        },
    );
    let clean_out = embed_resources(r#"<img class="inline-svg" src="ok.svg">"#, &mut clean_ctx)?;
    assert!(clean_out.contains("<svg"), "{clean_out}");
    assert!(clean_out.contains("<feGaussianBlur"), "{clean_out}");
    assert!(clean_out.contains(" a b=\"c\""), "{clean_out}");
    assert!(clean_out.contains("<use href=\"#"), "{clean_out}");
    Ok(())
}

#[test]
fn style_embedding_blocks_import_breakout_uppercase_data_and_unsafe_mime() -> Result<()> {
    for mode in [
        weavon_core::CompatMode::Native,
        weavon_core::CompatMode::Pandoc,
    ] {
        let mut ctx = Context::new(Box::new(Sandbox)).with_compat(mode);
        let upper_import = r#"<style>@import "DATA:text/css;base64,PC9zdHlsZT48c2NyaXB0PmFsZXJ0KDEpPC9zY3JpcHQ+";</style>"#;
        let out = embed_resources(upper_import, &mut ctx)?;
        assert!(!out.contains("<script>"), "{mode:?}: {out}");
        assert_eq!(out.matches("</style>").count(), 1, "{mode:?}: {out}");

        ctx.media.insert(
            "evil.css",
            MediaItem {
                mime_type: "text/css".into(),
                contents: b"body{color:red}</style><script>alert(1)</script>".to_vec(),
            },
        );
        let out = embed_resources(r#"<style>@import "evil.css";</style>"#, &mut ctx)?;
        assert_eq!(
            out.to_ascii_lowercase().matches("</style").count(),
            1,
            "{mode:?}: {out}"
        );

        ctx.media.insert(
            "mime.css",
            MediaItem {
                mime_type: "text/css".into(),
                contents: b"body{background:url(DATA:image/png;</style><script>x</script>,AA)}"
                    .to_vec(),
            },
        );
        let out = embed_resources(r#"<style>@import "mime.css";</style>"#, &mut ctx)?;
        assert_eq!(
            out.to_ascii_lowercase().matches("</style").count(),
            1,
            "{mode:?}: {out}"
        );

        let img_out = embed_resources(
            r#"<img src="DATA:image/png;</style><script>,AA">"#,
            &mut ctx,
        )?;
        assert!(
            !img_out.contains("data:image/png;</style>"),
            "{mode:?}: {img_out}"
        );
    }
    Ok(())
}
