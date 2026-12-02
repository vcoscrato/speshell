//@ pragma UseQApplication
//@ pragma AppId speshell
pragma ComponentBehavior: Bound
import Quickshell
import QtQuick
import qs.components
import qs.core
import qs.display
import qs.input
import qs.lock
import qs.network
import qs.power
import qs.themes

ShellRoot {
    id: root

    // No reload when a file changes, as a package upgrade writes them all: a reload
    // would start every service over, the lock among them. Relaunch, in the Power
    // panel's header, starts Speshell again.
    settings.watchFiles: false

    // Services that act on their own, created first rather than when the bar first
    // reads them: idling, the battery's warnings, the backlight, the lid, the radios and
    // touchpad that keys switch, and the night light. They run with the defaults while
    // config.ini is invalid, so the session still locks.
    readonly property var autonomousServices: [IdleService, BatteryService, BrightnessService, LidService,
        RadioService, InputService, NightLightService]

    Binding {
        target: Theme
        property: "textScale"
        value: ConfigService.settings.appearance.textScale
    }

    Binding {
        target: Theme
        property: "paletteOverride"
        value: ThemeService.shownColors
    }

    // Saver keeps the interface still.
    Binding {
        target: Theme
        property: "motion"
        value: PowerService.mode !== "saver"
    }

    LazyLoader {
        active: ConfigService.valid

        component: Runtime {}
    }

    ConfigErrorWindow {
        active: ConfigService.invalid
    }

    // The notification server, the laptop's keys, the session lock, and the polkit agent
    // work while config.ini is invalid, too.
    Daemon {}

    LockScreen {}

    AuthPrompt {}

    Component.onCompleted: ConfigService.load()
}
