### Added

- New crate `weavon-cos`. It reads the objects of a PDF file through a `ByteSource` and reads only the bytes that a request needs, so a reader can open one page of a large file without the full file in memory. It reads cross-reference tables, cross-reference streams, hybrid files, object streams, and the page tree, and each read stops at a limit of `CosLimits`. Its incremental writer adds the changed objects and a new cross-reference section after the original bytes, then reads the result again and checks each change before it returns the output.
