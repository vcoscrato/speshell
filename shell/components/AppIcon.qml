import QtQuick
import QtQuick.Effects
import "Icons.js" as Icons

// An icon from icons/ by its name in Icons.js, tinted `iconColor`.
Item {
    id: root

    property string name: ""
    property color iconColor: Theme.text
    property real size: 20
    // Turns while something is busy, and stands upright again when it stops.
    property bool spinning: false
    readonly property string iconFile: root.name !== "" ? Icons.fileFor(root.name) : ""
    readonly property url iconSource: root.iconFile !== "" ? Qt.resolvedUrl("../icons/" + root.iconFile + ".svg") : ""

    width: root.size
    height: root.size
    visible: root.name !== ""

    // Upright once stopped: an animator writes its last angle back as it stops, after
    // anything set while it was still running.
    RotationAnimator on rotation {
        from: 0
        to: 360
        // A turn a second.
        duration: 1000
        loops: Animation.Infinite
        running: root.spinning && root.visible && Theme.motion
        onStopped: root.rotation = 0
    }

    Image {
        id: iconImage
        anchors.fill: parent
        source: root.iconSource
        sourceSize: Qt.size(Math.ceil(root.size * 4), Math.ceil(root.size * 4))
        fillMode: Image.PreserveAspectFit
        asynchronous: false
        smooth: true
        mipmap: true
        visible: false
    }

    MultiEffect {
        anchors.fill: parent
        source: iconImage
        brightness: 1
        colorization: 1
        colorizationColor: root.iconColor
    }
}
