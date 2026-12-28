use super::{Command, WEAVON, Work, run};

fn pipe(work: &Work, args: &[&str]) -> String {
    let output = Command::new(WEAVON)
        .current_dir(&work.dir)
        .env_remove("WEAVON_COMPAT")
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn document_controls_are_visible_only_on_native_terminal_output() {
    let work = Work::new("controls");
    let payload = "start\x1b]0;pwn\x07\x1b[31m\u{9b}\u{202e}end";
    work.write("notes.md", payload);
    work.write("empty.md", "");
    let mut commands: Vec<&[&str]> = vec![
        &["-t", "plain", "notes.md"],
        &["-t", "html", "notes.md"],
        &["-t", "markdown", "notes.md"],
        &["-t", "json", "notes.md"],
        &["extract", "notes.md"],
        &["diff", "empty.md", "notes.md"],
    ];
    if cfg!(feature = "index") {
        commands.push(&["read", "notes.md"]);
    }
    if cfg!(feature = "lua") {
        work.write("print.lua", "function Str(el) print(el.text) end");
        commands.push(&[
            "--sandbox",
            "--lua-filter=print.lua",
            "notes.md",
            "-t",
            "plain",
        ]);
    }
    for args in commands {
        let raw = pipe(&work, args);
        assert!(raw.contains('\u{202e}'), "{args:?} {raw:?}");
        if args[1] == "plain" {
            assert_eq!(raw, format!("{payload}\n"));
        }
        let (status, tty) = run(&work, (100, 24), args, &[("TERM", "dumb")]);
        assert!(status.success(), "{args:?} {tty:?}");
        assert_eq!(
            tty.replace("\r\n", "\n"),
            weavon::terminal_text(&raw),
            "{args:?}"
        );
        assert!(
            !tty.contains(['\x1b', '\x07', '\u{9b}', '\u{202e}']),
            "{args:?} {tty:?}"
        );
    }
    let (status, tty) = run(
        &work,
        (100, 24),
        &["--compat=pandoc", "-t", "plain", "notes.md"],
        &[],
    );
    assert!(status.success());
    assert_eq!(tty, format!("{payload}\r\n"));
}

#[test]
fn ansi_keeps_paired_raw_styles_on_a_terminal_and_a_pipe() {
    let work = Work::new("raw-ansi");
    work.write(
        "notes.md",
        "`\x1b[31m`{=ansi}red`\x1b[0m`{=ansi} next\n\n\x1b]0;pwn\x07\u{202e}",
    );
    let end = "\x1b[0m\x1b]8;;\x1b\\\n";
    for (args, expected) in [
        (
            &["-t", "ansi", "notes.md"][..],
            format!("\x1b[31mred\x1b[0m next\n\n␛]0;pwn␇�{end}"),
        ),
        (
            &["--compat=pandoc", "-t", "ansi", "notes.md"],
            format!("red next\n\n\x1b]0;pwn\x07\u{202e}{end}"),
        ),
    ] {
        assert_eq!(pipe(&work, args), expected);
        let (status, tty) = run(&work, (100, 24), args, &[]);
        assert!(status.success());
        assert_eq!(tty.replace("\r\n", "\n"), expected);
    }
}

#[test]
fn narrow_columns_never_split_a_raw_style_or_its_reset() {
    let work = Work::new("ansi-table");
    work.write(
        "table.md",
        "| A | B |\n|---|---|\n| `\x1b[38;5;8m`{=ansi}abc | def |\n",
    );
    let text = pipe(&work, &["-t", "ansi", "--columns=8", "table.md"]);
    assert!(text.contains("\x1b[38;5;8mabc\x1b[0m def"), "{text:?}");
}
