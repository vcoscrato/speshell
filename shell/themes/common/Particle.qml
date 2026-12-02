import QtQuick

// A Particles delegate: its `age` (0..1 over its life), and the `kind` and `seed` emit()
// gives it, with its size, as uniforms.
ShaderEffect {
    property real age: 0
    property real seed: 0
    property real kind: 0
    property real size: width
}
