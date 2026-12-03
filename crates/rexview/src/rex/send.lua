-- rexview runs this with "rex do -e" to find an agent's terminal and paste into it.

local TERM = "com.superlogical.terminal"
local AGENTS = { codex = "Codex", claude = "Claude Code", pi = "Pi" }

-- A failed Rex call returns nil and an error message.
local function must(res, err)
  if err ~= nil then error(err, 0) end
  return res
end

-- The agent running in front in the block, by its program's name, and where it runs.
local function agent_in(id)
  local ok, p = pcall(function()
    return must(rex.block.call(TERM, "process", { block_id = id }))
  end)
  if not ok then return nil end
  local front = p.foreground or {}
  local name = (front.argv0 or ""):match("([^/]+)$") or ""
  return AGENTS[name], front.cwd
end

-- The agents to send to: the one in the block rexview was opened from, or else every
-- one in the session that runs in the repository.
rex.action{
  name = "rexview_agents",
  title = "rexview: agents",
  args = { from = "string?", root = "string", own = "string?" },
  run = function(ctx, args)
    if args.from ~= nil then
      local agent = agent_in(args.from)
      if agent ~= nil then return { { block = args.from, agent = agent } } end
    end
    local found = {}
    for _, b in ipairs(must(rex.session.list_blocks{}).blocks or {}) do
      if b.creator_name == TERM and b.block_id ~= args.own then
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
