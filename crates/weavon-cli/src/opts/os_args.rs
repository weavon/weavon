//! Path arguments of the operating system and text arguments of the parser.

use super::{Opt, parse_with_native};
use crate::lists::CollectVec as _;

pub(crate) fn os_arguments(raw: &[std::ffi::OsString]) -> Vec<String> {
    let mut args = raw
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect_vec();
    if cfg!(unix) && raw.iter().any(|arg| arg.to_str().is_none()) {
        // Let the option parser identify path values, including short clusters
        // and inline values. The index distinguishes equal lossy spellings.
        let mut tagged = args.clone();
        for (index, (arg, text)) in raw.iter().zip(&mut tagged).enumerate() {
            if arg.to_str().is_none() {
                text.push('\0');
                text.push_str(&index.to_string());
            }
        }
        let parsed = parse_with_native(
            tagged.get(1..).unwrap_or_default(),
            crate::native::native_options(),
        );
        let paths = parsed.actions.iter().filter_map(|action| match action.opt {
            Opt::Output
            | Opt::Defaults
            | Opt::ResourcePath
            | Opt::IncludeBeforeBody
            | Opt::IncludeAfterBody
            | Opt::IncludeInHeader
            | Opt::MetadataFile
            | Opt::Template => action.value.as_ref(),
            _ => None,
        });
        let folders = parsed
            .native
            .iter()
            .filter(|action| action.name == "output-dir")
            .filter_map(|action| action.value.as_ref());
        for value in parsed.positional.iter().chain(paths).chain(folders) {
            if let Some((_, index)) = value.rsplit_once('\0')
                && let Ok(index) = index.parse::<usize>()
                && let (Some(arg), Some(text)) = (raw.get(index), args.get_mut(index))
            {
                *text = weavon::os_path::encode(arg).into_owned();
            }
        }
    }
    args
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_path_arguments_keep_non_utf8_bytes() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt as _;

        let raw: &[&[u8]] = &[
            b"weavon",
            b"-M",
            b"k=\xff",
            b"k=\xff",
            b"-soout-\xfe.html",
            b"--defaults",
            b"opts-\xfd.yaml",
            b"--resource-path=dir-\xfc:.",
            b"--output-dir",
            b"dir-\xfb",
            b"-t",
            b"\xfa",
            b"--",
            b"-\xf9",
        ];
        let raw = raw
            .iter()
            .map(|s| OsString::from_vec(s.to_vec()))
            .collect_vec();
        let args = os_arguments(&raw);
        for (index, (arg, original)) in args.iter().zip(&raw).enumerate() {
            match index {
                2 => assert_eq!(arg, "k=�"),
                11 => assert_eq!(arg, "�"),
                _ => assert_eq!(weavon::os_path::decode(arg).as_os_str(), original),
            }
        }
    }
}
