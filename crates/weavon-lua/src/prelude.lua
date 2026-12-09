-- The Lua part of the `pandoc` module of Weavon.
--
-- The chunk gets one argument: the table of Rust functions. Each Rust
-- function of `native.call` returns `true` and its results, or `false` and
-- an error message. The Lua wrapper raises the message as a string, because
-- a script must get a string and `mlua` raises a userdata value.
--
-- The list functions are a port of `cbits/listmod.c` of `hslua-list` 1.1.4
-- (MIT). The index functions of the objects are a port of `cbits/hslobj.c`
-- of `hslua-objectorientation` 2.5.0 (MIT).
local native = ...
local call = native.call
local c_wrap, c_slot_wrap, pandoc_error = native.c_wrap, native.c_slot_wrap, native.pandoc_error
local error, type, rawget, rawset, rawequal, select, tostring, setmetatable, getmetatable =
  error, type, rawget, rawset, rawequal, select, tostring, setmetatable, getmetatable
local next, pairs, ipairs = next, pairs, ipairs
local math_type, string_format = math.type, string.format

-- Returns a C function that runs the Rust operation `op`.
local function operation(op)
  return c_wrap(call, op)
end

local typename = operation('typename')
local cache = operation('cache')
local userdata_name = operation('userdata_name')

local protected_names = {}

local function typed_name(value)
  if type(value) == 'userdata' then
    local name = userdata_name(value)
    if protected_names[name] then return name end
  end
end

-- The name of the type of a value, as `luaL_typeerror` shows it.
local function described(value)
  local name = typename(value) or typed_name(value)
  if name then return name end
  local mt = getmetatable(value)
  if type(mt) == 'table' and type(rawget(mt, '__name')) == 'string' then
    return rawget(mt, '__name')
  end
  return type(value)
end

local function argerror(position, name, message)
  error(string_format("bad argument #%d to '%s' (%s)", position, name, message), 0)
end

local function checktable(value, position, name)
  if type(value) ~= 'table' then
    argerror(position, name, 'table expected, got ' .. described(value))
  end
end

local function checkcallable(value, position, name)
  if type(value) == 'function' then return end
  local mt = getmetatable(value)
  if type(mt) == 'table' and rawget(mt, '__call') ~= nil then return end
  argerror(position, name, 'function expected, got ' .. described(value))
end

local function optinteger(value, default, position, name)
  if value == nil then return default end
  if math_type(value) == 'integer' then return value end
  local number = math.tointeger(value)
  if number == nil then
    if type(value) == 'number' then
      argerror(position, name, 'number has no integer representation')
    end
    argerror(position, name, 'number expected, got ' .. described(value))
  end
  return number
end

local function posrelat(pos, len)
  if pos >= 0 then return pos end
  if -pos > len then return 0 end
  return len + pos + 1
end

--
-- List
--
-- `prefix` is the start of each function name in the message of a bad
-- argument: Lua finds the functions of `pandoc.List` in the table of
-- loaded modules and shows the full name.
local function new_list_metatable(name, prefix)
  local P = prefix or ''
  local List = { __name = name }
  List.__index = List

  function List.new(mt, items, state, control)
    if items == nil then
      items = {}
    elseif type(items) == 'function' then
      local result, i = {}, 0
      repeat
        control = items(state, control)
        i = i + 1
        rawset(result, i, control)
      until control == nil
      items = result
    else
      checktable(items, 2, P .. 'new')
    end
    return setmetatable(items, mt)
  end

  function List.at(list, index, default)
    index = optinteger(index, nil, 2, P .. 'at')
    if index == nil then argerror(2, P .. 'at', 'number expected, got no value') end
    local len = #list
    if index < -len or index > len then return default end
    if index < 0 then index = len + index + 1 end
    local value = rawget(list, index)
    if value == nil then return default end
    return value
  end

  function List.clone(list)
    checktable(list, 1, P .. 'clone')
    local result = setmetatable({}, getmetatable(list))
    for i = 1, #list do result[i] = list[i] end
    return result
  end

  function List.__concat(first, second)
    checktable(first, 1, P .. '__concat')
    checktable(second, 2, P .. '__concat')
    local len = #first
    local result = setmetatable({}, getmetatable(first))
    for i = 1, len do result[i] = first[i] end
    for i = 1, #second do result[len + i] = second[i] end
    return result
  end

  function List.__eq(first, second)
    local mt1, mt2 = getmetatable(first), getmetatable(second)
    if not (mt1 and mt2 and rawequal(mt1, mt2)) then return false end
    local len = #first
    if len ~= #second then return false end
    for i = 1, len do
      if first[i] ~= second[i] then return false end
    end
    return true
  end

  function List.extend(list, other)
    checktable(list, 1, P .. 'extend')
    checktable(other, 2, P .. 'extend')
    local len = #list
    for i = 1, #other do list[len + i] = other[i] end
    return list
  end

  function List.filter(list, predicate)
    checktable(list, 1, P .. 'filter')
    checkcallable(predicate, 2, P .. 'filter')
    local result = setmetatable({}, getmetatable(list) or native.metatables.List)
    local count = 0
    for i = 1, #list do
      if predicate(list[i], i) then
        count = count + 1
        result[count] = list[i]
      end
    end
    return result
  end

  function List.find(list, needle, init)
    checktable(list, 1, P .. 'find')
    local len = #list
    for i = posrelat(optinteger(init, 1, 3, P .. 'find'), len), len do
      local item = list[i]
      if needle == item then return item, i end
    end
    return nil
  end

  function List.find_if(list, predicate, init)
    checktable(list, 1, P .. 'find_if')
    checkcallable(predicate, 2, P .. 'find_if')
    local len = #list
    for i = posrelat(optinteger(init, 1, 3, P .. 'find_if'), len), len do
      if predicate(list[i], i) then return list[i], i end
    end
    return nil
  end

  function List.includes(list, needle, init)
    return (List.find(list, needle, init)) and true or false
  end

  function List.iter(list, step, start)
    checktable(list, 1, P .. 'iter')
    step = optinteger(step, 1, 2, P .. 'iter')
    local len = #list
    local i = optinteger(start, (step > 0 or len <= 0) and 1 or len, 3, P .. 'iter')
    if step == 0 then error('List.iter: step size must not be 0', 0) end
    return function()
      local item = list[i]
      i = i + step
      return item
    end
  end

  function List.map(list, fn)
    checktable(list, 1, P .. 'map')
    checkcallable(fn, 2, P .. 'map')
    local result = setmetatable({}, native.metatables.List)
    for i = 1, #list do result[i] = fn(list[i], i) end
    return result
  end

  function List.__tostring(list)
    local parts = {}
    for i = 1, #list do parts[i] = tostring(list[i]) end
    local mt = getmetatable(list)
    local prefix = (mt and rawget(mt, '__name') ~= nil) and (tostring(rawget(mt, '__name')) .. ' ') or ''
    return prefix .. '{' .. table.concat(parts, ', ') .. '}'
  end

  List.insert = table.insert
  List.remove = table.remove
  List.sort = table.sort
  return List
end

local List = new_list_metatable('List', 'pandoc.List.')
setmetatable(List, { __call = List.new })

local function new_element_list_metatable(name)
  local mt = new_list_metatable(name)
  mt.walk = c_wrap(call, 'list_walk', name)
  mt.clone = c_wrap(call, 'list_clone', name)
  mt.__tostring = c_wrap(call, 'list_show', name)
  mt.__tojson = c_wrap(call, 'json', 'list_tojson', name)
  return mt
end

native.metatables.List = List
native.metatables['ZipEntry list'] = new_list_metatable('ZipEntry list')
native.metatables.Inlines = new_element_list_metatable('Inlines')
native.metatables.Blocks = new_element_list_metatable('Blocks')
native.metatables.Meta = { __name = 'Meta' }
native.metatables.CommonStateInterface = { __name = 'CommonStateInterface' }

--
-- Objects
--
local TYPES = native.types
for type_name, spec in pairs(TYPES) do
  protected_names[type_name] = true
  local methods = {}
  for _, name in ipairs(spec.method_names) do
    methods[name] = c_wrap(call, 'method', type_name, name)
  end
  spec.methods = methods
end
protected_names.AttributeList = true
protected_names.Version = true

local get = operation('get')
local attributes = operation('attributes')
local version = operation('version')

local function version_must_be_at_least(self, minimum, message)
  if version('compare', self, minimum) < 0 then
    message = message or 'expected version %s or newer, got %s'
    error(string_format(message, tostring(version('new', minimum)), tostring(self)), 0)
  end
end

local metamethods = {}

function metamethods.__index(self, key)
  local type_name = typename(self)
  if type_name == 'AttributeList' then return attributes('index', self, key) end
  if type_name == 'Version' then
    if key == 'must_be_at_least' then return version_must_be_at_least end
    return version('index', self, key)
  end
  local cached = cache(self)
  local value = rawget(cached, key)
  if value ~= nil then return value end
  local spec = TYPES[type_name]
  if spec.getters[key] then
    value = get(self, key)
    if value ~= nil then rawset(cached, key, value) end
    return value
  end
  local alias = spec.aliases[key]
  if alias then
    local object = self
    for i = 1, #alias do
      object = object[alias[i]]
      if object == nil then break end
    end
    return object
  end
  return spec.methods[key]
end

function metamethods.__newindex(self, key, value)
  local type_name = typename(self)
  if type_name == 'AttributeList' then return attributes('newindex', self, key, value) end
  if type_name == 'Version' then
    if type(key) == 'number' then return version('set', self, key, value) end
    error('Cannot set unknown property.', 0)
  end
  local spec = TYPES[type_name]
  local alias = spec.aliases[key]
  if alias then
    local object = self
    for i = 1, #alias - 1 do object = object[alias[i]] end
    if object == nil then error('attempt to index a nil value', 0) end
    object[alias[#alias]] = value
    return
  end
  if spec.setters[key] then
    rawset(cache(self), key, value)
    return
  end
  if spec.readonly[key] then
    error("'" .. key .. "' is a read-only property.", 0)
  end
  error('Cannot set unknown property.', 0)
end

local concat = operation('concat')

metamethods.__eq = operation('eq')
metamethods.__tostring = operation('tostring')

function metamethods.__concat(first, second)
  if typename(first) ~= 'Pandoc' and typename(second) ~= 'Pandoc' then
    local bad = (type(first) == 'string' or type(first) == 'number') and second or first
    error('attempt to concatenate a ' .. described(bad) .. ' value', 2)
  end
  return concat(first, second)
end

function metamethods.__len(self)
  local type_name = typename(self)
  if type_name == 'AttributeList' then return attributes('len', self) end
  if type_name == 'Version' then return version('len', self) end
  error('attempt to get length of a ' .. type_name .. ' value', 2)
end

function metamethods.__pairs(self)
  local type_name = typename(self)
  local items
  if type_name == 'AttributeList' then
    items = attributes('pairs', self)
    local i = 0
    return function()
      i = i + 1
      local item = items[i]
      if item then return item[1], item[2] end
    end
  elseif type_name == 'Version' then
    items = version('list', self)
    local i = 0
    return function()
      i = i + 1
      if items[i] ~= nil then return i, items[i] end
    end
  end
  -- The properties in the order of their names, then the methods. An
  -- element lists only the properties of its tag.
  local spec = TYPES[type_name]
  local element = type_name == 'Inline' or type_name == 'Block'
  local names, keys, values = {}, {}, {}
  for name in pairs(spec.getters) do names[#names + 1] = name end
  table.sort(names)
  for _, name in ipairs(names) do
    local value = self[name]
    if value ~= nil or not element then
      keys[#keys + 1] = name
      values[#keys] = value
    end
  end
  local methods = {}
  for _, name in ipairs(spec.method_names) do methods[#methods + 1] = name end
  table.sort(methods)
  for _, name in ipairs(methods) do
    keys[#keys + 1] = name
    values[#keys] = spec.methods[name]
  end
  local i = 0
  return function()
    i = i + 1
    if keys[i] ~= nil then return keys[i], values[i] end
  end, self, nil
end

local function compare(first, second, accept)
  if typename(first) ~= 'Version' and typename(second) ~= 'Version' then
    local a, b = described(first), described(second)
    if a == b then
      error('attempt to compare two ' .. a .. ' values', 3)
    end
    error('attempt to compare ' .. a .. ' with ' .. b, 3)
  end
  return accept(version('compare', first, second))
end

function metamethods.__lt(first, second)
  return compare(first, second, function(order) return order < 0 end)
end

function metamethods.__le(first, second)
  return compare(first, second, function(order) return order <= 0 end)
end

native.metamethods = metamethods

--
-- The module `pandoc`
--
local pandoc = {}
for _, name in ipairs(native.constructors) do
  pandoc[name] = c_wrap(call, 'construct', name)
end
for _, name in ipairs(native.constants) do
  pandoc[name] = name
end
pandoc.List = List

-- The tables `pandoc.Block` and `pandoc.Inline`: each has a table of the
-- constructors of its kind, with new functions, as in Pandoc.
local INLINE_KINDS = {
  'Cite', 'Code', 'Emph', 'Image', 'LineBreak', 'Link', 'Math', 'Note', 'Quoted', 'RawInline',
  'SmallCaps', 'SoftBreak', 'Space', 'Span', 'Str', 'Strikeout', 'Strong', 'Subscript',
  'Superscript', 'Underline',
}
local BLOCK_KINDS = {
  'BlockQuote', 'BulletList', 'CodeBlock', 'DefinitionList', 'Div', 'Figure', 'Header',
  'HorizontalRule', 'LineBlock', 'OrderedList', 'Para', 'Plain', 'RawBlock', 'Table',
}
for kind, names in pairs { Inline = INLINE_KINDS, Block = BLOCK_KINDS } do
  local constructors = {}
  for _, name in ipairs(names) do
    constructors[name] = c_wrap(call, 'construct', name)
  end
  pandoc[kind] = { constructor = constructors }
end

local function type_of(value)
  local name = typename(value) or typed_name(value)
  if name then return name end
  local mt = getmetatable(value)
  if type(mt) == 'table' then
    local mt_name = rawget(mt, '__name')
    if type(mt_name) == 'string' then return mt_name end
  end
  return type(value)
end

pandoc.walk_block = c_wrap(call, 'walk', 'Block')
pandoc.walk_inline = c_wrap(call, 'walk', 'Inline')

local new_version = c_wrap(call, 'version', 'construct')

pandoc.utils = {
  stringify = operation('stringify'),
  type = type_of,
  equals = function(first, second) return first == second end,
  Version = new_version,
}
pandoc.types = { Version = new_version }

local function missing(name)
  return name .. ' is not implemented in Weavon'
end

local function missing_function(name)
  return function() error(missing(name), 2) end
end

for _, name in ipairs { 'blocks_to_inlines', 'make_sections', 'normalize_date', 'sha1', 'to_roman_numeral' } do
  pandoc.utils[name] = c_wrap(call, 'utils', name)
end
pandoc.sha1 = pandoc.utils.sha1

-- `pandoc.path` and `pandoc.text`: ports of `hslua-module-path` 1.2.0 and
-- `hslua-module-text` 1.2.0 (MIT).
local function module_of(op, names)
  local module = {}
  for _, name in ipairs(names) do
    module[name] = c_wrap(call, op, name)
  end
  return module
end
pandoc.path = module_of('path', {
  'directory', 'filename', 'is_absolute', 'is_relative', 'join', 'make_relative', 'normalize',
  'split', 'split_extension', 'split_search_path',
})
pandoc.path.separator = '/'
pandoc.path.search_path_separator = ':'
function pandoc.path.treat_strings_as_paths()
  local string_mt = getmetatable('')
  string_mt.__add = c_wrap(call, 'path', 'add_extension')
  string_mt.__div = c_wrap(call, 'path', 'combine')
  for _, name in ipairs {
    'directory', 'filename', 'is_absolute', 'is_relative', 'normalize', 'split',
    'split_extension', 'split_search_path',
  } do
    string[name] = pandoc.path[name]
  end
end
-- `pandoc.system`: restricted mode has only the fields. In full mode Rust
-- calls `native.system_functions` with the function that runs each
-- operation of `system.rs` with the host.
local function system_os()
  local os_name, arch = native.os, native.arch
  return os_name, arch
end
pandoc.system = {}
pandoc.system.os, pandoc.system.arch = system_os()
local function refused(name)
  return function() error(name .. ' needs the system functions of full mode', 2) end
end
pandoc.pipe = refused('pandoc.pipe')
pandoc.path.exists = refused('pandoc.path.exists')
-- Mutable slots for scoped Rust callbacks updated on each `in_scope` call.
-- Defining the Lua wrappers once ensures scripts that cache `local read = pandoc.read`,
-- `local write = pandoc.write`, `local w = warn`, or `pandoc.system.*` at load time
-- never invoke a destructed scoped callback on a later `Reader`/`Writer`/`Template` call.
local slots = {}
local active_report
local document_installed = false
local warn_installed = false
local convert_installed = false
local system_installed = false

-- `warn` of Lua, which Pandoc also reports as a scripting warning at the
-- position of the caller. `@on` and `@off` turn the text `Lua warning: ...`
-- of Lua itself on and off; a control message gives no report.
function native.install_warn(report)
  active_report = report
  if warn_installed then return end
  warn_installed = true
  local select, type, concat, on = select, type, table.concat, false
  function warn(...)
    local count = select('#', ...)
    for index = 1, math.max(count, 1) do
      local kind = index <= count and type((select(index, ...))) or 'no value'
      if kind ~= 'string' and kind ~= 'number' then
        error(("bad argument #%d to 'warn' (string expected, got %s)"):format(index, kind), 2)
      end
    end
    local message = concat({ ... })
    if count == 1 and message:sub(1, 1) == '@' then
      if message == '@on' then on = true elseif message == '@off' then on = false end
    else
      active_report(message, on)
    end
  end
end
function native.convert_functions(read, write, readers, writers)
  slots.read = read
  slots.write = write
  pandoc.readers = readers
  pandoc.writers = writers
  if convert_installed then return end
  convert_installed = true
  pandoc.read = c_slot_wrap(slots, 'read')
  pandoc.write = c_slot_wrap(slots, 'write')
end
function native.document_functions(citeproc, compile_template)
  slots.citeproc = citeproc
  slots.compile = compile_template
  if document_installed then return end
  document_installed = true
  pandoc.utils.citeproc = c_slot_wrap(slots, 'citeproc')
  pandoc.template.compile = c_slot_wrap(slots, 'compile')
end
function native.system_functions(system_call)
  slots.system = system_call
  if system_installed then return end
  system_installed = true
  local system = pandoc.system
  local pack, unpack, select, type, setmetatable = table.pack, table.unpack, select, type, setmetatable
  local function op(name) return c_slot_wrap(slots, 'system', name) end
  local filepath_list = {}
  for key, value in pairs(pandoc.List) do filepath_list[key] = value end
  filepath_list.__name = 'FilePath list'
  filepath_list.__index = filepath_list
  for _, name in ipairs {
    'command', 'copy', 'cputime', 'environment', 'get_working_directory', 'make_directory',
    'read_file', 'remove', 'remove_directory', 'rename', 'times', 'write_file',
  } do
    system[name] = op(name)
  end
  local list_directory, xdg = op('list_directory'), op('xdg')
  function system.list_directory(...) return setmetatable(list_directory(...), filepath_list) end
  function system.xdg(...)
    local result = xdg(...)
    if type(result) == 'table' then setmetatable(result, filepath_list) end
    return result
  end
  local set_directory, remove_tree = op('set_working_directory'), op('remove_tree')
  local enter_directory, enter_environment = op('with_working_directory'), op('with_environment')
  local leave_environment, make_temporary = op('leave_environment'), op('with_temporary_directory')
  -- Runs `callback` and then `restore`, also after an error of the callback.
  local function finally(restore, callback, ...)
    local results = pack(pcall(callback, ...))
    restore()
    if not results[1] then error(pandoc_error(tostring(results[2])), 0) end
    return unpack(results, 2, results.n)
  end
  function system.with_working_directory(...)
    local old = enter_directory(...)
    local directory, callback = ...
    return finally(function() set_directory(old) end, callback, directory)
  end
  -- Pandoc changes the environment of its process; Weavon keeps the
  -- replacement in Rust (`os.rs`). While it is active, `os.getenv` reads it,
  -- and `io.popen` and `os.execute` give it to the shell.
  local getenv_of = op('getenv')
  local shell_command = op('shell_command')
  local stock_popen, stock_execute = io.popen, os.execute
  local replaced_getenv = native.make_getenv(getenv_of)
  -- `shell_command` gives nil on Windows: `cmd.exe` reads quotes, `&`, `|`
  -- and `%NAME%` in the command text, so the environment cannot go there.
  -- Then `run_shell` gives the environment to the process. `io.popen`
  -- gives a file of the output in a temporary file, or a file whose
  -- contents go to the command when the file closes.
  local run_shell = op('run_shell')
  local function shell_file(command, mode)
    local writing = mode == 'w'
    local name = os.tmpname()
    local file, status
    if writing then
      file = assert(io.open(name, 'w'))
    else
      local ok, kind, code, output = run_shell(command, nil, true)
      status = pack(ok, kind, code)
      local out = assert(io.open(name, 'wb'))
      out:write(output)
      out:close()
      file = assert(io.open(name, 'r'))
    end
    local function finish()
      if not file then error('attempt to use a closed file', 2) end
      file:close()
      file = nil
      if writing then
        local saved = assert(io.open(name, 'rb'))
        local input = saved:read('a')
        saved:close()
        local ok, kind, code = run_shell(command, input, false)
        status = pack(ok, kind, code)
      end
      os.remove(name)
      return unpack(status, 1, status.n)
    end
    return setmetatable({}, {
      __name = 'FILE*',
      __index = function(_, key)
        if key == 'close' then return function() return finish() end end
        if not file then error('attempt to use a closed file', 2) end
        local method = file[key]
        if type(method) ~= 'function' then return method end
        return function(self, ...)
          local results = pack(method(file, ...))
          if results[1] == file then results[1] = self end
          return unpack(results, 1, results.n)
        end
      end,
      __close = function() if file then finish() end end,
      __gc = function() if file then finish() end end,
      __tostring = function() return file and tostring(file) or 'file (closed)' end,
    })
  end
  local function replaced_popen(command, mode, ...)
    if type(command) ~= 'string' then return stock_popen(command, mode, ...) end
    local wrapped = shell_command(command)
    if wrapped then return stock_popen(wrapped, mode, ...) end
    if mode ~= nil and mode ~= 'r' and mode ~= 'w' then
      -- The error of the library for the mode, before any command runs.
      return stock_popen(command, mode, ...)
    end
    return shell_file(command, mode)
  end
  local function replaced_execute(...)
    local command = ...
    if type(command) ~= 'string' then return stock_execute(...) end
    local wrapped = shell_command(command)
    if wrapped then return stock_execute(wrapped) end
    local ok, kind, code = run_shell(command, nil, false)
    return ok, kind, code
  end
  function system.with_environment(...)
    enter_environment(...)
    local _, callback = ...
    local outer_getenv, outer_popen, outer_execute = os.getenv, io.popen, os.execute
    os.getenv, io.popen, os.execute = replaced_getenv, replaced_popen, replaced_execute
    return finally(function()
      leave_environment()
      os.getenv, io.popen, os.execute = outer_getenv, outer_popen, outer_execute
    end, callback)
  end
  function system.with_temporary_directory(...)
    local directory = make_temporary(...)
    local callback = select(select('#', ...) < 3 and 2 or 3, ...)
    return finally(function() remove_tree(directory) end, callback, directory)
  end
  pandoc.path.exists = op('exists')
  local pipe_error = {
    __name = 'pandoc pipe error',
    __tostring = function(e)
      local output = e.output == '' and '<no output>' or e.output
      return 'Error running ' .. e.command .. ' (error code ' .. e.error_code .. '): ' .. output
    end,
  }
  local run_pipe = op('pipe')
  function pandoc.pipe(...)
    local command = ...
    local code, output = run_pipe(...)
    if code then
      error(setmetatable({ command = command, error_code = code, output = output }, pipe_error), 0)
    end
    return output
  end
end
function native.host_functions(host)
  slots.host = host
end

local function host_op(module, name)
  return c_slot_wrap(slots, 'host', module, name)
end

local function pure_op(module, name)
  return c_wrap(call, module, name)
end

local function operations(op, module, names)
  local result = {}
  for _, name in ipairs(names) do result[name] = op(module, name) end
  return result
end

local function typed(name, spec)
  local op = spec.host and host_op or pure_op
  local module = spec.module
  local methods = operations(op, module, spec.methods or {})
  local get = op(module, 'get')
  local index = spec.methods and function(self, key) return methods[key] or get(self, key) end or get
  local mt = {
    __index = index,
    __newindex = op(module, 'set'),
    __tostring = op(module, 'tostring'),
  }
  function mt.__pairs(self)
    local index = 0
    return function()
      index = index + 1
      local key = spec.pairs_order and spec.pairs_order[index]
      if key ~= nil then return key, mt.__index(self, key) end
    end
  end
  for _, key in ipairs(spec.ops or {}) do mt[key] = op(module, key) end
  native.typed[name] = mt
  protected_names[name] = true
end

local options_keys = pure_op('options', 'keys')
for _, name in ipairs { 'ReaderOptions', 'ReaderOptions (read-only)', 'WriterOptions' } do
  typed(name, { module = 'options' })
  local mt = native.typed[name]
  function mt.__pairs(self)
    local names, index = options_keys(self), 0
    return function()
      index = index + 1
      local key = names[index]
      if key then return key, self[key] end
    end
  end
end
pandoc.ReaderOptions = pure_op('options', 'ReaderOptions')
pandoc.WriterOptions = pure_op('options', 'WriterOptions')

local doc_methods = {
  'before_non_blank', 'braces', 'brackets', 'cblock', 'chomp', 'double_quotes',
  'flush', 'hang', 'height', 'inside', 'is_empty', 'lblock', 'min_offset', 'nest',
  'nestle', 'nowrap', 'offset', 'parens', 'prefixed', 'quotes', 'rblock', 'render',
  'update_column', 'vfill',
}
typed('ChunkedDoc', { module = 'structure', pairs_order = { 'chunks', 'meta', 'toc' } })
typed('Chunk', {
  module = 'structure',
  pairs_order = { 'contents', 'heading', 'id', 'level', 'next', 'number', 'path', 'prev',
    'section_number', 'unlisted', 'up' },
})
typed('Doc', {
  module = 'layout', methods = doc_methods, pairs_order = doc_methods,
  ops = { '__concat', '__add', '__div', '__idiv', '__eq' },
})
typed('PandocError', { module = 'error' })
typed('Template', { module = 'template' })
typed('LogMessage', { module = 'log', host = true, ops = { '__tojson' } })
typed('zip.Archive', {
  module = 'zip', host = true, methods = { 'bytestring', 'extract' },
  pairs_order = { 'entries', 'bytestring', 'extract' },
})
typed('zip.Entry', {
  module = 'zip', host = true, methods = { 'contents', 'symlink' },
  pairs_order = { 'modtime', 'path', 'contents', 'symlink' },
})
typed('SimpleTable', {
  module = 'simple_table', ops = { '__eq' },
  pairs_order = { 'aligns', 'caption', 'headers', 'rows', 't', 'widths' },
})

pandoc.structure = operations(pure_op, 'structure', {
  'make_sections', 'slide_level', 'unique_identifier', 'split_into_chunks', 'table_of_contents',
})
pandoc.mediabag = operations(host_op, 'mediabag', {
  'insert', 'lookup', 'list', 'delete', 'empty', 'make_data_uri', 'fetch', 'fill', 'write',
})
do
  local items = host_op('mediabag', 'items')
  function pandoc.mediabag.items()
    local snapshot = items()
    local function step(state)
      state.i = state.i + 1
      local entry = snapshot[state.i]
      if entry then return entry[1], entry[2], entry[3] end
    end
    return step, { i = 0 }, nil
  end
end
pandoc.log = operations(host_op, 'log', { 'info', 'warn' })
native.state_log = host_op('log', 'list')
do
  local hold, release = host_op('log', 'hold'), host_op('log', 'release')
  local pack, unpack, pcall = table.pack, table.unpack, pcall
  function pandoc.log.silence(...)
    if select('#', ...) == 0 then error(pandoc_error('attempt to index a nil value'), 0) end
    hold()
    local results = pack(pcall(...))
    local messages = release()
    if not results[1] then error(pandoc_error(tostring(results[2])), 0) end
    return messages, unpack(results, 2, results.n)
  end
end
pandoc.layout = operations(pure_op, 'layout', doc_methods)
for _, name in ipairs {
  'literal', 'after_break', 'blanklines', 'bold', 'italic', 'underlined', 'strikeout',
  'fg', 'bg', 'concat', 'real_length',
} do
  pandoc.layout[name] = pure_op('layout', name)
end
pandoc.zip = operations(host_op, 'zip', { 'Archive', 'Entry', 'read_entry', 'zip' })
pandoc.image = operations(pure_op, 'image', { 'format', 'size' })
pandoc.SimpleTable = pure_op('simple_table', 'SimpleTable')
pandoc.utils.to_simple_table = pure_op('simple_table', 'to_simple_table')
pandoc.utils.from_simple_table = pure_op('simple_table', 'from_simple_table')
pandoc.utils.run_lua_filter = host_op('filters', 'run_lua_filter')
pandoc.utils.run_json_filter = host_op('filters', 'run_json_filter')
pandoc.utils.references = host_op('references', 'references')

pandoc.json = module_of('json', { 'decode', 'encode' })
pandoc.format = module_of('format', { 'all_extensions', 'default_extensions', 'extensions', 'from_path' })
pandoc.json.null = native.json_null
pandoc.text = module_of('text', {
  'fromencoding', 'len', 'lower', 'reverse', 'sub', 'subscript', 'superscript', 'toencoding',
  'upper',
})

--
-- The parts of the interface that this unit does not implement. A call
-- gives a Lua error, never a wrong result.
--
local function missing_module(name)
  local index = function(_, key) error(missing(name .. '.' .. tostring(key)), 2) end
  local iterate = function() error(missing(name), 2) end
  return setmetatable({}, { __index = index, __newindex = index, __call = index, __pairs = iterate })
end

for _, name in ipairs { 'read', 'write' } do
  pandoc[name] = missing_function('pandoc.' .. name)
end

-- The message of a bad argument of a Pandoc function, as HsLua gives it.
local function retrieval_error(expected, got, argument, fn)
  error(expected .. ' expected, got ' .. got
    .. (expected == 'Pandoc' and '\n\twhile retrieving Pandoc' or '')
    .. (expected:find('WriterOptions', 1, true) and '\n\twhile retrieving WriterOptions' or '')
    .. '\n\twhile retrieving function argument ' .. argument
    .. '\n\twhile retrieving arguments for function ' .. fn, 0)
end

local function is_callable(value)
  if type(value) == 'function' then return true end
  local mt = getmetatable(value)
  return type(mt) == 'table' and rawget(mt, '__call') ~= nil
end

-- `pandoc.write_classic`: a classic custom writer. The behaviour comes from
-- black-box probes of <!-- facts:history-start -->Pandoc 3.13<!-- facts:history-end -->. Each element calls the global function
-- of its name (normal indexing, so a metatable of `_G` takes part) with
-- the strings of its children, which come first. Each list of blocks calls
-- `Blocksep` one time, before its blocks, and joins them with the result.
-- `Doc` gets the body, the metadata (rendered strings, booleans, lists and
-- tables, keys in order) and the variables of the writer options; Pandoc
-- reads `Doc` after the body and before the metadata. With a
-- template, the result of `Doc` is the body of the template. A callback
-- must return a string or a number; each error is a PandocError.
do
  local globals_table = _ENV
  local concat, sort = table.concat, table.sort
  local invoke

  -- Gets the global function `name`, then the arguments from `produce`,
  -- and calls the function. Pandoc reads the global before it renders the
  -- children, and reports a value that it cannot call after them.
  local function callback(name, produce, el)
    local fn = globals_table[name]
    if produce then return invoke(fn, produce(el)) end
    return invoke(fn)
  end

  function invoke(fn, ...)
    if not is_callable(fn) then error(string_format('attempt to call a %s value', type(fn)), 0) end
    local result = fn(...)
    local kind = type(result)
    if kind == 'string' then return result end
    if kind == 'number' then return tostring(result) end
    error('string expected, got ' .. described(result), 0)
  end

  local render_blocks, render_inlines

  local function render_list(items)
    local result = {}
    for index, blocks in ipairs(items) do result[index] = render_blocks(blocks) end
    return result
  end

  local function attributes(attr)
    local pairs_list = { { 'id', attr.identifier }, { 'class', concat(attr.classes, ' ') } }
    for _, pair in ipairs(attr.attributes) do pairs_list[#pairs_list + 1] = { pair[1], pair[2] } end
    return pandoc.AttributeList(pairs_list)
  end

  local function content_inlines(el) return render_inlines(el.content) end
  local function content_blocks(el) return render_blocks(el.content) end
  local function text_only(el) return el.text end
  local function text_attr(el) return el.text, attributes(el.attr) end
  local function raw(el) return el.format, el.text end
  local function content_attr(el)
    local content = el.t == 'Div' and render_blocks(el.content) or render_inlines(el.content)
    return content, attributes(el.attr)
  end
  local function writer(name, produce)
    return function(el) return callback(name, produce, el) end
  end

  local inline_writers = {
    Str = writer('Str', text_only),
    Space = writer('Space'),
    SoftBreak = writer('SoftBreak'),
    LineBreak = writer('LineBreak'),
    Emph = writer('Emph', content_inlines),
    Strong = writer('Strong', content_inlines),
    Underline = writer('Underline', content_inlines),
    Strikeout = writer('Strikeout', content_inlines),
    Superscript = writer('Superscript', content_inlines),
    Subscript = writer('Subscript', content_inlines),
    SmallCaps = writer('SmallCaps', content_inlines),
    Quoted = function(el)
      local name = el.quotetype == 'SingleQuote' and 'SingleQuoted' or 'DoubleQuoted'
      return callback(name, content_inlines, el)
    end,
    Cite = writer('Cite', function(el)
      local content = render_inlines(el.content)
      local citations = {}
      for index, citation in ipairs(el.citations) do
        citations[index] = {
          citationId = citation.id,
          citationPrefix = render_inlines(citation.prefix),
          citationSuffix = render_inlines(citation.suffix),
          citationMode = citation.mode,
          citationNoteNum = citation.note_num,
          citationHash = citation.hash,
        }
      end
      return content, citations
    end),
    Code = writer('Code', text_attr),
    Math = function(el)
      local name = el.mathtype == 'DisplayMath' and 'DisplayMath' or 'InlineMath'
      return callback(name, text_only, el)
    end,
    RawInline = writer('RawInline', raw),
    Link = writer('Link', function(el)
      local content = render_inlines(el.content)
      return content, el.target, el.title, attributes(el.attr)
    end),
    Image = writer('Image', function(el)
      local content = render_inlines(el.caption)
      return content, el.src, el.title, attributes(el.attr)
    end),
    Note = writer('Note', content_blocks),
    Span = writer('Span', content_attr),
  }

  local block_writers = {
    Plain = writer('Plain', content_inlines),
    Para = function(el)
      local content = el.content
      if #content == 1 and content[1].tag == 'Image' then
        local img = content[1]
        return callback('CaptionedImage', function()
          return img.src, img.title, render_inlines(img.caption), attributes(img.attr)
        end, img)
      end
      return callback('Para', content_inlines, el)
    end,
    LineBlock = writer('LineBlock', function(el)
      local lines = {}
      for index, line in ipairs(el.content) do lines[index] = render_inlines(line) end
      return lines
    end),
    CodeBlock = writer('CodeBlock', text_attr),
    RawBlock = writer('RawBlock', raw),
    BlockQuote = writer('BlockQuote', content_blocks),
    OrderedList = writer('OrderedList', function(el)
      local items = render_list(el.content)
      local list_attributes = el.listAttributes
      return items, list_attributes.start, list_attributes.style, list_attributes.delimiter
    end),
    BulletList = writer('BulletList', function(el) return render_list(el.content) end),
    DefinitionList = writer('DefinitionList', function(el)
      local items = {}
      for index, item in ipairs(el.content) do
        local term = render_inlines(item[1])
        items[index] = { [term] = render_list(item[2]) }
      end
      return items
    end),
    Header = writer('Header', function(el)
      local content = render_inlines(el.content)
      return el.level, content, attributes(el.attr)
    end),
    HorizontalRule = writer('HorizontalRule'),
    Table = writer('Table', function(el)
      local simple = pandoc.utils.to_simple_table(el)
      local caption = render_inlines(simple.caption)
      local aligns, widths = {}, {}
      for index, align in ipairs(simple.aligns) do aligns[index] = align end
      for index, width in ipairs(simple.widths) do widths[index] = width + 0.0 end
      local headers = render_list(simple.headers)
      local rows = {}
      for index, row in ipairs(simple.rows) do rows[index] = render_list(row) end
      return caption, aligns, widths, headers, rows
    end),
    Figure = writer('Figure', function(el)
      local caption = render_blocks(el.caption.long)
      local content = render_blocks(el.content)
      return caption, content, attributes(el.attr)
    end),
    Div = writer('Div', content_attr),
  }

  function render_inlines(inlines)
    local parts = {}
    for index, inline in ipairs(inlines) do parts[index] = inline_writers[inline.tag](inline) end
    return concat(parts)
  end

  function render_blocks(blocks)
    local separator = callback('Blocksep')
    local parts = {}
    for index, block in ipairs(blocks) do parts[index] = block_writers[block.tag](block) end
    return concat(parts, separator)
  end

  local function metadata(value)
    local kind = type_of(value)
    if kind == 'Inlines' then return render_inlines(value) end
    if kind == 'Blocks' then return render_blocks(value) end
    if kind == 'List' then
      local result = {}
      for index, item in ipairs(value) do result[index] = metadata(item) end
      return result
    end
    if type(value) == 'table' then
      local keys, result = {}, {}
      for key in pairs(value) do keys[#keys + 1] = key end
      sort(keys)
      for _, key in ipairs(keys) do result[key] = metadata(value[key]) end
      return result
    end
    return value
  end

  local function write(doc, options)
    local body = render_blocks(doc.blocks)
    local result = callback('Doc', function()
      return body, metadata(doc.meta), options.variables
    end)
    if not options.template then return result end
    local context = pandoc.template.meta_to_context(doc.meta, render_blocks, render_inlines)
    for key, value in pairs(options.variables) do context[key] = value end
    context.body = result
    return pandoc.layout.render(pandoc.template.apply(options.template, context))
  end

  function pandoc.write_classic(...)
    local doc, options = ...
    if typename(doc) ~= 'Pandoc' then
      local got = select('#', ...) == 0 and 'no value' or described(doc)
      retrieval_error('Pandoc', got, 'doc', 'write_classic')
    end
    if options == nil then
      options = pandoc.WriterOptions {}
    elseif type(options) == 'table' then
      options = pandoc.WriterOptions(options)
    elseif described(options) ~= 'WriterOptions' then
      local expected = type(options) == 'userdata' and 'WriterOptions' or 'WriterOptions userdata or table'
      retrieval_error(expected, described(options), 'writer_options', 'write_classic')
    end
    local ok, result = pcall(write, doc, options)
    if not ok then error(pandoc_error(tostring(result)), 0) end
    return result
  end

  native.write_classic_pcall = function(doc, options)
    local ok, result = pcall(write, doc, options)
    if not ok then return false, tostring(result) end
    return true, result
  end
end

-- `pandoc.utils.documentation`: the text of `docs.lua` for each function
-- and module that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> documents. The format is that of
-- `pandoc.write` (default `ansi`), or `blocks` for a Blocks value. Another
-- value gives the PandocError "Undocumented object", as in Pandoc. The
-- lookup reads the current fields, because Rust installs some functions,
-- for example `pandoc.read`, after this chunk.
do
  local docs = native.docs
  local names = {}
  for name in pairs(docs) do names[#names + 1] = name end
  table.sort(names)

  local function resolve(name)
    local value = pandoc
    for part in name:sub(#'pandoc' + 1):gmatch('[^.]+') do
      if type(value) ~= 'table' then return nil end
      value = rawget(value, part)
    end
    return value
  end

  local function name_of(object)
    local kind = type(object)
    if kind ~= 'function' and kind ~= 'table' then return nil end
    for _, name in ipairs(names) do
      if rawequal(resolve(name), object) then return name end
    end
  end

  local function entry(blocks, name, level, title, identifier)
    local signature, text = docs[name][1], docs[name][2]
    blocks[#blocks + 1] = pandoc.Header(level, title, pandoc.Attr(identifier or name))
    if signature then blocks[#blocks + 1] = pandoc.Plain { pandoc.Code(signature) } end
    blocks[#blocks + 1] = pandoc.Para(text)
  end

  local function document(name)
    local blocks = {}
    if docs[name][1] then
      entry(blocks, name, 1, name)
      return blocks
    end
    entry(blocks, name, 1, 'Module ' .. name, 'module-' .. name)
    local prefix = name .. '.'
    local functions = {}
    for _, other in ipairs(names) do
      local rest = other:sub(#prefix + 1)
      if docs[other][1] and other:sub(1, #prefix) == prefix and not rest:find('.', 1, true) then
        functions[#functions + 1] = other
      end
    end
    if #functions > 0 then
      blocks[#blocks + 1] = pandoc.Header(2, 'Functions')
      for _, other in ipairs(functions) do entry(blocks, other, 3, other:sub(#prefix + 1)) end
    end
    return blocks
  end

  function pandoc.utils.documentation(object, format)
    if format ~= nil and type(format) ~= 'string' and type(format) ~= 'table' then
      error('string or table expected, got ' .. described(format)
        .. '\n\twhile retrieving flavored format'
        .. '\n\twhile retrieving function argument format'
        .. '\n\twhile retrieving arguments for function documentation', 0)
    end
    local name = name_of(object)
    if not name then error(pandoc_error('Undocumented object'), 0) end
    local blocks = pandoc.Blocks(document(name))
    if format == 'blocks' then return blocks end
    return pandoc.write(pandoc.Pandoc(blocks), format or 'ansi')
  end
end
local Sources = new_list_metatable('Sources')
Sources.__tostring = pure_op('source', 'concat')
native.sources_mt = Sources
local make_sources = pure_op('source', 'Sources')
pandoc.types.Sources = function(...)
  return setmetatable(make_sources(...), Sources)
end
typed('Source', { module = 'source', pairs_order = { 'name', 'text' } })
-- `pandoc.template`: `compile` and `apply` (row I-LUA-27). Compiled
-- templates are opaque `userdata` (`LuaTemplate`) preserving resolved partials.
pandoc.template = {
  apply = pure_op('template', 'apply'),
  default = host_op('template', 'default'),
  get = host_op('template', 'get'),
  meta_to_context = pure_op('template', 'meta_to_context'),
}

do
  local layout = pandoc.layout
  local function renderers(kind)
    return setmetatable({}, {
      __index = {},
      __call = function(self, value)
        local name = value.tag
        local render = self[name]
        if not render then
          error(pandoc_error(("No render function for %s value '%s';\ndefine a function `Writer.%s.%s` that returns a string or Doc."):format(kind, name, kind, name)), 0)
        end
        return layout.literal('') .. render(value)
      end,
    })
  end
  local writer = { Block = renderers('Block'), Inline = renderers('Inline') }
  local function render_list(render, items, separator)
    local docs = {}
    for i, item in ipairs(items) do docs[i] = render(item) end
    return layout.concat(docs, separator)
  end
  function writer.Inlines(items) return render_list(writer.Inline, items) end
  function writer.Blocks(items) return render_list(writer.Block, items, layout.blankline) end
  function writer.Pandoc(doc, opts)
    local body = writer.Blocks(doc.blocks)
    if not opts.template then return body end
    local context = pandoc.template.meta_to_context(doc.meta, writer.Blocks, writer.Inlines)
    for key, value in pairs(opts.variables) do context[key] = value end
    context.body = body
    return pandoc.template.apply(opts.template, context)
  end
  pandoc.scaffolding = {
    Writer = setmetatable(writer, {
      __index = function(_, name)
        if pandoc.Inline.constructor[name] then
          return getmetatable(writer.Inline).__call({}, {tag = name})
        end
        if pandoc.Block.constructor[name] then
          return getmetatable(writer.Block).__call({}, {tag = name})
        end
      end,
      __call = function(self, doc, opts)
        opts = opts or pandoc.WriterOptions {}
        local width = opts.wrap_text == 'wrap-auto' and opts.columns or nil
        return layout.render(self.Pandoc(doc, opts), width)
      end,
    }),
  }
end

do
  local run = host_op('state', 'with_state')
  local pack, unpack, pcall = table.pack, table.unpack, pcall
  native.state_override = host_op('state', 'get')
  function pandoc.with_state(opts, callback)
    local result = pack(run(opts, pcall, callback))
    if not result[1] then error(pandoc_error(tostring(result[2])), 0) end
    return unpack(result, 2, result.n)
  end
end

local missing_modules = {
  'readers', 'writers',
}
for _, name in ipairs(missing_modules) do
  pandoc[name] = missing_module('pandoc.' .. name)
end

local globals = _G
globals.pandoc = pandoc
-- Pandoc protects the metatable of each object with `__metatable = true`.
-- `mlua` does not permit that field, so a C wrapper gives the same result
-- and preserves argument-error locations on tail calls (I-LUA-02).
globals.getmetatable = native.make_getmetatable(protected_names)
globals.PANDOC_READER_OPTIONS = missing_module('PANDOC_READER_OPTIONS')
globals.PANDOC_WRITER_OPTIONS = missing_module('PANDOC_WRITER_OPTIONS')

local package = rawget(globals, 'package')
if type(package) == 'table' and type(package.loaded) == 'table' then
  local loaded = package.loaded
  loaded.pandoc = pandoc
  loaded['pandoc.List'] = List
  loaded['pandoc.utils'] = pandoc.utils
  loaded['pandoc.types'] = pandoc.types
  loaded['pandoc.scaffolding'] = pandoc.scaffolding
  loaded['pandoc.scaffolding.Writer'] = pandoc.scaffolding.Writer
  loaded['pandoc.scaffolding.Writer.Block'] = pandoc.scaffolding.Writer.Block
  loaded['pandoc.scaffolding.Writer.Inline'] = pandoc.scaffolding.Writer.Inline
  loaded['pandoc.path'] = pandoc.path
  loaded['pandoc.text'] = pandoc.text
  loaded['pandoc.json'] = pandoc.json
  loaded['pandoc.structure'] = pandoc.structure
  loaded['pandoc.format'] = pandoc.format
  loaded['pandoc.system'] = pandoc.system
  for _, name in ipairs { 'mediabag', 'log', 'layout', 'zip', 'image', 'template' } do
    loaded['pandoc.' .. name] = pandoc[name]
  end
  loaded.text = pandoc.text
end
