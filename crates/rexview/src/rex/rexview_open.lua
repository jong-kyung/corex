-- "rexview install" writes this code under the line that sets BIN, the path of rexview.

local PLACEMENTS = { overlay = true, tab = true, split = true, zoomed = true }
local DIRECTIONS = { right = "horizontal", down = "vertical" }
local TERM = "com.superlogical.terminal"
local LABEL = "rexview"

-- A failed Rex call returns nil and an error message.
local function must(res, err)
  if err ~= nil then error(err, 0) end
  return res
end

local function process(id)
  return must(rex.block.call(TERM, "process", { block_id = id }))
end

-- The blocks this action opened that still run rexview.
local function opened()
  local ids = {}
  for _, b in ipairs(must(rex.session.list_blocks{}).blocks or {}) do
    if b.creator_name == TERM and b.label == LABEL then
      local fg = process(b.block_id).foreground
      if fg ~= nil and fg.name == "rexview" then table.insert(ids, b.block_id) end
    end
  end
  return ids
end

-- The words of a target as a shell reads them, so a quoted or escaped path with
-- spaces stays one word, as in: "/tmp/my repo" or /tmp/my\ repo.
local function words(text)
  local out, word, started, quote, escaped = {}, {}, false, nil, false
  for c in text:gmatch(".") do
    if escaped then
      -- Within double quotes, a backslash escapes only what it does in a shell.
      if quote == '"' and not c:match('[$`"\\\n]') then table.insert(word, "\\") end
      table.insert(word, c)
      escaped = false
    elseif c == "\\" and quote ~= "'" then
      escaped, started = true, true
    elseif quote ~= nil then
      if c == quote then quote = nil else table.insert(word, c) end
    elseif c == '"' or c == "'" then
      quote, started = c, true
    elseif c:match("%s") then
      if started then
        table.insert(out, table.concat(word))
        word, started = {}, false
      end
    else
      table.insert(word, c)
      started = true
    end
  end
  if quote ~= nil or escaped then error("unfinished quote in: " .. text, 0) end
  if started then table.insert(out, table.concat(word)) end
  return out
end

-- What to review, asked in the command palette: nil when the reviewer cancels,
-- and no words for local changes, also when the palette can't ask.
local function ask_target()
  if rex.ui == nil or rex.ui.input == nil then return {} end
  local text, why = rex.ui.input{
    title = "Review with rexview",
    placeholder = "Local changes, or a commit, a branch, a range, or pr 12",
  }
  if text == nil then
    if why == "cancelled" then return nil end
    return {}
  end
  return words(text)
end

local function check_placement(placement)
  if not PLACEMENTS[placement] then
    error("unknown placement " .. tostring(placement)
      .. "; use overlay, tab, split, or zoomed", 0)
  end
end

-- The arguments to start with, less -w when the words give a walkthrough file, which
-- rexview takes in place of writing one.
local function without_walkthrough_flag(args, words)
  local file = false
  for _, word in ipairs(words) do
    if word == "--walkthrough-file" or word:sub(1, 19) == "--walkthrough-file=" then file = true end
  end
  local kept = {}
  for _, arg in ipairs(args) do
    if not (file and (arg == "-w" or arg == "--walkthrough")) then table.insert(kept, arg) end
  end
  return kept
end

-- by_setting lets the walkthrough setting decide on a walkthrough, where the words alone
-- do otherwise.
local function open(ctx, opts, words, by_setting)
  local cwd = opts.cwd
  if cwd == nil and ctx.block_id ~= nil then
    local p = process(ctx.block_id)
    cwd = (p.foreground or {}).cwd or (p.child or {}).cwd
  end
  -- rexview opens in this pane rather than asking for another.
  local command = { BIN, "--here" }
  if by_setting then table.insert(command, "--by-setting") end
  -- rexview zooms its pane again once it starts, after the app has given focus back
  -- to the block the palette opened over, which undoes a zoom.
  if opts.placement == "zoomed" then table.insert(command, "--zoom") end
  -- The block rexview is opened from, such as an agent's, takes its comments.
  if ctx.block_id ~= nil then
    table.insert(command, "--from-block")
    table.insert(command, ctx.block_id)
  end
  for _, arg in ipairs(without_walkthrough_flag(opts.args, words)) do
    table.insert(command, arg)
  end
  for _, word in ipairs(words) do table.insert(command, word) end
  -- The shell flavor gives rexview the login environment, such as EDITOR and PATH.
  -- A rexview that fails within a minute, such as outside a repository, leaves
  -- its terminal open, so the error can be read.
  local node = rex.layout.block{
    flavor = TERM .. ".shell",
    label = LABEL,
    options = {
      command = command,
      cwd = cwd,
      exit = { quick_exit_threshold_ms = 60000 },
    },
  }
  if opts.placement == "tab" then
    return must(rex.session.new_window{ window_label = LABEL, layout = node })
  elseif opts.placement == "overlay" then
    return must(rex.session.new_layer{
      bounds = { 0.04, 0.04, 0.92, 0.92 },
      layout = node,
      focus = true,
    })
  end
  local s = must(rex.session.new_split{
    anchor_id = ctx.block_id,
    direction = DIRECTIONS[opts.direction],
    side = "after",
    ratio = 0.5,
    focus = true,
    layout = node,
  })
  if opts.placement == "zoomed" then
    must(rex.session.zoom_block{ block_id = s.block_ids[1], zoom = true })
  end
  return s
end

return function(settings)
  if type(settings) ~= "table" then
    error("settings must be a table, as in: local settings = { }", 0)
  end
  local key = settings.key
  if key == nil then key = "shift+cmd+r" end
  local opts = {
    placement = settings.placement or "split",
    direction = settings.direction or "right",
    args = settings.args or {},
  }
  check_placement(opts.placement)
  if not DIRECTIONS[opts.direction] then
    error("unknown direction " .. tostring(opts.direction) .. "; use right or down", 0)
  end
  if type(opts.args) ~= "table" then
    error("args must be a list, as in: args = { \"-w\" }", 0)
  end

  local function close(ctx, ids)
    for _, id in ipairs(ids) do
      must(rex.call("block.close", { session_id = ctx.session_id, block_id = id }))
    end
  end

  local function opts_for(args)
    local placement = args.placement or opts.placement
    check_placement(placement)
    return { placement = placement, direction = opts.direction, args = opts.args, cwd = args.cwd }
  end

  rex.action{
    name = "rexview_toggle",
    title = "Toggle rexview",
    description = "Review changes, with an LLM walkthrough as the settings say, and close the review again",
    category = "rexview",
    keywords = "diff review git pull request walkthrough",
    args = { placement = "string?", target = "string?" },
    run = function(ctx, args)
      local ids = opened()
      if #ids > 0 then
        close(ctx, ids)
        return { closed = ids }
      end
      local options = opts_for(args)
      local target
      if args.target ~= nil then
        target = words(args.target)
      else
        target = ask_target()
        if target == nil then return end
      end
      return open(ctx, options, target, true)
    end,
  }

  rex.action{
    name = "rexview_open",
    title = "Open rexview",
    description = "Review changes, in place of a review rexview already shows",
    category = "rexview",
    keywords = "diff review git pull request walkthrough agent",
    args = { placement = "string?", target = "string?", cwd = "string?" },
    run = function(ctx, args)
      local options = opts_for(args)
      local target = words(args.target or "")
      -- The new review opens first, so the block it was asked from, which may be the
      -- review it replaces, can still tell where to open it.
      local ids = opened()
      local result = open(ctx, options, target)
      close(ctx, ids)
      return result
    end,
  }
  if key then rex.bind(key, "rexview_toggle") end
end
