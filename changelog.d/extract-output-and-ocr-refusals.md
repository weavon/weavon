### Fixed

- `weavon extract -o` and `weavon extract --stream -o` refuse an output below a folder that is a symbolic link, and an output whose last part is `.` or `..`, with exit code 6. Before, they wrote into the target of the link, and `-o new/..` made the folder `new`.
