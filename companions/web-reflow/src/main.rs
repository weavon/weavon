#![forbid(unsafe_code)]

/// Write the recovered text of `INPUT.pdf` to `OUTPUT.pdf` and `OUTPUT.docx`.
#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::{env, fs, path::PathBuf, process::ExitCode};
    use weavon_web_reflow::{Editor, recover};
    let mut args = env::args_os().skip(1);
    let (Some(input), Some(output), None) = (args.next(), args.next(), args.next()) else {
        eprintln!("usage: weavon-web-reflow INPUT.pdf OUTPUT");
        return ExitCode::from(2);
    };
    let output = PathBuf::from(output);
    let run = || -> Result<(), String> {
        let data = fs::read(&input).map_err(|e| e.to_string())?;
        let editor = recover(&data)
            .and_then(|rows| Editor::open(&rows))
            .map_err(|e| e.message())?;
        let pdf = editor.pdf().map_err(|e| e.message())?;
        let docx = editor.docx().map_err(|e| e.message())?;
        fs::write(output.with_extension("pdf"), pdf).map_err(|e| e.to_string())?;
        fs::write(output.with_extension("docx"), docx).map_err(|e| e.to_string())
    };
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() -> std::process::ExitCode {
    use std::cell::RefCell;
    use weavon_web_reflow::{Editor, Error, FONTS, MAX_BYTES, Result, recover};
    #[derive(Default)]
    struct Host {
        buffer: Vec<u8>,
        editor: Option<Editor>,
    }
    impl Host {
        fn run(&mut self, op: u32, a: usize, b: usize) -> Result<Vec<u8>> {
            let input = std::mem::take(&mut self.buffer);
            match op {
                1 => return recover(&input),
                2 => self.editor = Some(Editor::open(&input)?),
                8 => return FONTS.get(a).map(|f| f.to_vec()).ok_or(Error::Data),
                _ => {}
            }
            let ed = self.editor.as_mut().ok_or(Error::Data)?;
            match op {
                2 => ed.view(0),
                3 => {
                    ed.edit(a, b, std::str::from_utf8(&input).map_err(|_| Error::Edit)?)?;
                    ed.view(a)
                }
                4 => ed.view(a),
                5 => ed.pdf(),
                6 => ed.docx(),
                7 => ed.pack(),
                _ => Err(Error::Data),
            }
        }
    }
    std::thread_local! {static HOST:RefCell<Host>=RefCell::new(Host::default());}
    extern "C" fn call(op: u32, a: usize, b: usize) -> u64 {
        HOST.with_borrow_mut(|host| {
            let result = if op == 0 {
                host.buffer = Vec::new();
                let mut buffer = Vec::new();
                if a > MAX_BYTES || buffer.try_reserve_exact(a).is_err() {
                    Err(Error::Size)
                } else {
                    buffer.resize(a, 0);
                    Ok(buffer)
                }
            } else {
                host.run(op, a, b)
            };
            let failed = result.is_err();
            host.buffer = result.unwrap_or_else(|e| e.message().into_bytes());
            ((host.buffer.as_ptr() as u64) << 32)
                | ((failed as u64) << 31)
                | host.buffer.len() as u64
        })
    }
    std::process::ExitCode::from(u8::try_from(call as *const () as usize).unwrap_or(0))
}
