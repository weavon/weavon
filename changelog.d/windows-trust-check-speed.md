### Fixed

- Run the owner check of `weavon trust` on Windows with no PowerShell module search, so a Weavon run with this check no longer waits for that search. The wait was longest when Weavon ran with only `PATH` and `LOCALAPPDATA` set.
