### Added

- New crate `weavon-tex`. It reads TeX input, expands macros and runs assignments with the primitives of TeX and e-TeX, and it gives each command that builds a box, a list or a page to the caller as a typed event. It loads plain TeX and the source of the LaTeX kernel with no reported problem. The crate does not build boxes or pages, and no other `weavon` crate uses it now.
- `weavon_tex::Limits` limits the steps, the nesting, the input levels, the open groups, the names, the memory and the output of a run. Each step makes the step budget smaller, so each run ends. The crate reads files only through the `Host` trait, and the files that a TeX program writes stay in memory.
