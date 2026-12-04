-- rexview runs these actions with "rex do SCRIPT --action": to find an agent's terminal
-- and paste into it, to open its settings, and to take its pane's focus.

local TERM = "com.superlogical.terminal"
local AGENTS = { codex = "Codex", claude = "Claude Code", pi = "Pi" }

-- A failed Rex call returns nil and an error message.
local function must(res, err)
  if err ~= nil then error(err, 0) end
  return res
end

local function agent_in(id)
  local ok, p = pcall(function()
    return must(rex.block.call(TERM, "process", { block_id = id }))
  end)
  if not ok then return nil end
  local front = p.foreground or {}
  local name = (front.argv0 or ""):match("([^/]+)$") or ""
  return AGENTS[name], front.cwd
end

rex.action{
  name = "rexview_agents",
  title = "rexview: agents",
  args = { from = "string?", root = "string", own = "string" },
  run = function(ctx, args)
    if args.from ~= nil then
      local agent = agent_in(args.from)
      if agent ~= nil then return { { block = args.from, agent = agent } } end
    end
    local found = {}
    for _, b in ipairs(must(rex.session.list_blocks{}).blocks or {}) do
      -- The block rexview was opened from has no agent by now.
      if b.creator_name == TERM and b.block_id ~= args.own and b.block_id ~= args.from then
        local agent, cwd = agent_in(b.block_id)
        local inside = cwd ~= nil
          and (cwd == args.root or cwd:sub(1, #args.root + 1) == args.root .. "/")
        if agent ~= nil and inside then
          table.insert(found, { block = b.block_id, agent = agent })
        end
      end
    end
    return found
  end,
}

-- Pastes the text into the block, for the reviewer to send. A program that doesn't
-- take pastes would send each line as it came, so it gets nothing.
rex.action{
  name = "rexview_send",
  title = "rexview: send",
  args = { block = "string", text = "string" },
  run = function(ctx, args)
    local pastes = false
    for _, mode in ipairs(must(rex.block.call(TERM, "modes", { block_id = args.block })).modes or {}) do
      if mode.name == "bracketed_paste" then pastes = mode.set end
    end
    if not pastes then error("it doesn't take a paste", 0) end
    must(rex.block.call(TERM, "write", {
      block_id = args.block,
      data = "\27[200~" .. args.text .. "\27[201~",
    }))
    return {}
  end,
}

local SETTINGS = "rexview settings"

rex.action{
  name = "rexview_settings",
  title = "rexview: settings",
  args = { program = "string", path = "string" },
  run = function(ctx, args)
    for _, b in ipairs(must(rex.session.list_blocks{}).blocks or {}) do
      if b.creator_name == TERM and b.label == SETTINGS then
        return { block = b.block_id, opened = false }
      end
    end
    local opened = must(rex.session.new_layer{
      bounds = { 0.15, 0.1, 0.7, 0.8 },
      layout = rex.layout.block{
        flavor = TERM .. ".shell",
        label = SETTINGS,
        options = { command = { args.program, "settings", args.path } },
      },
      focus = true,
    })
    return { block = opened.block_ids[1], opened = true }
  end,
}

-- The Rex app gives focus back to the block its palette opened over once the palette
-- closes, which can come after rexview starts, so the pane takes it back for a moment.
rex.action{
  name = "rexview_focus",
  title = "rexview: focus",
  args = { block = "string", from = "string?", zoom = "boolean" },
  run = function(ctx, args)
    local function take()
      if args.zoom then
        must(rex.session.zoom_block{ block_id = args.block, zoom = true })
      else
        must(rex.session.focus_block{ block_id = args.block })
      end
    end
    local function from_has_focus()
      for _, w in ipairs(must(rex.session.view{}).windows or {}) do
        if w.focused_block_id == args.from then return true end
      end
      return false
    end
    take()
    if args.from == nil then return {} end
    for _ = 1, 20 do
      rex.sleep(0.1)
      if from_has_focus() then take() end
    end
    return {}
  end,
}
