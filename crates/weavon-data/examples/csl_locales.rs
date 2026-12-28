//! Writes the CSL locales as `locales-TAG.xml` files into a folder.
//! Copy the files to `csl/locales` in a data directory to use all 60 locales
//! with a default build.

use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let folder = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("usage: csl_locales FOLDER"))?;
    fs::create_dir_all(&folder)?;
    for tag in weavon_data::locale_tags() {
        let xml = weavon_data::locale_xml(tag)
            .ok_or_else(|| io::Error::other(format!("no locale data for {tag}")))?;
        fs::write(folder.join(format!("locales-{tag}.xml")), xml)?;
    }
    Ok(())
}
