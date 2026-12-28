local function parse_seconds(raw)
  local text = tostring(raw or ""):gsub("^%s+", ""):gsub("%s+$", "")
  if text == "" then
    return nil
  end
  local h, m, s = text:match("^(%d+):(%d+):(%d+%.?%d*)$")
  if h then
    return tonumber(h) * 3600 + tonumber(m) * 60 + tonumber(s)
  end
  local mm, ss = text:match("^(%d+):(%d+%.?%d*)$")
  if mm then
    return tonumber(mm) * 60 + tonumber(ss)
  end
  return tonumber(text)
end

local function smpte(seconds, fps)
  local total_frames = math.floor(seconds * fps + 0.5)
  if total_frames < 0 then
    total_frames = 0
  end
  local frames = total_frames % fps
  local total_secs = math.floor(total_frames / fps)
  local secs = total_secs % 60
  local mins = math.floor(total_secs / 60) % 60
  local hours = math.floor(total_secs / 3600)
  return string.format("%02d:%02d:%02d:%02d", hours, mins, secs, frames)
end

local function cell_text(cell)
  return (pandoc.utils.stringify(cell.contents):gsub("^%s+", ""):gsub("%s+$", ""))
end

local function extract_cuts(doc)
  local cuts = {}
  local default_source = pandoc.utils.stringify(doc.meta.source or "source.wav")
  for _, block in ipairs(doc.blocks) do
    if block.t == "Table" then
      local headers = {}
      if block.head and block.head.rows and #block.head.rows > 0 then
        for i, cell in ipairs(block.head.rows[1].cells) do
          headers[i] = cell_text(cell):lower()
        end
      end
      for _, body in ipairs(block.bodies) do
        for _, row in ipairs(body.body) do
          local fields = {}
          for i, cell in ipairs(row.cells) do
            local key = headers[i] or tostring(i)
            fields[key] = cell_text(cell)
          end
          local start_s = parse_seconds(fields["in"] or fields["start"] or fields["2"])
          local end_s = parse_seconds(fields["out"] or fields["end"] or fields["3"])
          if start_s and end_s and end_s > start_s then
            local mode = (fields["precision"] or fields["mode"] or fields["timing"] or "cue-only"):lower()
            table.insert(cuts, {
              source = fields["source"] or fields["clip"] or fields["1"] or default_source,
              reel = fields["reel"] or "AX",
              start_s = start_s,
              end_s = end_s,
              cue_only = (mode ~= "word" and mode ~= "words" and mode ~= "sample" and mode ~= "frame"),
              note = fields["note"] or fields["notes"] or "",
            })
          end
        end
      end
    end
  end
  return cuts
end

function Writer(doc, _opts)
  local title = pandoc.utils.stringify(doc.meta.title or "Weavon Edit")
  local fps = tonumber(pandoc.utils.stringify(doc.meta.fps or "30")) or 30
  if fps <= 0 then
    fps = 30
  end
  local cuts = extract_cuts(doc)
  local lines = {
    "TITLE: " .. title,
    "FCM: NON-DROP FRAME",
    "",
  }
  local record_cursor = 0.0
  for index, cut in ipairs(cuts) do
    local duration = cut.end_s - cut.start_s
    local reel = string.sub(tostring(cut.reel):gsub("%s+", ""), 1, 8)
    if reel == "" then
      reel = "AX"
    end
    local entry = string.format(
      "%03d  %-8s AA/V  C        %s %s %s %s",
      index,
      reel,
      smpte(cut.start_s, fps),
      smpte(cut.end_s, fps),
      smpte(record_cursor, fps),
      smpte(record_cursor + duration, fps)
    )
    table.insert(lines, entry)
    table.insert(lines, "* FROM CLIP NAME: " .. cut.source)
    if cut.cue_only then
      table.insert(lines, "* WARNING: CUE-ONLY CUT")
    end
    if cut.note ~= "" then
      table.insert(lines, "* COMMENT: " .. cut.note)
    end
    table.insert(lines, "")
    record_cursor = record_cursor + duration
  end
  return table.concat(lines, "\n")
end
