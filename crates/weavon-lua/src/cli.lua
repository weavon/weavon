-- Option values for scripts that use the Pandoc command line interface,
-- and the read-eval-print loop of `pandoc lua`.
--
-- The chunk gets one argument: the table of Rust functions of the prelude.
local native = ...
local pandoc_error = native.pandoc_error
local json = pandoc.json
local function default_options(array)
  local options = {}
  for _, key in ipairs {
    "bibliography",
    "css",
    "epub-fonts",
    "filters",
    "include-after-body",
    "include-before-body",
    "include-in-header",
    "indented-code-classes",
    "metadata-files",
    "number-offset",
    "pdf-engine-opts",
    "request-headers",
    "syntax-definitions",
    "typst-inputs",
  } do options[key] = array {} end
  options["resource-path"] = array { "." }
  options.metadata, options.variables = {}, {}
  options["ascii"] = false
  options["dump-args"] = false
  options["embed-resources"] = false
  options["fail-if-warnings"] = false
  options["file-scope"] = false
  options["html-q-tags"] = false
  options["ignore-args"] = false
  options["incremental"] = false
  options["link-images"] = false
  options["list-of-figures"] = false
  options["list-of-tables"] = false
  options["list-tables"] = false
  options["no-check-certificate"] = false
  options["number-sections"] = false
  options["preserve-tabs"] = false
  options["reference-links"] = false
  options["sandbox"] = false
  options["section-divs"] = false
  options["self-contained"] = false
  options["setext-headers"] = false
  options["standalone"] = false
  options["strip-comments"] = false
  options["table-of-contents"] = false
  options["trace"] = false
  options["cite-method"] = "citeproc"
  options["columns"] = 72.0
  options["default-image-extension"] = ""
  options["identifier-prefix"] = ""
  options["dpi"] = 96.0
  options["email-obfuscation"] = "none"
  options["eol"] = "native"
  options["epub-subdirectory"] = "EPUB"
  options["epub-title-page"] = true
  options["figure-caption-position"] = "below"
  options["ipynb-output"] = "IpynbOutputBest"
  options["math-method"] = "mathml"
  options["reference-location"] = "end-of-document"
  options["shift-heading-level-by"] = 0.0
  options["split-level"] = 1.0
  options["syntax-highlighting"] = "default"
  options["tab-stop"] = 4.0
  options["table-caption-position"] = "above"
  options["toc-depth"] = 3.0
  options["top-level-division"] = "top-level-default"
  options["track-changes"] = "accept-changes"
  options["verbosity"] = "WARNING"
  options["wrap"] = "wrap-auto"
  return options
end

local aliases = {
  f='from', r='from', reader='from', t='to', w='to', writer='to', o='output',
  s='standalone', N='number-sections', i='incremental', V='variable', M='metadata',
  H='include-in-header', B='include-before-body', A='include-after-body',
  F='filter', L='lua-filter', c='css', p='preserve-tabs', C='citeproc',
  toc='table-of-contents', lof='list-of-figures', lot='list-of-tables',
  ['epub-chapter-level']='split-level', ['id-prefix']='identifier-prefix',
}
local names = {
  output='output-file', ['reference-doc']='reference-doc', template='template',
  from='from', to='to', ['metadata-file']='metadata-files', ['pdf-engine-opt']='pdf-engine-opts',
  ['epub-embed-font']='epub-fonts', ['syntax-definition']='syntax-definitions',
}
local choices = {
  wrap={auto='wrap-auto', none='wrap-none', preserve='wrap-preserve'},
  ['track-changes']={accept='accept-changes', reject='reject-changes', all='all-changes'},
  ['reference-location']={block='end-of-block', section='end-of-section', document='end-of-document'},
  ['top-level-division']={part='top-level-part', chapter='top-level-chapter',
    section='top-level-section', default='top-level-default'},
  ['ipynb-output']={all='IpynbOutputAll', best='IpynbOutputBest', none='IpynbOutputNone'},
}

local function parse_error(message)
  error(pandoc_error('Cannot process info option: OptError (PandocOptionError ' .. json.encode(message) .. ')'), 0)
end

local function add(values, value)
  values[#values + 1] = value
end

local function pair(text, missing)
  local key, value = text:match('^([^:=]+)[:=](.*)$')
  return key or text, value or missing
end

local json_array_mt = { __name = 'HsLua JSON array' }
local cli = {}
cli.default_options = default_options(function(items) return setmetatable(items, json_array_mt) end)

function cli.parse_options(args)
  if type(args) ~= 'table' then error(pandoc_error('table expected, got ' .. type(args)), 0) end
  local options = default_options(pandoc.List)
  local inputs = pandoc.List()
  local index, positional = 1, false
  while index <= #args do
    local arg = args[index]
    if type(arg) == 'number' then arg = tostring(arg) end
    if type(arg) ~= 'string' then
      error('string expected, got ' .. type(arg)
        .. '\n\twhile retrieving index ' .. index
        .. '\n\twhile retrieving list'
        .. '\n\twhile retrieving function argument args'
        .. '\n\twhile retrieving arguments for function parse_options', 0)
    end
    if positional or arg == '-' or arg:sub(1, 1) ~= '-' then
      add(inputs, arg)
    elseif arg == '--' then
      positional = true
    else
      local flag, attached
      if arg:sub(1, 2) == '--' then
        flag, attached = arg:match('^%-%-([^=]+)=(.*)$')
        flag = flag or arg:sub(3)
      else
        flag = arg:sub(2, 2)
        if #arg > 2 then attached = arg:sub(3) end
      end
      local original = flag
      flag = aliases[flag] or flag
      local key = names[flag] or flag
      local current = options[key]
      local function value()
        if attached ~= nil then return attached end
        index = index + 1
        if type(args[index]) ~= 'string' then
          parse_error('option `' .. arg .. "' requires an argument\nTry  --help for more information.")
        end
        return args[index]
      end
      if flag == 'help' or flag == 'h' then
        error(pandoc_error('Cannot process info option: Help'), 0)
      elseif flag == 'version' or flag == 'v' then
        error(pandoc_error('Cannot process info option: Version'), 0)
      elseif flag == 'quiet' or flag == 'verbose' then
        options.verbosity = flag == 'quiet' and 'ERROR' or 'INFO'
      elseif flag == 'filter' or flag == 'lua-filter' then
        local kind = flag == 'filter' and 'json' or 'lua'
        add(options.filters, { path=value(), type=kind })
      elseif flag == 'variable' or flag == 'metadata' then
        local field, text = pair(value(), 'true')
        if flag == 'variable' then
          local previous = options.variables[field]
          if type(previous) == 'table' then
            add(previous, text)
          elseif previous ~= nil then
            local list = pandoc.List()
            add(list, previous)
            add(list, text)
            options.variables[field] = list
          else
            options.variables[field] = text
          end
        else
          local kind, item = 'MetaString', text
          if text == 'true' or text == 'false' then kind, item = 'MetaBool', text == 'true' end
          options.metadata[field] = { t=kind, c=item }
        end
      elseif flag == 'resource-path' then
        local paths = pandoc.List()
        local sep = pandoc.path.search_path_separator
        for path in (value() .. sep):gmatch('(.-)' .. sep) do add(paths, path == '' and '.' or path) end
        for _, path in ipairs(current) do add(paths, path) end
        options[key] = paths
      elseif flag == 'markdown-headings' then
        options['setext-headers'] = value() == 'setext'
      elseif flag == 'number-offset' or flag == 'indented-code-classes' then
        for item in value():gmatch('[^,]+') do
          if flag == 'number-offset' then
            local number = math.tointeger(tonumber(item))
            if not number then parse_error('Argument of --number-offset must be a list of integers') end
            options['number-sections'] = true
            item = number
          end
          add(current, item)
        end
      elseif flag == 'natbib' or flag == 'biblatex' then
        options['cite-method'] = flag
      elseif flag == 'citeproc' then
        add(options.filters, {type='citeproc'})
      elseif flag == 'no-highlight' then
        options['syntax-highlighting'] = 'none'
      elseif type(current) == 'boolean' and attached == nil then
        options[key] = true
      elseif type(current) == 'number' then
        local number = math.tointeger(tonumber(value()))
        if not number or (number < 1 and key ~= 'shift-heading-level-by') then
          parse_error('Argument of --' .. key .. ' must be a number greater than 0')
        end
        options[key] = number + 0.0
      elseif choices[key] then
        local choice = choices[key][value()]
        if not choice then parse_error('Invalid argument for --' .. key) end
        options[key] = choice
      elseif type(current) == 'table' and key ~= 'variables' and key ~= 'filters' then
        add(current, value())
      elseif names[flag] or type(current) == 'string' then
        options[key] = value()
      else
        local prefix = arg:sub(1, 2) == '--' and '--' or '-'
        parse_error('Unknown option ' .. prefix .. original .. '.\nTry  --help for more information.')
      end
    end
    index = index + 1
  end
  if #inputs ~= 0 then options['input-files'] = inputs end
  return options
end
--
-- `pandoc.cli.repl`: the behaviour comes from black-box probes of Pandoc
-- 3.14 with input on a pipe. Each line is first an expression (`return `
-- and the line), then a statement. A statement that ends early (Lua says
-- `<eof>`) reads more lines; an empty line or the end of the input stops
-- it with "Multiline input aborted". An empty line alone ends the REPL.
-- The global `print` writes the results and the error messages. A runtime
-- error has a traceback, as the standalone Lua interpreter gives it. A
-- table `env` gets each global and is the environment of the input. The
-- function returns the results of the last input at the end of the input,
-- or one nil when it ran no line.
--
-- The REPL reads `io.stdin`, so restricted mode, which has no `io`, has no
-- REPL. A blocking read is not a Lua instruction, so the deadline and the
-- instruction limit stop the REPL between two lines.
local io_lib, debug_lib = io, debug
local load, xpcall, tostring, type, error = load, xpcall, tostring, type, error
local pack, unpack = table.pack, table.unpack
local globals = _ENV

local function lines_of(text)
  local lines = {}
  for line in (text .. '\n'):gmatch('(.-)\n') do lines[#lines + 1] = line end
  return lines
end

-- Removes the frames of Weavon's own Lua code, as `native.traceback` of
-- `module.rs` does: a frame of the chunk `[weavon]`, the C frame that
-- calls it, and the tail-call marker after it.
local function without_own_frames(lines)
  local function own(line) return line ~= nil and line:sub(1, 10) == '\t[weavon]:' end
  local kept = {}
  for index, line in ipairs(lines) do
    local drop = own(line)
      or (own(lines[index - 1]) and line == '\t(...tail calls...)')
      or (line:sub(1, 6) == '\t[C]: ' and own(lines[index + 1]))
    if not drop then kept[#kept + 1] = line end
  end
  return kept
end

local function slice(lines, first, last)
  local result = {}
  for index = first, last do result[#result + 1] = lines[index] end
  return result
end

-- Returns the message and the traceback of an error of an input. Pandoc
-- calls the input from C, so the call (`xpcall` and the REPL itself) shows
-- as two C frames.
local function traceback(err)
  local message = tostring(err)
  if not debug_lib then return message end
  -- Level 1 is this function, level 2 the message handler and level 3
  -- the function that raised the error. As in Pandoc, the traceback starts
  -- at the level above that function.
  local lines = lines_of(debug_lib.traceback(message, 4))
  local first = #lines_of(message) + 2
  local header = slice(lines, 1, first - 1)
  local frames = slice(lines, first, #lines)
  -- The level of the `xpcall` of the REPL.
  local call = 3
  while true do
    local info = debug_lib.getinfo(call, 'f')
    if info == nil then call = nil break end
    if info.func == xpcall then break end
    call = call + 1
  end
  local skipped = false
  for _, line in ipairs(frames) do skipped = skipped or line:find('^\t%.%.%.\t%(skipping') ~= nil end
  local result
  if call == nil or skipped then
    result = without_own_frames(frames)
  else
    -- The frame of level `n` is `frames[n - 3]`.
    result = without_own_frames(slice(frames, 1, call - 4))
    result[#result + 1] = '\t[C]: in ?'
    result[#result + 1] = "\t[C]: in function 'pandoc.cli.repl'"
    for _, line in ipairs(without_own_frames(slice(frames, call - 1, #frames))) do
      result[#result + 1] = line
    end
  end
  return table.concat(header, '\n') .. '\n' .. table.concat(result, '\n')
end

local function handler(err)
  local text = traceback(err)
  return text
end

function cli.repl(...)
  local env = ...
  if env ~= nil and type(env) ~= 'table' then
    error('table expected, got ' .. pandoc.utils.type(env)
      .. '\n\twhile retrieving function argument env'
      .. '\n\twhile retrieving arguments for function repl', 0)
  end
  if not io_lib then error('pandoc.cli.repl needs the io library of full mode', 2) end
  if env then
    for key, value in pairs(globals) do env[key] = value end
  else
    env = globals
  end
  local _, terminal = native.call('repl_terminal')
  native.call('repl_banner')
  local function read(prompt)
    if terminal then
      io_lib.stdout:write(prompt)
      io_lib.stdout:flush()
    end
    return io_lib.stdin:read('l')
  end
  local results = pack(nil)
  while true do
    local line = read('> ')
    if line == nil or line == '' then break end
    local chunk = load('return ' .. line, '=stdin', 't', env)
    local source = line
    while not chunk do
      local loaded, message = load(source, '=stdin', 't', env)
      if loaded then
        chunk = loaded
      elseif message:sub(-5) ~= '<eof>' then
        print(message)
        break
      else
        local more = read('>> ')
        if more == nil or more == '' then
          print('Multiline input aborted')
          break
        end
        source = source .. '\n' .. more
      end
    end
    results = pack()
    if chunk then
      local outcome = pack(xpcall(chunk, handler))
      if outcome[1] then
        results = pack(unpack(outcome, 2, outcome.n))
        if results.n > 0 then print(unpack(results, 1, results.n)) end
      else
        print(outcome[2])
      end
    end
  end
  return unpack(results, 1, results.n)
end
return cli
