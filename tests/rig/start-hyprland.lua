-- start-hyprland in the rig, which has no Hyprland: `start-hyprland -- --config FILE` runs FILE,
-- Speshell's greeter/hyprland.lua, against a stand-in for Hyprland's `hl` API that notes what it
-- is told in hyprland.log in the runtime directory and runs its start hooks' commands, so the
-- login screen comes up on the rig's sway as speshell-greeter starts it.
local config
for i = 1, #arg do
    if arg[i] == "--config" then config = arg[i + 1] end
end
local log = assert(io.open((os.getenv("XDG_RUNTIME_DIR") or "/tmp") .. "/hyprland.log", "a"))
local function note(...)
    log:write(table.concat({ ... }, " "), "\n")
    log:flush()
end
local started = {}
hl = setmetatable({
    on = function(event, hook)
        note("on", event)
        if event == "hyprland.start" then table.insert(started, hook) end
    end,
    exec_cmd = function(command)
        note("exec_cmd", command)
        os.execute(command)
    end,
}, { __index = function(_, name) return function() note(name) end end })
note("config", config)
dofile(config)
for _, hook in ipairs(started) do hook() end
