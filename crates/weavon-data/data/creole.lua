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

local function trim(text)
  return (text:gsub('^%s+', ''):gsub('%s+$', ''))
end

-- Gives the text between two marks and the position after the end mark, or
-- nil when `open` is not at `pos`.
local function between(text, pos, open, close)
  if text:sub(pos, pos + #open - 1) ~= open then return nil end
  local first, last = text:find(close, pos + #open, true)
  if first then return text:sub(pos + #open, first - 1), last + 1 end
end

-- Splits `target|label` text.
local function split_label(text)
  local bar = text:find('|', 1, true) or #text + 1
  return trim(text:sub(1, bar - 1)), text:sub(bar + 1)
end

-- Each rule gets the text and a position. It returns plain text or an element,
-- and the next position, or nil when the markup is not at that position.
local inline_rules = {
  -- ~ makes the next character plain text.
  ['~'] = function(text, pos)
    local char = text:match('^~([^%s\128-\255])', pos)
    if char then return char, pos + 2 end
  end,
  ['\\'] = function(text, pos)
    if text:sub(pos, pos + 1) == '\\\\' then
      return pandoc.LineBreak(), text:find('%S', pos + 2) or #text + 1
    end
  end,
  ['['] = function(text, pos)
    local link, stop = between(text, pos, '[[', ']]')
    if not link then return nil end
    local target, label = split_label(link)
    local content = label ~= '' and parse_inlines(label) or pandoc.Str(target)
    return pandoc.Link(content, target), stop
  end,
  ['{'] = function(text, pos)
    local code, stop = between(text, pos, '{{{', '}}}')
    if code then
      -- }}}} ends the code after its first brace.
      while text:sub(stop, stop) == '}' do code, stop = code .. '}', stop + 1 end
      return pandoc.Code(trim(code)), stop
    end
    local image
    image, stop = between(text, pos, '{{', '}}')
    if not image then return nil end
    local source, alt = split_label(image)
    return pandoc.Image(pandoc.Inlines(alt), source), stop
  end,
  h = function(text, pos)
    if text:sub(pos - 1, pos - 1):match('%w')
      or not text:match('^https?://[^%s|%]}]', pos) then return nil end
    local stop = text:find('[%s|%]}]', pos) or #text + 1
    local url = text:sub(pos, stop - 1):gsub('[,.?!:;"\']+$', '')
    return pandoc.Link(pandoc.Str(url), url), pos + #url
  end,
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
local function parse_span(text, pos, open)
  local result, plain = pandoc.Inlines {}, {}
  local function add(element)
    result:extend(pandoc.Inlines(table.concat(plain)))
    plain = {}
    if element then result:insert(element) end
  end
  while pos <= #text do
    local mark = text:sub(pos, pos + 1)
    if open[mark] then
      break
    elseif spans[mark] then
      open[mark] = true
      local content, stop = parse_span(text, pos + 2, open)
      open[mark] = nil
      add(spans[mark](content))
      pos = text:sub(stop, stop + 1) == mark and stop + 2 or stop
    else
      local rule = inline_rules[text:sub(pos, pos)]
      local element, stop
      if rule then element, stop = rule(text, pos) end
      if not element then
        stop = text:find(any_mark, pos + 1) or #text + 1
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

function parse_inlines(text)
  return (parse_span(trim(text), 1, {}))
end

-- Splits a table row at each | that is not after ~ or in a link, an image,
-- or code.
local function split_row(line)
  local cells, start, pos = {}, 2, 2
  while pos <= #line do
    local char = line:sub(pos, pos)
    local _, stop = between(line, pos, '[[', ']]')
    if not stop then _, stop = between(line, pos, '{{', '}}') end
    if char == '|' then
      cells[#cells + 1] = line:sub(start, pos - 1)
      start = pos + 1
    end
    pos = stop or pos + (char == '~' and 2 or 1)
  end
  if start <= #line then cells[#cells + 1] = line:sub(start) end
  return cells
end

-- Makes nested lists from items of the form {marks = '**', text = '...'}.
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
          pandoc.Blocks { pandoc.Plain(parse_inlines(item.text)) }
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

-- Each rule gets the lines and the number of the first line. It returns the
-- blocks and the number of the next line, or nil when it does not apply.
local block_rules = {
  function(lines, i)
    local line = trim(lines[i])
    local marks = line:match('^=+')
    if marks and #marks <= 6 then
      local text = line:sub(#marks + 1):gsub('=+$', '')
      return pandoc.Header(#marks, parse_inlines(text)), i + 1
    end
  end,
  function(lines, i)
    if trim(lines[i]) == '----' then return pandoc.HorizontalRule(), i + 1 end
  end,
  function(lines, i)
    if not lines[i]:match('^{{{%s*$') then return nil end
    local code = {}
    for n = i + 1, #lines do
      if lines[n]:match('^}}}%s*$') then
        return pandoc.CodeBlock(table.concat(code, '\n')), n + 1
      end
      -- A space before }}} keeps the braces in the code.
      code[#code + 1] = lines[n]:gsub('^ }}}', '}}}')
    end
  end,
  function(lines, i)
    local rows, header, width = {}, {}, 0
    while lines[i] and trim(lines[i]):sub(1, 1) == '|' do
      local row, all_header = {}, true
      for n, cell in ipairs(split_row(trim(lines[i]))) do
        local text, equals = trim(cell):gsub('^=', '')
        all_header = all_header and equals == 1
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
    if not trim(lines[i]):match('^[*#][^*#]') then return nil end
    local items = {}
    while lines[i] and lines[i]:match('%S') do
      local line = trim(lines[i])
      local marks = line:match('^[*#]+')
      if marks then
        items[#items + 1] = { marks = marks, text = line:sub(#marks + 1) }
      elseif read_block(lines, i) then
        break
      else
        items[#items].text = items[#items].text .. '\n' .. line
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
  local text, lines, start = tostring(input), {}, 1
  while start <= #text do
    local stop = text:find('\n', start, true) or #text + 1
    lines[#lines + 1] = text:sub(start, stop - 1):gsub('\r$', '')
    start = stop + 1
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
    if found or not lines[i]:match('%S') then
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

local function wrap(mark)
  return function(el) return mark .. write_inlines(el.content) .. mark end
end

-- An element without a function here gives its content without markup.
local inlines = {
  Str = function(el)
    return (el.text:gsub('[~|]', '~%0'):gsub('([*/\\%[%]{}])%1', '~%1~%1')
      :gsub(':~/~/', '://'))
  end,
  Space = function() return ' ' end,
  SoftBreak = function() return ' ' end,
  LineBreak = function() return '\\\\ ' end,
  Strong = wrap '**',
  Emph = wrap '//',
  Code = function(el) return '{{{' .. el.text .. '}}}' end,
  Math = function(el) return '{{{' .. el.text .. '}}}' end,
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
  Image = function(el)
    return '{{' .. el.src .. '|' .. pandoc.utils.stringify(el.caption) .. '}}'
  end,
}

function write_inlines(list)
  local out = {}
  for _, el in ipairs(list) do
    local write = inlines[el.t]
    out[#out + 1] = write and write(el) or write_inlines(el.content or {})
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
        text[#text + 1] = write_blocks({ block }):gsub('\n+', ' ')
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
    out[n] = '|' .. mark .. write_blocks(cell):gsub('\n+', ' ')
  end
  return table.concat(out) .. '|'
end

local function paragraph(el)
  local text = write_inlines(el.content)
  -- ~ keeps the first character from starting a heading, a list, or a rule.
  if text:match('^[=#]') or text:match('^%*[^*]') or text:match('^%-%-%-%-') then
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
    local text = ('\n' .. el.text):gsub('\n}}}', '\n }}}')
    return '{{{' .. text .. '\n}}}'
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
