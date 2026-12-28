//! Checks which files a Typst document can include, import or read.

use std::io;

use weavon_core::{
    Context, Error, Host, PureHost, Reader, ReaderOptions, Result, Source, Sources, Text,
};

fn read(name: &str, text: &str, context: &mut Context) -> Result<String> {
    let Some(Reader::Text(reader)) = weavon_typst::reader("typst") else {
        return Err(Error::App("no typst reader".into()));
    };
    let sources = Sources(vec![Source {
        name: name.into(),
        text: text.into(),
    }]);
    let doc = reader.read(&sources, &ReaderOptions::default(), context)?;
    Ok(weavon_core::shared::stringify_blocks(&doc.blocks).into_string())
}

fn pure(files: &[(&str, &str)]) -> Context {
    Context::new(Box::new(PureHost {
        files: files
            .iter()
            .map(|(name, text)| ((*name).into(), text.as_bytes().to_vec()))
            .collect(),
        ..PureHost::default()
    }))
}

fn has_message(result: &Result<String>, part: &str) -> bool {
    matches!(result, Err(Error::Parse(message)) if message.contains(part))
}

fn uses(path: &str) -> [String; 4] {
    let path = path.replace('\\', "\\\\");
    [
        format!("#read(\"{path}\")"),
        format!("#include \"{path}\""),
        format!("#import \"{path}\": leak\n#leak"),
        format!("#import \"{path}\" as m\n#m.leak"),
    ]
}

#[test]
fn paths_of_each_platform_that_can_leave_the_folder_are_refused() {
    let mut context = pure(&[("local.typ", "#let leak = 1")]);
    for path in [
        "..\\outside\\secret.txt",
        "\\outside\\secret.txt",
        "sub\\..\\..\\secret.txt",
        "C:/outside/secret.txt",
        "C:\\outside\\secret.txt",
        "C:secret.txt",
        "./C:/outside/secret.txt",
        ".//C:secret.txt",
        "local.typ\0x",
        "/outside/secret.txt",
        "//outside/secret.txt",
        "./../secret.txt",
        "@local/x:1.0.0",
    ] {
        for input in uses(path) {
            let result = read("main.typ", &input, &mut context);
            assert!(
                has_message(&result, "outside the permitted scope"),
                "{input:?}: {result:?}"
            );
        }
    }
}

#[test]
fn a_path_starts_from_the_folder_of_its_file_with_each_separator() -> Result<()> {
    let mut context = pure(&[
        ("docs/a.txt", "a"),
        ("docs/sub/b.txt", "b"),
        ("docs/sub/m.typ", "#let b = read(\"b.txt\")"),
    ]);
    let text = "#read(\"a.txt\")#import \"sub/m.typ\": b\n#b";
    for name in ["docs/main.typ", "docs\\main.typ"] {
        assert_eq!(read(name, text, &mut context)?, "ab", "{name}");
    }
    Ok(())
}

#[test]
fn an_include_of_an_active_file_is_recursive_in_each_spelling() {
    for path in ["a.typ", "./a.typ", ".//a.typ", "././a.typ"] {
        let text = format!("#include \"{path}\"");
        let mut context = pure(&[("a.typ", &text), ("docs/a.typ", &text)]);
        for name in ["main.typ", "a.typ", "docs/a.typ"] {
            let result = read(name, &text, &mut context);
            assert!(
                has_message(&result, "The Typst include is recursive."),
                "{name} {path}: {result:?}"
            );
        }
    }
}

#[test]
fn spellings_of_one_path_name_one_file() -> Result<()> {
    let mut context = pure(&[("m.typ", "")]);
    let text: String = (0..7000)
        .map(|index| {
            let path: String = (0..13)
                .map(|bit| if index >> bit & 1 == 0 { "./" } else { ".//" })
                .collect();
            format!("#import \"{path}m.typ\"\n")
        })
        .collect();
    assert_eq!(read("main.typ", &text, &mut context)?, "");
    Ok(())
}

#[test]
fn a_book_of_long_chapters_is_within_the_limit() -> Result<()> {
    let chapter = |first: &str| first.to_owned() + &" b".repeat(260_000);
    let mut context = pure(&[("1.typ", &chapter("x")), ("2.typ", &chapter("y"))]);
    let text = "#include \"1.typ\"\n#include \"2.typ\"";
    let book = read("main.typ", text, &mut context)?;
    assert!(book.starts_with("x b") && book.contains("y b"));

    let twice = "#include \"1.typ\"\n".repeat(100);
    let result = read("main.typ", &twice, &mut context);
    assert!(has_message(&result, "evaluation limit"), "{result:?}");
    Ok(())
}

#[test]
fn files_of_comments_permit_no_more_evaluation() {
    let names = ["1.typ", "2.typ", "3.typ", "4.typ"];
    let comments = names.map(|name| format!("/* {name} {} */", "x".repeat(2_000_000)));
    let files: Vec<_> = names
        .into_iter()
        .zip(&comments)
        .map(|(name, text)| (name, text.as_str()))
        .collect();
    let mut context = pure(&files);
    let includes = names.map(|name| format!("#include \"{name}\"\n")).concat();
    let text = format!("{includes}#let s = \"a\" * 200000000\n#s.len()");
    let result = read("main.typ", &text, &mut context);
    assert!(has_message(&result, "evaluation limit"), "{result:?}");
}

struct Drive;

impl Host for Drive {
    fn canonical_path(&mut self, path: &str) -> io::Result<Text> {
        Ok(match path {
            "C:" => "/drive/work",
            "C:/" => "/drive",
            "C:/real.typ" | "C:/link.typ" => "/drive/real.typ",
            _ => return Err(io::ErrorKind::NotFound.into()),
        }
        .into())
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        match path {
            "C:/real.typ" => Ok(b"#let leak = \"inside\"\ninside".to_vec()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

#[test]
fn a_document_in_the_root_of_a_drive_reads_the_files_near_it() {
    for name in ["C:\\main.typ", "C:/main.typ"] {
        for path in ["real.typ", "link.typ"] {
            for input in uses(path) {
                let text = read(name, &input, &mut Context::new(Box::new(Drive)));
                assert!(
                    text.as_ref().is_ok_and(|text| text.contains("inside")),
                    "{name} {input}: {text:?}"
                );
            }
        }
    }
}

#[cfg(unix)]
mod links {
    #![expect(
        clippy::disallowed_methods,
        reason = "the test makes real files and symbolic links"
    )]

    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use super::*;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn folders(name: &str) -> std::io::Result<Scratch> {
        let root = std::env::temp_dir().join(format!("weavon-typst-{name}-{}", std::process::id()));
        let scratch = Scratch(root.clone());
        std::fs::create_dir_all(root.join("doc/sub"))?;
        std::fs::create_dir_all(root.join("outside"))?;
        let secret = "#let leak = \"secret\"\nsecret";
        std::fs::write(root.join("outside/s.typ"), secret)?;
        std::fs::write(root.join("doc/in.typ"), "#let leak = \"inside\"\ninside")?;
        symlink("../outside/s.typ", root.join("doc/file.typ"))?;
        symlink("../outside", root.join("doc/folder"))?;
        symlink(root.join("outside/s.typ"), root.join("doc/absolute.typ"))?;
        symlink("file.typ", root.join("doc/chain.typ"))?;
        symlink("../../outside/s.typ", root.join("doc/sub/file.typ"))?;
        symlink("../outside/none.typ", root.join("doc/broken.typ"))?;
        symlink("in.typ", root.join("doc/near.typ"))?;
        symlink("../in.typ", root.join("doc/sub/up.typ"))?;
        for (name, text) in [
            ("import", "#import \"file.typ\": leak\n#leak"),
            ("include", "#include \"file.typ\""),
            ("read", "#read(\"file.typ\")"),
        ] {
            std::fs::write(root.join(format!("doc/sub/{name}.typ")), text)?;
        }
        Ok(scratch)
    }

    #[test]
    fn a_link_out_of_the_document_folder_is_refused() -> std::io::Result<()> {
        let folders = folders("escape")?;
        let main = folders.0.join("doc/main.typ");
        let main = main.to_string_lossy();
        for path in [
            "file.typ",
            "folder/s.typ",
            "absolute.typ",
            "chain.typ",
            "./file.typ",
            "file.typ/",
            "file.typ/none.typ",
            "broken.typ",
            "broken.typ/none.typ",
            "folder/none.typ",
            "folder/none/none.typ",
            "sub/import.typ",
            "sub/include.typ",
            "sub/read.typ",
        ] {
            // `read` of a file in `sub` gives its source and follows no link.
            let first = usize::from(path.starts_with("sub/"));
            for input in &uses(path)[first..] {
                let result = read(&main, input, &mut Context::native());
                assert!(
                    has_message(&result, "outside the permitted scope"),
                    "{input}: {result:?}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn a_link_in_the_document_folder_is_read() -> std::io::Result<()> {
        let folders = folders("near")?;
        symlink("doc", folders.0.join("other"))?;
        for folder in ["doc", "other"] {
            let main = folders.0.join(folder).join("main.typ");
            for path in ["in.typ", "near.typ", "sub/up.typ"] {
                for input in uses(path) {
                    let text = read(&main.to_string_lossy(), &input, &mut Context::native());
                    assert!(
                        text.as_ref().is_ok_and(|text| text.contains("inside")),
                        "{input}: {text:?}"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn a_missing_file_gives_the_error_of_the_read() -> std::io::Result<()> {
        let folders = folders("missing")?;
        let main = folders.0.join("doc/main.typ");
        for (path, message) in [
            ("none.txt", "No such file"),
            ("none/none.txt", "No such file"),
            ("in.typ/", "Not a directory"),
        ] {
            let input = format!("#read(\"{path}\")");
            let result = read(&main.to_string_lossy(), &input, &mut Context::native());
            assert!(has_message(&result, message), "{result:?}");
        }
        Ok(())
    }
}
