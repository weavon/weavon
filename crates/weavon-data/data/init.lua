-- init.lua runs before each Lua filter, custom reader, and custom writer.
--
-- To use it, save it in the user data directory, which `--version` prints:
--   weavon --print-default-data-file init.lua > DATADIR/init.lua
--
-- A global value that you set here is available in every script. The
-- `pandoc` module is loaded. FORMAT, PANDOC_SCRIPT_FILE,
-- PANDOC_READER_OPTIONS, and PANDOC_WRITER_OPTIONS are nil while this file runs.
--
-- SPDX-License-Identifier: MIT

-- Writes a label and a value to standard error, then returns the value.
-- Example in a filter: function Link(el) return trace('link', el) end
function trace(label, value)
  io.stderr:write(tostring(label), ': ', tostring(value), '\n')
  return value
end
