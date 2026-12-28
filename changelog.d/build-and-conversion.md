### Fixed

- Leave other builds' temporary files alone when the file system does not support locks.
- Keep the previous output on Windows when a build cannot replace it.
- Detect conflicting Windows output paths across drive and network path spellings.
- Report an error when a conversion or build worker cannot start.
- Keep the original bytes of Unix input and output file names, including names outside UTF-8.
- Stop counting completed requests in the server's in-flight gauge while a connection drains.
