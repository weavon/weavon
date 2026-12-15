//! The [`ByteSource`] of a regular file.

use std::fs::File;
use std::io;
use std::path::Path;

use super::open_regular_nofollow;
use crate::byte_source::ByteSource;

/// A regular file. The length is the length when the file opened.
#[derive(Debug)]
pub struct FileByteSource {
    file: File,
    len: u64,
}

impl FileByteSource {
    /// Opens the regular file at `path` with
    /// [`open_regular_nofollow`].
    ///
    /// # Errors
    ///
    /// The path does not name a regular file, the last part of the path is
    /// a symbolic link, or the file does not open.
    pub fn open(path: &Path) -> io::Result<Self> {
        FileByteSource::from_file(open_regular_nofollow(path)?)
    }

    pub(super) fn from_file(file: File) -> io::Result<Self> {
        let len = file.metadata()?.len();
        Ok(FileByteSource { file, len })
    }
}

impl ByteSource for FileByteSource {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let rest = self.len.saturating_sub(offset);
        let count = usize::try_from(rest).map_or(buf.len(), |rest| rest.min(buf.len()));
        let buf = &mut buf[..count];
        if buf.is_empty() {
            return Ok(0);
        }
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_at(&self.file, buf, offset);
        #[cfg(windows)]
        let read = std::os::windows::fs::FileExt::seek_read(&self.file, buf, offset);
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_source_reads_a_regular_file_and_refuses_a_directory() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("weavon-byte-source-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bytes.bin");
        std::fs::File::create(&path)
            .unwrap()
            .write_all(b"0123456789")
            .unwrap();
        let source = FileByteSource::open(&path).unwrap();
        let mut buf = [0u8; 4];
        assert_eq!(source.len(), 10);
        source.read_exact_at(6, &mut buf).unwrap();
        assert_eq!(&buf, b"6789");
        assert_eq!(source.read_at(8, &mut buf).unwrap(), 2);
        assert_eq!(source.read_at(10, &mut buf).unwrap(), 0);
        let error = source.read_exact_at(7, &mut buf).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        assert!(FileByteSource::open(&dir).is_err());
        #[cfg(unix)]
        {
            let link = dir.join("link.bin");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(FileByteSource::open(&link).is_err());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_source_refuses_a_fifo_with_no_writer_at_once_and_a_device() {
        let dir =
            std::env::temp_dir().join(format!("weavon-byte-source-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("pipe");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(FileByteSource::open(&fifo).map(drop).map_err(|e| e.kind()));
        });
        let opened = receiver
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the open of a FIFO with no writer waits");
        assert_eq!(opened, Err(io::ErrorKind::PermissionDenied));
        assert_eq!(
            FileByteSource::open(Path::new("/dev/null"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
