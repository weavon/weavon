local function esc(text)
  return (tostring(text or "")
    :gsub("&", "&amp;")
    :gsub("<", "&lt;")
    :gsub(">", "&gt;")
    :gsub('"', "&quot;"))
end

local HEADING_SIZES = { "26px", "22px", "18px", "16px", "15px", "14px" }

local render_inlines
local render_blocks

local function render_inline(el)
  local t = el.t
  if t == "Str" then
    return esc(el.text)
  elseif t == "Space" or t == "SoftBreak" then
    return " "
  elseif t == "LineBreak" then
    return "<br>"
  elseif t == "Strong" then
    return '<strong style="font-weight:700;">' .. render_inlines(el.content) .. "</strong>"
  elseif t == "Emph" then
    return '<em style="font-style:italic;">' .. render_inlines(el.content) .. "</em>"
  elseif t == "Strikeout" then
    return '<del style="text-decoration:line-through;">' .. render_inlines(el.content) .. "</del>"
  elseif t == "Underline" then
    return '<u style="text-decoration:underline;">' .. render_inlines(el.content) .. "</u>"
  elseif t == "Superscript" then
    return '<sup style="font-size:75%;line-height:0;">' .. render_inlines(el.content) .. "</sup>"
  elseif t == "Subscript" then
    return '<sub style="font-size:75%;line-height:0;">' .. render_inlines(el.content) .. "</sub>"
  elseif t == "SmallCaps" then
    return '<span style="font-variant:small-caps;">' .. render_inlines(el.content) .. "</span>"
  elseif t == "Code" then
    return '<code style="font-family:Menlo,Consolas,monospace;font-size:13px;background-color:#f4f4f6;padding:1px 4px;border-radius:3px;">'
      .. esc(el.text) .. "</code>"
  elseif t == "Link" then
    local href = esc(el.target or "")
    return '<a href="' .. href .. '" style="color:#0b57d0;text-decoration:underline;">' .. render_inlines(el.content) .. "</a>"
  elseif t == "Image" then
    local src = esc(el.src or "")
    local alt = esc(pandoc.utils.stringify(el.caption or {}))
    return '<img src="' .. src .. '" alt="' .. alt .. '" style="display:block;border:0;max-width:100%;height:auto;">'
  elseif t == "Quoted" then
    local open_q = el.quotetype == "SingleQuote" and "'" or '"'
    return open_q .. render_inlines(el.content) .. open_q
  elseif t == "Span" then
    return "<span>" .. render_inlines(el.content) .. "</span>"
  elseif t == "Math" then
    return '<code style="font-family:Menlo,Consolas,monospace;font-size:13px;">' .. esc(el.text) .. "</code>"
  else
    return esc(pandoc.utils.stringify({ el }))
  end
end

render_inlines = function(list)
  local parts = {}
  for _, el in ipairs(list or {}) do
    table.insert(parts, render_inline(el))
  end
  return table.concat(parts, "")
end

local function render_table(tbl)
  local out = {
    '<table role="table" cellpadding="8" cellspacing="0" border="0" width="100%" style="border-collapse:collapse;margin:0 0 16px 0;font-size:14px;line-height:20px;color:#1f2328;">',
  }
  if tbl.head and tbl.head.rows and #tbl.head.rows > 0 then
    table.insert(out, "<thead>")
    for _, row in ipairs(tbl.head.rows) do
      table.insert(out, "<tr>")
      for _, cell in ipairs(row.cells) do
        local text = render_blocks(cell.contents, true)
        table.insert(out, '<th align="left" style="text-align:left;font-weight:700;background-color:#f6f8fa;border-bottom:2px solid #d0d7de;padding:8px;">' .. text .. "</th>")
      end
      table.insert(out, "</tr>")
    end
    table.insert(out, "</thead>")
  end
  table.insert(out, "<tbody>")
  for _, body in ipairs(tbl.bodies or {}) do
    for _, row in ipairs(body.body or {}) do
      table.insert(out, "<tr>")
      for _, cell in ipairs(row.cells) do
        local text = render_blocks(cell.contents, true)
        table.insert(out, '<td valign="top" style="border-bottom:1px solid #e5e7eb;padding:8px;">' .. text .. "</td>")
      end
      table.insert(out, "</tr>")
    end
  end
  table.insert(out, "</tbody></table>")
  return table.concat(out, "\n")
end

local function render_block(block, compact)
  local t = block.t
  if t == "Header" then
    local lvl = math.min(math.max(block.level or 1, 1), 6)
    local size = HEADING_SIZES[lvl]
    return string.format(
      '<h%d style="margin:20px 0 10px 0;font-family:Arial,Helvetica,sans-serif;font-size:%s;line-height:1.3;font-weight:700;color:#111827;">%s</h%d>',
      lvl, size, render_inlines(block.content), lvl
    )
  elseif t == "Para" then
    if compact then
      return render_inlines(block.content)
    end
    return '<p style="margin:0 0 14px 0;font-family:Arial,Helvetica,sans-serif;font-size:15px;line-height:24px;color:#1f2328;">'
      .. render_inlines(block.content) .. "</p>"
  elseif t == "Plain" then
    return render_inlines(block.content)
  elseif t == "BulletList" then
    local items = {}
    for _, item in ipairs(block.content) do
      table.insert(items, '<li style="margin:0 0 6px 0;font-family:Arial,Helvetica,sans-serif;font-size:15px;line-height:22px;color:#1f2328;">' .. render_blocks(item, true) .. "</li>")
    end
    return '<ul style="margin:0 0 14px 20px;padding:0;">\n' .. table.concat(items, "\n") .. "\n</ul>"
  elseif t == "OrderedList" then
    local items = {}
    for _, item in ipairs(block.content) do
      table.insert(items, '<li style="margin:0 0 6px 0;font-family:Arial,Helvetica,sans-serif;font-size:15px;line-height:22px;color:#1f2328;">' .. render_blocks(item, true) .. "</li>")
    end
    return '<ol style="margin:0 0 14px 20px;padding:0;">\n' .. table.concat(items, "\n") .. "\n</ol>"
  elseif t == "BlockQuote" then
    return '<table role="presentation" cellpadding="0" cellspacing="0" border="0" width="100%" style="margin:0 0 14px 0;"><tr><td style="border-left:4px solid #d0d7de;padding:6px 0 6px 14px;color:#4b5563;">'
      .. render_blocks(block.content, false) .. "</td></tr></table>"
  elseif t == "CodeBlock" then
    return '<pre style="margin:0 0 14px 0;padding:12px;background-color:#f6f8fa;border:1px solid #e5e7eb;font-family:Menlo,Consolas,monospace;font-size:13px;line-height:20px;color:#111827;white-space:pre-wrap;">'
      .. esc(block.text) .. "</pre>"
  elseif t == "HorizontalRule" then
    return '<hr style="border:0;border-top:1px solid #e5e7eb;margin:20px 0;">'
  elseif t == "Table" then
    return render_table(block)
  elseif t == "Div" then
    return render_blocks(block.content, compact)
  elseif t == "Figure" then
    return render_blocks(block.content, compact)
  else
    return ""
  end
end

render_blocks = function(blocks, compact)
  local parts = {}
  for _, block in ipairs(blocks or {}) do
    local rendered = render_block(block, compact)
    if rendered ~= "" then
      table.insert(parts, rendered)
    end
  end
  return table.concat(parts, "\n")
end

function Writer(doc, _opts)
  local title = pandoc.utils.stringify(doc.meta.title or "Newsletter")
  local subtitle = pandoc.utils.stringify(doc.meta.subtitle or "")
  local header = ""
  if doc.meta.title then
    header = '<h1 style="margin:0 0 8px 0;font-family:Arial,Helvetica,sans-serif;font-size:28px;line-height:34px;font-weight:700;color:#111827;">'
      .. esc(title) .. "</h1>"
    if subtitle ~= "" then
      header = header .. '\n<p style="margin:0 0 18px 0;font-family:Arial,Helvetica,sans-serif;font-size:15px;line-height:22px;color:#4b5563;">'
        .. esc(subtitle) .. "</p>"
    end
  end
  local body = render_blocks(doc.blocks, false)
  local lines = {
    "<!DOCTYPE html>",
    '<html lang="en" xmlns="http://www.w3.org/1999/xhtml">',
    "<head>",
    '  <meta charset="utf-8">',
    '  <meta name="viewport" content="width=device-width,initial-scale=1.0">',
    "  <title>" .. esc(title) .. "</title>",
    "</head>",
    '<body style="margin:0;padding:0;background-color:#f3f4f6;">',
    '<table role="presentation" cellpadding="0" cellspacing="0" border="0" width="100%" style="background-color:#f3f4f6;margin:0;padding:24px 0;">',
    "<tr><td align=\"center\">",
    '<!--[if mso]><table role="presentation" cellpadding="0" cellspacing="0" border="0" width="600" align="center"><tr><td><![endif]-->',
    '<table role="presentation" cellpadding="0" cellspacing="0" border="0" width="600" style="width:100%;max-width:600px;background-color:#ffffff;border:1px solid #e5e7eb;">',
    '<tr><td style="padding:24px 28px;font-family:Arial,Helvetica,sans-serif;font-size:15px;line-height:24px;color:#1f2328;">',
    header,
    body,
    "</td></tr>",
    "</table>",
    "<!--[if mso]></td></tr></table><![endif]-->",
    "</td></tr>",
    "</table>",
    "</body>",
    "</html>",
    "",
  }
  return table.concat(lines, "\n")
end
