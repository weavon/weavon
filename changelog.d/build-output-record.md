### Fixed

- `weavon build` refuses to replace an output that you changed when the file `.weavon-generated` of the output folder is missing. Before, the build replaced the output as if Weavon 0.3.0 made the folder.
- `weavon build` reports an error when it cannot save the hash of an output during the build.
