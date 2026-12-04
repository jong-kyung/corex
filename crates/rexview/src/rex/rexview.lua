-- "rexview install" wrote this file. To remove it, run "rexview uninstall".
--
-- These are your settings of rexview in Rex. To change one, uncomment and edit it,
-- then run "rex config reload". rexview doesn't change this file. The action is in
-- rexview_open.lua, which "rexview install" writes anew each time.
local settings = {
  -- key = "shift+cmd+r",    -- the key that opens and closes rexview, or false for none
  -- placement = "zoomed",   -- zoomed, split, overlay, or tab
  -- direction = "right",    -- of a split: right or down
  -- args = { "--agent", "pi" }, -- arguments rexview always starts with
}

-- rexview_open.lua has the action. If it fails to load, the rest of Rex's
-- configuration still loads, and the key says why.
local ok, err = pcall(function() require("rexview_open")(settings) end)
if not ok then
  rex.action{ name = "rexview_toggle", title = "Toggle rexview",
    run = function() error("rexview: " .. tostring(err), 0) end }
  local key = type(settings) == "table" and settings.key
  if key == nil then key = "shift+cmd+r" end
  if key then rex.bind(key, "rexview_toggle") end
end
