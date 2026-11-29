-- "corex install" wrote this file. To remove it, run "corex uninstall".
--
-- These are your settings of corex in Rex. To change one, uncomment and edit it,
-- then run "rex config reload". corex doesn't change this file. The action is in
-- corex_open.lua, which "corex install" writes anew each time.
local settings = {
  -- key = "shift+cmd+r",    -- the key that opens and closes corex, or false for none
  -- placement = "overlay",  -- overlay, tab, split, or zoomed
  -- direction = "right",    -- of a split: right or down
  -- args = { "-w" },        -- arguments corex always starts with
}

-- corex_open.lua has the action. If it fails to load, the rest of Rex's
-- configuration still loads, and the key says why.
local ok, err = pcall(function() require("corex_open")(settings) end)
if not ok then
  rex.action{ name = "corex_toggle", title = "Toggle corex",
    run = function() error("corex: " .. tostring(err), 0) end }
  local key = type(settings) == "table" and settings.key
  if key == nil then key = "shift+cmd+r" end
  if key then rex.bind(key, "corex_toggle") end
end
