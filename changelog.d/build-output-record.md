### Fixed

- `weavon build` refuses to replace an output that you changed when the file `.weavon-generated` of the output folder is missing. Before, the build replaced the output. A folder that an earlier version made gets a new record one time, with a notice.
- `weavon build` reports an error when it cannot save the hash of an output during the build.
