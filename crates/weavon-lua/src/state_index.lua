local state, getters, override, pandoc_error = ...
local known = {
  input_files = true, output_file = true, log = true, request_headers = true,
  resource_path = true, source_url = true, user_data_dir = true, trace = true, verbosity = true,
}
local error, pairs, type, setmetatable, getmetatable = error, pairs, type, setmetatable, getmetatable
local function copy(value)
  if type(value) ~= 'table' then return value end
  local result = {}
  for key, item in pairs(value) do result[key] = copy(item) end
  return setmetatable(result, getmetatable(value))
end
return function(_, key)
  if type(key) ~= 'string' and type(key) ~= 'number' then
    error(pandoc_error('string expected, got ' .. type(key)), 0)
  end
  if not known[key] then error(pandoc_error('Unknown key'), 0) end
  local getter = getters[key]
  if getter then return getter() end
  local value = override(key)
  if value == nil then value = state[key] end
  return copy(value)
end
