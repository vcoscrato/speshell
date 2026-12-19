-- Speshell's login screen on Hyprland, which `speshell-greeter --host hyprland` starts:
-- only the greeter runs, and Hyprland exits with it, however it ends.
--
-- The keyboard is the system's, which the launcher reads from localectl's X11 settings.
-- /etc/speshell/greeter.lua, when present, runs last: monitors, input, or any other
-- Hyprland setting for the login screen.

hl.config({
    input = {
        kb_layout = os.getenv("XKB_DEFAULT_LAYOUT") or "us",
        kb_variant = os.getenv("XKB_DEFAULT_VARIANT") or "",
        kb_model = os.getenv("XKB_DEFAULT_MODEL") or "",
        kb_options = os.getenv("XKB_DEFAULT_OPTIONS") or "",
    },
    animations = {
        enabled = false,
    },
    misc = {
        disable_hyprland_logo = true,
        force_default_wallpaper = 0,
    },
    ecosystem = {
        no_update_news = true,
        no_donation_nag = true,
    },
})

local overrides = io.open("/etc/speshell/greeter.lua")
if overrides then
    overrides:close()
    dofile("/etc/speshell/greeter.lua")
end

hl.on("hyprland.start", function()
    hl.exec_cmd("speshell --greeter; hyprctl dispatch 'hl.dsp.exit()'")
end)
