//! This file has one test. A second test in the same process could decompress
//! the cold tables first.

const SHORT: &str = "# Title\n\nA *short* text.\n";
const RICH: &str = r#"# Ferry times {#ferry .port}

The *short* crossing has `bow` doors, **wide** decks, [a map](https://example.com "pier"),
$k^2$, one remark[^coat] and "quotes" -- fine.

- north pier
- south pier

| pier | berth |
|---|---|
| north | 4 |

``` python
def berth(pier): return pier + 1
```

[^coat]: Bring a coat.
"#;

#[test]
fn a_conversion_reads_its_options_without_the_cold_tables() {
    // A heap limit prepares its message before the conversion starts.
    if std::env::var_os("GHCRTS").is_some() {
        let program = std::env::current_exe().unwrap();
        let mut again = std::process::Command::new(program);
        assert!(again.env_remove("GHCRTS").status().unwrap().success());
        return;
    }
    let dir = std::env::temp_dir().join(format!("weavon-cold-start-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (input, output) = (dir.join("in.md"), dir.join("out.txt"));
    let formats = [
        "html", "latex", "json", "gfm", "rst", "typst", "plain", "org", "ms",
    ];
    for text in [SHORT, RICH] {
        std::fs::write(&input, text).unwrap();
        for (mode, to) in ["--compat=pandoc-3.14", "--wrap=none"]
            .into_iter()
            .flat_map(|mode| formats.map(|to| (mode, to)))
        {
            let paths = [&input, &output].map(|path| path.to_string_lossy().into_owned());
            let [input, output] = paths;
            let args = ["weavon", mode, "-t", to, "-o", &output, &input];
            let code = weavon_cli::main_with_args(args.map(str::to_owned).to_vec());
            assert_eq!(code, 0, "{mode} {to}");
            let written = std::fs::read_to_string(&output).unwrap();
            assert!(written.contains("short"), "{mode} {to}");
            // Code and math read a cold table, which unpacks fast.
            let has_cold_tables = weavon_data::cold::is_inflated();
            assert!(text == RICH || !has_cold_tables, "{mode} {to}");
            // LZMA unpacks slowly, so it is for errors and for rare features.
            assert!(!weavon_data::lzma_has_run(), "{mode} {to}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
