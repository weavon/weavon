### Added

- New crate `weavon-tex`. It reads TeX input, expands macros, runs assignments and builds boxes and pages with the primitives of TeX and e-TeX. It loads plain TeX and the source of the LaTeX kernel with no reported problem. No other `weavon` crate uses it now.
- `weavon_tex::Limits` limits the steps, the nesting, the input levels, the open groups, the names, the memory and the output of a run. Each step makes the step budget smaller, so each run ends. The memory limit counts macros, token lists, names, open files, fonts, registers, code tables, saved values, boxes and pages. Each job reads the clock at its first step, so a short job also obeys the deadline. The crate reads files only through the `Host` trait, and the files that a TeX program writes stay in memory.
