//! Check opt-in conversions, argument boundaries and conflicting options.
use weavon_migrate_rules::{preset::*, rules::Id::*, *};
fn fuel() -> Fuel {
    Fuel::new(1 << 20, 1 << 20, 16)
}

#[test]
fn narrow_presets_preserve_explicit_math_and_real_version() -> Result<()> {
    for (flag, wire) in [
        ("--legacy-preset=2.19", &[1, 22, 2, 1][..]),
        ("--legacy-preset=3.1", &[1, 24][..]),
    ] {
        let f = &mut fuel();
        for program in ["pandoc", "weavon"] {
            let plan = resolve(
                &[program, flag, "--compat=pandoc", "-t", "html", "-F", "f.py"],
                None,
                f,
            )?
            .unwrap();
            assert_eq!(plan.mode, CompatMode::Pandoc);
            assert_eq!(plan.math_default, Some(HtmlMathMethod::PlainMath));
            assert_eq!(plan.pandoc_version, "3.15");
            assert_eq!(plan.filter_api.components(), wire);
            assert_eq!(
                &*plan.argv,
                &[program, "--compat=pandoc", "-t", "html", "-F", "f.py"]
            );
        }
        for arg in [
            "--math-method=mathml",
            "--mathml",
            "--mathjax",
            "--katex",
            "--webtex",
            "--gladtex",
            "--math-svg",
            "--mathjax=https://math.test/loader.js",
        ] {
            let plan = resolve(&[flag, arg], None, f)?.unwrap();
            assert_eq!(plan.math_default, None, "{arg}");
        }
        for text in [
            "html-math-method: mathml",
            "math-method: plain",
            "html-math-method:\n  method: mathjax",
        ] {
            assert_eq!(
                resolve(&[flag], Some(("d.yaml", text)), f)?
                    .unwrap()
                    .math_default,
                None
            );
        }
        assert_eq!(
            resolve(&[flag, "--", "--mathml"], None, f)?
                .unwrap()
                .math_default,
            Some(HtmlMathMethod::PlainMath)
        );
        for args in [
            &[flag, "--compat=native"][..],
            &["--compat", "native", flag],
            &[flag, "--compat=weavon"],
        ] {
            assert_eq!(
                resolve(args, None, f),
                Err(Error::Usage(UsageError::NativeConflict))
            );
        }
    }
    Ok(())
}

#[test]
fn unselected_jobs_and_usage_errors() -> Result<()> {
    for args in [
        &["--compat=native", "--mathjax", "--chapters"][..],
        &["--", "--legacy-preset=3.1"],
        &["--metadata", "--legacy-preset=2.19"],
        &["-F", "pandoc-citeproc"],
    ] {
        assert!(resolve(args, None, &mut fuel())?.is_none());
    }
    let err = resolve(&["--legacy-preset=3.10"], None, &mut fuel()).unwrap_err();
    assert_eq!(err, Error::Usage(UsageError::InvalidPreset));
    assert_eq!(err.exit_code(), 6);
    assert_eq!(
        resolve(
            &["--legacy-preset=3.1", "--legacy-preset=2.19"],
            None,
            &mut fuel()
        ),
        Err(Error::Usage(UsageError::ConflictingPresets))
    );
    Ok(())
}

#[test]
fn rewrites_preserve_order_and_token_boundaries() -> Result<()> {
    let plan = resolve(
        &[
            "--legacy-preset",
            "2.19",
            "--chapters",
            "-F",
            "before.py",
            "-Fpandoc-citeproc",
            "-L",
            "after.lua",
            "--latex-engine",
            "xelatex",
            "--latex-engine-opt=-shell",
            "--reference-docx",
            "file name.docx",
            "--self-contained",
            "--base-header-level=3",
            "--atx-headers",
            "--strip-empty-paragraphs",
            "--highlight-style=tango",
            "--epub-chapter-level=2",
            "--",
            "--normalize",
        ],
        None,
        &mut fuel(),
    )?
    .unwrap();
    assert_eq!(
        &*plan.argv,
        &[
            "--top-level-division=chapter",
            "-F",
            "before.py",
            "--citeproc",
            "-L",
            "after.lua",
            "--pdf-engine=xelatex",
            "--pdf-engine-opt=-shell",
            "--reference-doc=file name.docx",
            "--embed-resources",
            "--standalone",
            "--shift-heading-level-by=2",
            "--markdown-headings=atx",
            "--syntax-highlighting=tango",
            "--split-level=2",
            "--",
            "--normalize"
        ]
    );
    assert!(
        plan.diagnostics
            .findings
            .iter()
            .all(|f| f.replacement.is_some())
    );
    Ok(())
}

#[test]
fn ambiguous_options_keep_the_original_arguments() -> Result<()> {
    for args in [
        &["--chapters", "--top-level-division=part"][..],
        &["--self-contained=false"],
        &["--base-header-level=9"],
        &["--latex-engine=unknown"],
        &["--atx-headers", "--markdown-headings=setext"],
        &["--no-highlight", "--listings"],
        &["--smart", "--parse-raw", "--normalize"],
        &["--filter=./pandoc-citeproc"],
        &["-F", "pandoc-citeproc.exe"],
        &["-F", "pandoc-citeproc", "--citeproc"],
        &["-Fpandoc-citeproc", "-Fpandoc-citeproc"],
        &["--natbib", "--filter=pandoc-citeproc"],
    ] {
        let mut argv = vec!["--legacy-preset=3.1"];
        argv.extend_from_slice(args);
        let plan = resolve(&argv, None, &mut fuel())?.unwrap();
        assert_eq!(&*plan.argv, args);
        assert!(!plan.diagnostics.findings.is_empty());
        assert!(
            plan.diagnostics
                .findings
                .iter()
                .all(|f| f.replacement.is_none())
        );
    }
    let plan = resolve(
        &["--legacy-preset=3.1", "-Fpandoc-citeproc"],
        Some(("d.yaml", "citeproc: true")),
        &mut fuel(),
    )?
    .unwrap();
    assert_eq!(&*plan.argv, &["-Fpandoc-citeproc"]);
    assert_eq!(plan.diagnostics.findings[0].rule, M07);
    Ok(())
}
