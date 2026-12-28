//! This file has one test. A second test in the same process could decompress
//! the cold tables first.

#[test]
fn a_conversion_reads_its_options_without_the_cold_tables() {
    let dir = std::env::temp_dir().join(format!("weavon-cold-start-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (input, output) = (dir.join("in.md"), dir.join("out.html"));
    std::fs::write(&input, "# Title\n\nA *short* text.\n").unwrap();
    for mode in ["--compat=pandoc-3.14", "--wrap=none"] {
        let paths = [&input, &output].map(|path| path.to_string_lossy().into_owned());
        let [input, output] = paths;
        let args = ["weavon", mode, "-t", "html", "-o", &output, &input];
        let code = weavon_cli::main_with_args(args.map(str::to_owned).to_vec());
        assert_eq!(code, 0, "{mode}");
        assert!(
            std::fs::read_to_string(&output)
                .unwrap()
                .contains("<em>short</em>"),
            "{mode}"
        );
        assert!(!weavon_data::cold::is_inflated(), "{mode}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
