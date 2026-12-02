pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.Notifications
import qs.display
import qs.input
import qs.lock
import qs.network
import qs.notifications
import qs.power

// What runs whether or not config.ini is valid: the notification server, so no app's
// notification is lost, the IPC targets behind the lock and the laptop's keys, one
// that tells `speshell` whether config.ini is valid, and Relaunch, which fixes one
// that changed. Runtime holds the rest.
Scope {
    id: root

    // A switch's IPC `set`, to on, off, or toggle: `apply` takes whether it's on, and
    // returns false when the switch couldn't change.
    function setSwitch(name, available, current, state, apply) {
        if (state !== "on" && state !== "off" && state !== "toggle")
            return "error: " + name + " takes on, off, or toggle, not " + state;
        if (!available)
            return "error: no " + name + " switch here";
        return apply(state === "toggle" ? !current : state === "on") !== false ? "" : "error: could not change " + name;
    }

    // A switch's IPC `get`: on or off, or the error `set` gives where there is none.
    function switchState(name, available, on) {
        return !available ? "error: no " + name + " switch here" : on ? "on" : "off";
    }

    NotificationServer {
        actionsSupported: true
        imageSupported: true
        persistenceSupported: true

        onNotification: notification => {
            notification.tracked = true;
            NotificationService.addNotification(notification);
        }
    }

    IpcHandler {
        target: "config"

        // "loading", "valid", or "invalid", for `speshell` to say why a target is missing.
        function status(): string { return ConfigService.status; }
    }

    IpcHandler {
        target: "shell"

        // Relaunch from the Power panel's header, once the reply has gone out.
        function relaunch(): void { Qt.callLater(PowerService.relaunch); }
    }

    IpcHandler {
        target: "lock"

        function lock(): void { LockService.lock(); }
        function get(): string { return LockService.locked ? "locked" : "unlocked"; }
    }

    // For laptop keys: each change shows the OSD. `state` is on, off, or toggle.
    IpcHandler {
        target: "brightness"

        function up(): void { BrightnessService.stepFromKey(1); }
        function down(): void { BrightnessService.stepFromKey(-1); }
        function set(percent: int): string {
            if (!BrightnessService.available)
                return "error: no backlight here";
            BrightnessService.setPercent(percent);
            BrightnessService.commit();
            OsdService.showLevel("brightness");
            return "";
        }
        function get(): string {
            return BrightnessService.available ? String(BrightnessService.percent) : "error: no backlight here";
        }
        function keyboard(): void { BrightnessService.cycleKeyboard(); }
    }

    IpcHandler {
        target: "awake"

        function set(state: string): string {
            return root.setSwitch("awake", true, IdleService.keepAwake, state, on => IdleService.setKeepAwake(on));
        }
        function get(): string { return root.switchState("awake", true, IdleService.keepAwake); }
    }

    IpcHandler {
        target: "touchpad"

        function set(state: string): string {
            return root.setSwitch("touchpad", InputService.available, InputService.touchpadEnabled, state,
                on => InputService.setFromKey(on));
        }
        function get(): string { return root.switchState("touchpad", InputService.available, InputService.touchpadEnabled); }
    }

    IpcHandler {
        target: "airplane"

        function set(state: string): string {
            return root.setSwitch("airplane", RadioService.available, RadioService.airplaneMode, state,
                on => RadioService.setAirplaneMode(on, true));
        }
        function get(): string { return root.switchState("airplane", RadioService.available, RadioService.airplaneMode); }
    }

    IpcHandler {
        target: "nightlight"

        function set(state: string): string {
            return root.setSwitch("nightlight", NightLightService.available, NightLightService.enabled, state,
                on => NightLightService.setFromKey(on));
        }
        function get(): string {
            return root.switchState("nightlight", NightLightService.available, NightLightService.enabled);
        }
    }
}
