pragma ComponentBehavior: Bound
import QtQuick
import qs.components
import "../components/Format.js" as Format

// The weather: the conditions now, the next hours, and the coming days, each day's
// range drawn on the week's.
Card {
    id: root

    // The location field shows under the header.
    property bool editingLocation: false
    // The time, so passing hours drop off between refreshes.
    property date now: new Date()

    readonly property var hours: WeatherService.hours
        .filter(hour => hour.time.getTime() + 3600 * 1000 > root.now.getTime())
        .slice(1, 9)

    readonly property var days: WeatherService.days
        .filter(day => day.endsAt > root.now.getTime())
        .slice(0, 7)

    readonly property var today: root.days.length > 0 ? root.days[0] : null
    // The next sunrise or sunset: { sunrise: bool, time: Date }, or null.
    readonly property var nextSun: {
        const now = root.now.getTime();
        for (const day of WeatherService.days) {
            if (day.sunrise.getTime() > now)
                return { sunrise: true, time: day.sunrise };
            if (day.sunset.getTime() > now)
                return { sunrise: false, time: day.sunset };
        }
        return null;
    }
    readonly property real weekLow: root.days.length > 0 ? Math.min.apply(null, root.days.map(day => day.low)) : 0
    readonly property real weekHigh: root.days.length > 0 ? Math.max.apply(null, root.days.map(day => day.high)) : 0
    // Each column of the days as wide as its widest entry, so the ranges line up at any
    // text scale.
    readonly property real dayNameWidth: root.widest(root.days.map((day, index) => index === 0 ? "Today" : Format.weekday(day.date)))
        + Theme.spacingSmall
    readonly property real dayLowWidth: root.widest(root.days.map(day => WeatherService.temperatureText(day.low)))
    readonly property real dayHighWidth: root.widest(root.days.map(day => WeatherService.temperatureText(day.high)))

    panel: "weather"

    headerActions: [
        // The place, which opens the location field.
        ActionButton {
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, root.width * 0.5)
            kind: "flat"
            compact: true
            iconName: "location"
            text: WeatherService.place || WeatherService.location || "Automatic"
            checked: root.editingLocation
            tooltipText: root.editingLocation ? "" : "Change location"
            onClicked: root.editingLocation ? root.editingLocation = false : root.editLocation()
        },

        HeaderButton {
            iconName: "refresh"
            busy: WeatherService.status === "loading"
            enabled: !busy
            tooltipText: "Refresh the weather"
            onClicked: WeatherService.refresh()
        }
    ]

    pinnedContent: Field {
        id: locationField
        visible: root.editingLocation
        autoFocus: true
        placeholder: "A city, or empty to locate by IP address"
        onAccepted: {
            root.editingLocation = false;
            WeatherService.setLocation(locationField.text.trim());
        }
        onCancelled: root.editingLocation = false
    }

    component Separator: Rectangle {
        visible: WeatherService.ready
        width: parent ? parent.width : 0
        height: Theme.separatorThickness
        color: Theme.separator
    }

    // A small icon and its value over what it measures.
    component Stat: Column {
        id: stat

        property string iconName: ""
        property string text: ""
        property string label: ""

        spacing: Theme.spacingMicro

        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: Theme.spacingTiny

            AppIcon {
                anchors.verticalCenter: parent.verticalCenter
                name: stat.iconName
                size: Theme.iconSizeSmall
                iconColor: Theme.subtextBright
            }

            Label {
                anchors.verticalCenter: parent.verticalCenter
                text: stat.text
                font.weight: Font.DemiBold
                font.features: { "tnum": 1 }
            }
        }

        Label {
            anchors.horizontalCenter: parent.horizontalCenter
            text: stat.label
            font.pixelSize: Theme.fontSizeMicro
            color: Theme.subtext
        }
    }

    function widest(texts) {
        return Math.max(0, ...texts.map(text => Math.ceil(dayMetrics.advanceWidth(text))));
    }

    // Types a new location into the field under the header, starting from the saved one.
    function editLocation() {
        locationField.text = WeatherService.location;
        root.editingLocation = true;
    }

    Component.onCompleted: WeatherService.refreshIfStale()

    // The days' text at its boldest, Today's, to measure their columns.
    FontMetrics {
        id: dayMetrics
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontSizeSmall
        font.weight: Font.DemiBold
    }

    FontMetrics {
        id: rainMetrics
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontSizeCaption
    }

    Timer {
        interval: 60 * 1000
        repeat: true
        running: true
        onTriggered: root.now = new Date()
    }

    // ── Loading, or why there is no forecast ──
    EmptyState {
        visible: !WeatherService.ready
        iconName: "weather-cloudy"
        busy: WeatherService.status === "loading" || WeatherService.status === ""
        title: WeatherService.status === "unknown" ? "No place called “" + WeatherService.location + "”"
            : WeatherService.status === "offline" ? "The weather is unavailable"
            : "Looking up the weather"
        detail: WeatherService.status === "unknown" ? "Try the nearest city."
            : WeatherService.status === "offline" ? "Speshell will try again in a few minutes."
            : ""
        actionLabel: WeatherService.status === "unknown" ? (root.editingLocation ? "" : "Change location")
            : WeatherService.status === "offline" ? "Try again"
            : ""
        actionIconName: WeatherService.status === "unknown" ? "location" : "refresh"
        onActivated: WeatherService.status === "unknown" ? root.editLocation() : WeatherService.refresh()
    }

    // ── Now ──
    Item {
        visible: WeatherService.ready
        width: parent.width
        height: nowRow.height

        Row {
            id: nowRow
            spacing: Theme.spacingMedium

            AppIcon {
                anchors.verticalCenter: parent.verticalCenter
                name: WeatherService.current.icon
                // As tall as the temperature beside it.
                size: Math.round(Theme.fontSizeHuge * 1.1)
                iconColor: Theme.accent
            }

            Label {
                role: "display"
                anchors.verticalCenter: parent.verticalCenter
                text: WeatherService.temperatureText(WeatherService.current.temperature)
                font.features: { "tnum": 1 }
            }
        }

        Column {
            anchors.left: nowRow.right
            anchors.leftMargin: Theme.spacingLarge
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.spacingMicro

            Label {
                role: "title"
                width: parent.width
                text: WeatherService.current.condition
                elide: Text.ElideRight
            }

            Label {
                width: parent.width
                text: "Feels like " + WeatherService.temperatureText(WeatherService.current.apparent)
                elide: Text.ElideRight
                color: Theme.subtextBright
            }

            Label {
                visible: root.today !== null
                width: parent.width
                text: root.today ? "High " + WeatherService.temperatureText(root.today.high)
                    + " · Low " + WeatherService.temperatureText(root.today.low) : ""
                elide: Text.ElideRight
                font.features: { "tnum": 1 }
                color: Theme.subtext
            }
        }
    }

    Row {
        visible: WeatherService.ready
        width: parent.width

        Stat {
            width: parent.width / 4
            iconName: "weather-humidity"
            text: Math.round(WeatherService.current.humidity) + "%"
            label: "Humidity"
        }

        Stat {
            width: parent.width / 4
            iconName: "weather-wind"
            text: Math.round(WeatherService.current.wind) + " " + WeatherService.windUnit
            label: "Wind"
        }

        Stat {
            width: parent.width / 4
            iconName: "weather-rain-chance"
            text: (root.today ? Math.round(root.today.rain) : 0) + "%"
            label: "Rain today"
        }

        Stat {
            width: parent.width / 4
            iconName: root.nextSun && root.nextSun.sunrise ? "weather-sunrise" : "weather-sunset"
            text: root.nextSun ? Format.time(root.nextSun.time) : "–"
            label: root.nextSun && root.nextSun.sunrise ? "Sunrise" : "Sunset"
        }
    }

    Separator {}

    // ── The next hours ──

    Row {
        visible: WeatherService.ready
        width: parent.width

        Repeater {
            model: root.hours

            delegate: Column {
                id: hour

                required property var modelData

                width: parent.width / Math.max(1, root.hours.length)
                spacing: Theme.spacingTiny

                Label {
                    role: "caption"
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: Format.time(hour.modelData.time)
                    font.features: { "tnum": 1 }
                }

                AppIcon {
                    anchors.horizontalCenter: parent.horizontalCenter
                    name: hour.modelData.icon
                    size: Theme.iconSizeMedium
                    iconColor: Theme.subtextBright
                }

                Label {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: WeatherService.temperatureText(hour.modelData.temperature)
                    font.weight: Font.DemiBold
                    font.features: { "tnum": 1 }
                }

                // Kept for every hour, so the row stays level.
                Label {
                    anchors.horizontalCenter: parent.horizontalCenter
                    opacity: hour.modelData.rain >= 10 ? 1 : 0
                    text: hour.modelData.rain + "%"
                    font.pixelSize: Theme.fontSizeMicro
                    font.features: { "tnum": 1 }
                    color: Theme.sky
                }
            }
        }
    }

    Separator {}

    // ── The coming days ──
    Column {
        visible: WeatherService.ready
        width: parent.width

        Repeater {
            model: root.days

            delegate: Item {
                id: day

                required property var modelData
                required property int index

                width: parent.width
                height: Math.max(Theme.controlHeightSmall + Theme.spacingTiny, dayName.implicitHeight + Theme.spacingSmall)

                Label {
                    id: dayName
                    anchors.verticalCenter: parent.verticalCenter
                    width: root.dayNameWidth
                    text: day.index === 0 ? "Today" : Format.weekday(day.modelData.date)
                    font.weight: day.index === 0 ? Font.DemiBold : Font.Normal
                    color: day.index === 0 ? Theme.accent : Theme.text
                }

                AppIcon {
                    id: dayIcon
                    anchors.left: dayName.right
                    anchors.verticalCenter: parent.verticalCenter
                    name: day.modelData.icon
                    size: Theme.iconSizeMedium
                    iconColor: Theme.subtextBright
                }

                Label {
                    id: dayRain
                    role: "caption"
                    anchors.left: dayIcon.right
                    anchors.leftMargin: Theme.spacingTiny
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.ceil(rainMetrics.advanceWidth("100%"))
                    opacity: day.modelData.rain >= 20 ? 1 : 0
                    text: Math.round(day.modelData.rain) + "%"
                    font.features: { "tnum": 1 }
                    color: Theme.sky
                }

                Label {
                    id: dayLow
                    anchors.left: dayRain.right
                    anchors.leftMargin: Theme.spacingSmall
                    anchors.verticalCenter: parent.verticalCenter
                    width: root.dayLowWidth
                    horizontalAlignment: Text.AlignRight
                    text: WeatherService.temperatureText(day.modelData.low)
                    font.features: { "tnum": 1 }
                    color: Theme.subtext
                }

                // The day's low to high, on the week's scale.
                Item {
                    anchors.left: dayLow.right
                    anchors.leftMargin: Theme.spacingSmall
                    anchors.right: dayHigh.left
                    anchors.rightMargin: Theme.spacingSmall
                    anchors.verticalCenter: parent.verticalCenter
                    height: Theme.spacingTiny

                    Rectangle {
                        anchors.fill: parent
                        radius: height / 2
                        color: Theme.controlFill
                    }

                    Rectangle {
                        readonly property real span: Math.max(1, root.weekHigh - root.weekLow)

                        x: Math.min(Math.max(0, parent.width - height),
                            Math.max(0, parent.width * (day.modelData.low - root.weekLow) / span))
                        width: Math.min(parent.width - x,
                            Math.max(height, parent.width * (day.modelData.high - day.modelData.low) / span))
                        height: parent.height
                        radius: height / 2
                        gradient: Gradient {
                            orientation: Gradient.Horizontal
                            GradientStop { position: 0; color: Theme.alpha(Theme.accent, 0.45) }
                            GradientStop { position: 1; color: Theme.accent }
                        }
                    }
                }

                Label {
                    id: dayHigh
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    width: root.dayHighWidth
                    horizontalAlignment: Text.AlignRight
                    text: WeatherService.temperatureText(day.modelData.high)
                    font.weight: Font.DemiBold
                    font.features: { "tnum": 1 }
                }
            }
        }
    }
}
