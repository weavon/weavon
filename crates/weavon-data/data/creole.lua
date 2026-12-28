-- creole.lua is a sample custom reader and writer for Creole 1.0 wiki text.
--
--   weavon -f creole.lua -t html page.txt
--   weavon -f markdown -t creole.lua page.md
--
-- Creole 1.0 is described at http://www.wikicreole.org/wiki/Creole1.0
-- To support another markup, change `block_rules`, `inline_rules`, and `spans`
-- for the reader, and `blocks` and `inlines` for the writer.
--
-- SPDX-License-Identifier: MIT

local parse_inlines, read_block

-- Gives the position of the first character of `class` from `pos`, or the
-- position after the text. `--sandbox` refuses a pattern on a long text, so
-- this reads the text in short pieces.
local function find_char(text, class, pos)
  for start = pos, #text, 256 do
    local found = text:sub(start, start + 255):find(class)
    if found then return start + found - 1 end
  end
  return #text + 1
end

local function trim_end(text, class)
  local last = #text
  while last > 0 and text:sub(last, last):match(class) do last = last - 1 end
  return text:sub(1, last)
end

local function trim(text)
  return trim_end(text:sub(find_char(text, '%S', 1)), '%s')
end

local function split(text, mark)
  local parts, start = {}, 1
  repeat
    local first, last = text:find(mark, start, true)
    parts[#parts + 1] = text:sub(start, (first or 0) - 1)
    start = (last or 0) + 1
  until not first
  return parts
end

-- Gives the text between two marks and the position after the end mark, or
-- nil when a mark is missing. The start mark must be at `pos`. `missing` keeps
-- the end marks that the rest of the text does not have, so that a search is
-- not repeated. Use a new table for each text.
local function between(text, pos, open, close, missing)
  if missing[close] or text:sub(pos, pos + #open - 1) ~= open then
    return nil
  end
  local first, last = text:find(close, pos + #open, true)
  if not first then
    missing[close] = true
    return nil
  end
  -- Extra braces before the last }}} are part of the code.
  while close == '}}}' and text:sub(last + 1, last + 1) == '}' do
    first, last = first + 1, last + 1
  end
  return text:sub(pos + #open, first - 1), last + 1
end

-- Each gives the text of the code, link, or image at `pos`, and the position
-- after it.
local function code_at(text, pos, missing)
  return between(text, pos, '{{{', '}}}', missing)
end
local function link_at(text, pos, missing)
  local link, stop = between(text, pos, '[[', ']]', missing)
  -- In ~]]] the first bracket is part of the label.
  if link and link:sub(-1) == '~' and text:sub(stop, stop) == ']' then
    return link .. ']', stop + 1
  end
  return link, stop
end
local function image_at(text, pos, missing)
  if text:sub(pos, pos + 2) ~= '{{{' then
    return between(text, pos, '{{', '}}', missing)
  end
end

-- Gives the web address at `pos`. It ends before a character of the class
-- `stops`. One `inner` character is part of the address, and two end it. Of
-- three, the first is part of the address.
local function address_at(text, pos, stops, inner)
  local start = text:sub(pos, pos + 8)
  if text:sub(pos - 1, pos - 1):match('%w')
    or not (start:match('^https?://[^%s/|%]}]')
      or start:match('^ftp://[^%s/|%]}]')) then return nil end
  local stop = pos + start:find('//', 1, true)
  repeat
    stop = find_char(text, stops, stop + 1)
    local run = 0
    while run < 4 and text:sub(stop + run, stop + run) == inner do
      run = run + 1
    end
  until run ~= 1 and run ~= 3
  return text:sub(pos, stop - 1)
end

-- Gives the address that ~ before `pos` makes plain text.
local function plain_address_at(text, pos)
  return address_at(text, pos, '[%s|~*/%[%]{}\\]', '/')
end

-- Splits `target|label` text.
local function split_label(text)
  local bar = text:find('|', 1, true) or #text + 1
  return trim(text:sub(1, bar - 1)), text:sub(bar + 1)
end

local function link_address(text, pos, state)
  local address = not state.link and address_at(text, pos, '[%s|%]}*]', '*')
  if not address then return nil end
  address = trim_end(address, '[,.?!:;"\']')
  -- In italic text, a // at the end of the address is the end mark. Characters
  -- such as ) can follow it.
  local trimmed = state['//'] and trim_end(address, '[^%w/]') or ''
  if trimmed:sub(-2) == '//' then address = trimmed:sub(1, -3) end
  return pandoc.Link(pandoc.Str(address), address), pos + #address
end

-- Each rule gets the text, a position, and the state of the text. The state
-- has the open marks, the `missing` table for `between`, and `link`, which is
-- true in a link label, because a link cannot contain a link. A rule returns
-- plain text or an element, and the next position, or nil when the markup is
-- not at that position.
local inline_rules = {
  -- ~ makes the next character or web address plain text.
  ['~'] = function(text, pos)
    local plain = plain_address_at(text, pos + 1)
      or text:sub(pos + 1, pos + 1):match('%S')
    if plain then return plain, pos + 1 + #plain end
  end,
  ['\\'] = function(text, pos)
    if text:sub(pos, pos + 1) == '\\\\' then
      return pandoc.LineBreak(), find_char(text, '%S', pos + 2)
    end
  end,
  ['['] = function(text, pos, state)
    if state.link then return nil end
    local link, stop = link_at(text, pos, state.missing)
    if not link then return nil end
    local target, label = split_label(link)
    local content = label ~= '' and parse_inlines(label, true)
      or pandoc.Str(target)
    return pandoc.Link(content, target), stop
  end,
  ['{'] = function(text, pos, state)
    local code, code_stop = code_at(text, pos, state.missing)
    if code then return pandoc.Code(code), code_stop end
    if text:sub(pos, pos + 2) == '{{{' then return '{{{', pos + 3 end
    local image, stop = image_at(text, pos, state.missing)
    if not image then return nil end
    local source, alt = split_label(image)
    return pandoc.Image(pandoc.Inlines(alt), source), stop
  end,
  h = link_address,
  f = link_address,
}

local spans = { ['**'] = pandoc.Strong, ['//'] = pandoc.Emph }

-- Matches the first character of each rule and span.
local any_mark = ''
for _, rules in ipairs { inline_rules, spans } do
  for mark in pairs(rules) do
    any_mark = any_mark .. mark:sub(1, 1):gsub('%W', '%%%0')
  end
end
any_mark = '[' .. any_mark .. ']'

-- Bold and italic text can contain each other. A span without an end mark
-- stops at the end mark of the outer span, or at the end of the text.
local function parse_span(text, pos, state)
  local result, plain = pandoc.Inlines {}, {}
  local function add(element)
    result:extend(pandoc.Inlines(table.concat(plain)))
    plain = {}
    if element then result:insert(element) end
  end
  while pos <= #text do
    local mark = text:sub(pos, pos + 1)
    -- The // in git://host is not italic text.
    local in_address = mark == '//'
      and text:sub(pos - 2, pos + 2):match('^%w://[%w/]')
    if state[mark] and not in_address then
      break
    elseif spans[mark] and not in_address then
      state[mark] = true
      local content, stop = parse_span(text, pos + 2, state)
      state[mark] = nil
      add(spans[mark](content))
      pos = text:sub(stop, stop + 1) == mark and stop + 2 or stop
    else
      local rule = inline_rules[text:sub(pos, pos)]
      local element, stop
      if rule then element, stop = rule(text, pos, state) end
      if not element then
        stop = find_char(text, any_mark, pos + (in_address and 2 or 1))
        element = text:sub(pos, stop - 1)
      end
      if type(element) == 'string' then
        plain[#plain + 1] = element
      else
        add(element)
      end
      pos = stop
    end
  end
  add()
  return result, pos
end

function parse_inlines(text, in_link)
  return (parse_span(trim(text), 1, { link = in_link, missing = {} }))
end

-- Splits a table row at each | that is not after ~ or in a link, an image,
-- or code.
local function split_row(line)
  local cells, start, pos, missing = {}, 2, 2, {}
  while pos <= #line do
    local char = line:sub(pos, pos)
    local stop
    for _, markup_at in ipairs { code_at, link_at, image_at } do
      stop = stop or select(2, markup_at(line, pos, missing))
    end
    if char == '|' then
      cells[#cells + 1] = line:sub(start, pos - 1)
      start = pos + 1
    end
    local step = char == '~' and 2 or 1
    if line:sub(pos, pos + 2) == '{{{' then step = 3 end
    pos = stop or pos + step
  end
  if start <= #line then cells[#cells + 1] = line:sub(start) end
  return cells
end

-- Makes nested lists from items of the form {marks = '**', lines = {'...'}}.
-- The number of marks gives the depth, and the last mark gives the kind.
local function make_lists(items, pos, depth)
  local result = pandoc.Blocks {}
  while items[pos] and #items[pos].marks >= depth do
    local kind, entries = items[pos].marks:sub(-1), {}
    while items[pos] and #items[pos].marks >= depth do
      local item = items[pos]
      if #item.marks > depth then
        local nested
        nested, pos = make_lists(items, pos, depth + 1)
        entries[math.max(#entries, 1)] =
          (entries[#entries] or pandoc.Blocks {}) .. nested
      elseif item.marks:sub(-1) == kind then
        entries[#entries + 1] =
          pandoc.Blocks { pandoc.Plain(
            parse_inlines(table.concat(item.lines, '\n'))) }
        pos = pos + 1
      else
        break
      end
    end
    result:insert(kind == '#' and pandoc.OrderedList(entries)
      or pandoc.BulletList(entries))
  end
  return result, pos
end

-- True for a line that has only `mark` and spaces after it.
local function is_mark(line, mark)
  return line:sub(1, #mark) == mark and trim(line) == mark
end

local function starts_with_braces(line)
  local first = find_char(line, '[^ ]', 1)
  return line:sub(first, first + 2) == '}}}'
end

-- Each rule gets the lines and the number of the first line. It returns the
-- blocks and the number of the next line, or nil when it does not apply.
local block_rules = {
  function(lines, i)
    local line = trim(lines[i])
    local level = find_char(line, '[^=]', 1) - 1
    if level >= 1 and level <= 6 then
      local text = trim_end(line:sub(level + 1), '=')
      return pandoc.Header(level, parse_inlines(text)), i + 1
    end
  end,
  function(lines, i)
    if trim(lines[i]) == '----' then return pandoc.HorizontalRule(), i + 1 end
  end,
  function(lines, i)
    if not is_mark(lines[i], '{{{') or i >= lines.last_code_end then
      return nil
    end
    local code = {}
    repeat
      i = i + 1
      -- A space before }}} keeps the braces in the code.
      local escaped = lines[i]:sub(1, 1) == ' ' and starts_with_braces(lines[i])
      code[#code + 1] = escaped and lines[i]:sub(2) or lines[i]
    until is_mark(lines[i], '}}}')
    return pandoc.CodeBlock(table.concat(code, '\n', 1, #code - 1)), i + 1
  end,
  function(lines, i)
    local rows, header, width = {}, {}, 0
    -- A line that is only | is plain text.
    while lines[i] and trim(lines[i]):sub(1, 2):match('^|.') do
      local row, all_header = {}, true
      for n, cell in ipairs(split_row(trim(lines[i]))) do
        local text = trim(cell)
        local is_header = text:sub(1, 1) == '='
        if is_header then text = text:sub(2) end
        all_header = all_header and is_header
        row[n] = pandoc.Blocks(
          text ~= '' and { pandoc.Plain(parse_inlines(text)) } or {})
      end
      width = math.max(width, #row)
      if all_header and #rows == 0 and #header == 0 then
        header = row
      else
        rows[#rows + 1] = row
      end
      i = i + 1
    end
    if width == 0 then return nil end
    local aligns, widths = {}, {}
    for n = 1, width do
      aligns[n], widths[n] = pandoc.AlignDefault, 0
      for _, row in ipairs(rows) do row[n] = row[n] or pandoc.Blocks {} end
      if #header > 0 then header[n] = header[n] or pandoc.Blocks {} end
    end
    return pandoc.utils.from_simple_table(
      pandoc.SimpleTable({}, aligns, widths, header, rows)), i
  end,
  function(lines, i)
    if not trim(lines[i]):sub(1, 2):match('^[*#][^*#]') then return nil end
    local items = {}
    while lines[i] and trim(lines[i]) ~= '' do
      local line = trim(lines[i])
      local start = find_char(line, '[^*#]', 1)
      if start > 1 then
        items[#items + 1] =
          { marks = line:sub(1, start - 1), lines = { line:sub(start) } }
      elseif read_block(lines, i) then
        break
      else
        table.insert(items[#items].lines, line)
      end
      i = i + 1
    end
    return make_lists(items, 1, 1), i
  end,
}

function read_block(lines, i)
  for _, rule in ipairs(block_rules) do
    local found, stop = rule(lines, i)
    if found then return pandoc.Blocks(found), stop end
  end
end

function Reader(input)
  local lines = split(tostring(input), '\n')
  lines.last_code_end = 0
  for n, line in ipairs(lines) do
    if line:sub(-1) == '\r' then lines[n] = line:sub(1, -2) end
    if is_mark(line, '}}}') then lines.last_code_end = n end
  end
  local doc, paragraph, i = pandoc.Blocks {}, {}, 1
  local function end_paragraph()
    if #paragraph > 0 then
      doc:insert(pandoc.Para(parse_inlines(table.concat(paragraph, '\n'))))
      paragraph = {}
    end
  end
  while i <= #lines do
    local found, stop = read_block(lines, i)
    if found or trim(lines[i]) == '' then
      end_paragraph()
    else
      paragraph[#paragraph + 1] = lines[i]
    end
    doc:extend(found or {})
    i = stop or i + 1
  end
  end_paragraph()
  return pandoc.Pandoc(doc)
end

local write_inlines, write_blocks

local function one_line(text)
  local lines = {}
  for _, line in ipairs(split(text, '\n')) do
    if line ~= '' then lines[#lines + 1] = line end
  end
  return table.concat(lines, ' ')
end

-- True when a mark can be next to the text on the side of `el`. `el` is nil at
-- the edge of the content, where the outer element can have a mark.
local function touches(el)
  return not el or el.t ~= 'Space' and el.t ~= 'SoftBreak'
end

-- ~ goes before a web address, before ~ and |, and before each character that
-- can be part of a double mark.
local function escape(text, mark_before, mark_after)
  local out, pos = {}, 1
  while pos <= #text do
    local stop = find_char(text, '[~|*/\\%[%]{}hf]', pos)
    out[#out + 1] = text:sub(pos, stop - 1)
    local char = text:sub(stop, stop)
    local plain = plain_address_at(text, stop) or char
    local at_edge = stop == 1 and mark_before or stop == #text and mark_after
    local doubled = text:sub(stop - 1, stop - 1) == char
      or text:sub(stop + 1, stop + 1) == char
    if #plain > 1 or char:match('[~|]')
      or char:match('%p') and (at_edge or doubled) then
      out[#out + 1] = '~'
    end
    out[#out + 1] = plain
    pos = stop + #plain
  end
  return table.concat(out)
end

-- Without ~, a // after Note: is read as part of an address, as in git://host.
local function escape_colon(text)
  return text:sub(-1) == ':' and text:sub(1, -2) .. '~:' or text
end

-- Code can have }}} only at its end, so the text after each }}} goes in a new
-- code element.
local function code(el)
  local parts = split(one_line(el.text), '}}}')
  for n = 1, #parts - 1 do parts[n] = parts[n] .. '}}}' end
  if #parts > 1 and parts[#parts] == '' then parts[#parts] = nil end
  return '{{{' .. table.concat(parts, '}}}{{{') .. '}}}'
end

-- An image caption has no escape, so a space goes after each } that is
-- before another } or at the end.
local function caption(el)
  local parts = split(pandoc.utils.stringify(el.caption), '}')
  for n = 2, #parts do
    if parts[n] == '' then parts[n] = ' ' end
  end
  return table.concat(parts, '}')
end

-- An element without a function here gives its content without markup.
local inlines = {
  Str = function(el, before, after)
    local text = escape(el.text, touches(before), touches(after))
    return after and after.t == 'Emph' and escape_colon(text) or text
  end,
  Space = function() return ' ' end,
  SoftBreak = function() return ' ' end,
  LineBreak = function() return '\\\\ ' end,
  Strong = function(el) return '**' .. write_inlines(el.content) .. '**' end,
  Emph = function(el, _, after)
    local text = write_inlines(el.content)
    if after and touches(after) then text = escape_colon(text) end
    return '//' .. text .. '//'
  end,
  Code = code,
  Math = code,
  RawInline = function() return '' end,
  Quoted = function(el)
    local mark = el.quotetype == 'SingleQuote' and "'" or '"'
    return mark .. write_inlines(el.content) .. mark
  end,
  Note = function(el)
    return ' (' .. pandoc.utils.stringify(el.content) .. ')'
  end,
  Link = function(el)
    local label = write_inlines(el.content)
    if pandoc.utils.stringify(el.content) == el.target then
      return '[[' .. el.target .. ']]'
    end
    return '[[' .. el.target .. '|' .. label .. ']]'
  end,
  Image = function(el) return '{{' .. el.src .. '|' .. caption(el) .. '}}' end,
}

function write_inlines(list)
  local out = {}
  for n, el in ipairs(list) do
    local write = inlines[el.t]
    out[n] = write and write(el, list[n - 1], list[n + 1])
      or write_inlines(el.content or {})
  end
  return table.concat(out)
end

-- A list item is one line, and its nested lists follow it.
local function write_list(list, mark, depth)
  local out = {}
  for _, item in ipairs(list.content) do
    local text, nested = {}, {}
    for _, block in ipairs(item) do
      if block.t == 'BulletList' then
        nested[#nested + 1] = write_list(block, '*', depth + 1)
      elseif block.t == 'OrderedList' then
        nested[#nested + 1] = write_list(block, '#', depth + 1)
      else
        text[#text + 1] = one_line(write_blocks({ block }))
      end
    end
    out[#out + 1] = mark:rep(depth) .. ' ' .. table.concat(text, '\\\\ ')
    table.move(nested, 1, #nested, #out + 1, out)
  end
  return table.concat(out, '\n')
end

local function write_row(cells, mark)
  local out = {}
  for n, cell in ipairs(cells) do
    out[n] = '|' .. mark .. one_line(write_blocks(cell))
  end
  return table.concat(out) .. '|'
end

local function paragraph(el)
  local text = write_inlines(el.content)
  -- ~ keeps the first character from starting a heading, a list, or a rule.
  local start = text:sub(1, 4)
  if start:match('^[=#]') or start:match('^%*[^*]') or start == '----' then
    return '~' .. text
  end
  return text
end

-- A block without a function here gives its content without markup.
local blocks = {
  Para = paragraph,
  Plain = paragraph,
  Header = function(el)
    local marks = ('='):rep(el.level)
    return marks .. ' ' .. write_inlines(el.content) .. ' ' .. marks
  end,
  HorizontalRule = function() return '----' end,
  CodeBlock = function(el)
    local lines = split(el.text, '\n')
    for n, line in ipairs(lines) do
      if starts_with_braces(line) then lines[n] = ' ' .. line end
    end
    return '{{{\n' .. table.concat(lines, '\n') .. '\n}}}'
  end,
  BulletList = function(el) return write_list(el, '*', 1) end,
  OrderedList = function(el) return write_list(el, '#', 1) end,
  LineBlock = function(el)
    return table.concat(el.content:map(write_inlines), '\\\\ ')
  end,
  DefinitionList = function(el)
    local out = {}
    for _, item in ipairs(el.content) do
      out[#out + 1] = '**' .. write_inlines(item[1]) .. '**'
      for _, definition in ipairs(item[2]) do
        out[#out + 1] = write_blocks(definition)
      end
    end
    return table.concat(out, '\n\n')
  end,
  Table = function(el)
    local simple = pandoc.utils.to_simple_table(el)
    local out = {}
    if simple.headers:find_if(function(cell) return #cell > 0 end) then
      out[1] = write_row(simple.headers, '=')
    end
    for _, row in ipairs(simple.rows) do out[#out + 1] = write_row(row, '') end
    if #simple.caption > 0 then
      out[#out + 1] = '\n' .. write_inlines(simple.caption)
    end
    return table.concat(out, '\n')
  end,
  RawBlock = function() return '' end,
}

function write_blocks(list)
  local out = {}
  for _, el in ipairs(list) do
    local write = blocks[el.t]
    local text = write and write(el) or write_blocks(el.content or {})
    if text ~= '' then out[#out + 1] = text end
  end
  return table.concat(out, '\n\n')
end

function Writer(doc, options)
  local body = write_blocks(doc.blocks) .. '\n'
  if not options.template then return body end
  local context =
    pandoc.template.meta_to_context(doc.meta, write_blocks, write_inlines)
  context.body = body
  return pandoc.template.apply(options.template, context):render()
end

function Template()
  return '$if(title)$= $title$ =\n\n$endif$$body$\n'
end
