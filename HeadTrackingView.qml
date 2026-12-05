pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.Commons
import "SensorVisuals.js" as Visuals

Item {
  id: headView
  required property var colors
  property string state: "off"
  property var pitch: null
  property var yaw: null
  property var roll: null
  property bool activePanel: true

  readonly property bool isActive: state === "active"
  readonly property real targetPitch: typeof pitch === "number" && isFinite(pitch) ? pitch : 0
  readonly property real targetYaw: typeof yaw === "number" && isFinite(yaw) ? yaw : 0
  readonly property real targetRoll: typeof roll === "number" && isFinite(roll) ? roll : 0

  property real displayPitch: targetPitch
  property real displayYaw: targetYaw
  property real displayRoll: targetRoll

  Behavior on displayPitch {
    enabled: headView.activePanel && !Style.reduceMotion
    NumberAnimation { duration: Style.duration(110); easing.type: Easing.OutCubic }
  }
  Behavior on displayYaw {
    enabled: headView.activePanel && !Style.reduceMotion
    NumberAnimation { duration: Style.duration(110); easing.type: Easing.OutCubic }
  }
  Behavior on displayRoll {
    enabled: headView.activePanel && !Style.reduceMotion
    NumberAnimation { duration: Style.duration(110); easing.type: Easing.OutCubic }
  }

  implicitHeight: Style.space(176)

  Rectangle {
    anchors.fill: parent
    anchors.leftMargin: Style.spacing.controlPaddingX
    anchors.rightMargin: Style.spacing.controlPaddingX
    radius: Style.cornerRadius
    color: headView.colors.toggleOffFill
    border.width: Style.spacing.hairline
    border.color: headView.colors.toggleOff

    Canvas {
      id: headCanvas
      anchors.fill: parent
      anchors.margins: Style.spacing.xs

      onPaint: {
        var ctx = getContext("2d")
        ctx.reset()
        var w = width
        var h = height
        if (w <= 8 || h <= 8) return

        var fg = headView.colors.foreground
        var quiet = headView.colors.quiet
        var accent = headView.colors.toggleOnKnob
        var podColor = headView.colors.lowBattery

        var cx = w / 2
        var cy = h / 2
        var reticleR = Math.min(w, h) * 0.40

        // Subtle reticle & horizon crosshairs.
        ctx.save()
        ctx.strokeStyle = Qt.rgba(quiet.r, quiet.g, quiet.b, 0.22)
        ctx.lineWidth = 1
        ctx.beginPath()
        ctx.arc(cx, cy, reticleR, 0, Math.PI * 2)
        ctx.moveTo(cx - reticleR * 1.15, cy)
        ctx.lineTo(cx + reticleR * 1.15, cy)
        ctx.moveTo(cx, cy - reticleR * 1.15)
        ctx.lineTo(cx, cy + reticleR * 1.15)
        ctx.stroke()
        ctx.restore()

        var mesh = Visuals.projectHeadMesh(
          headView.displayPitch,
          headView.displayYaw,
          headView.displayRoll,
          w,
          h
        )

        var dimFactor = headView.isActive ? 1.0 : 0.45

        for (var i = 0; i < mesh.edges.length; i++) {
          var edge = mesh.edges[i]
          var d = edge.depth01
          if (edge.role === "accent") {
            ctx.strokeStyle = Qt.rgba(accent.r, accent.g, accent.b, (0.38 + 0.62 * d) * dimFactor)
            ctx.lineWidth = 1.2 + 0.8 * d
          } else if (edge.role === "pod") {
            ctx.strokeStyle = Qt.rgba(podColor.r, podColor.g, podColor.b, (0.32 + 0.63 * d) * dimFactor)
            ctx.lineWidth = 1.1 + 0.6 * d
          } else {
            ctx.strokeStyle = Qt.rgba(fg.r, fg.g, fg.b, (0.16 + 0.64 * d) * dimFactor)
            ctx.lineWidth = 0.8 + 0.7 * d
          }
          ctx.beginPath()
          ctx.moveTo(edge.x1, edge.y1)
          ctx.lineTo(edge.x2, edge.y2)
          ctx.stroke()
        }

        for (var j = 0; j < mesh.nodes.length; j++) {
          var node = mesh.nodes[j]
          if (node.depth01 <= 0.45) continue
          var base = node.role === "pod" ? podColor : (node.role === "accent" ? accent : fg)
          ctx.fillStyle = Qt.rgba(base.r, base.g, base.b, (0.55 + 0.45 * node.depth01) * dimFactor)
          ctx.beginPath()
          ctx.arc(node.x, node.y, node.role === "mesh" ? 1.6 : 2.1, 0, Math.PI * 2)
          ctx.fill()
        }
      }

      onWidthChanged: if (visible && headView.activePanel) requestPaint()
      onHeightChanged: if (visible && headView.activePanel) requestPaint()
      onVisibleChanged: if (visible && headView.activePanel) requestPaint()
      Component.onCompleted: if (visible && headView.activePanel) requestPaint()
    }

    Text {
      anchors.top: parent.top
      anchors.left: parent.left
      anchors.margins: Style.spacing.sm
      textFormat: Text.PlainText
      text: headView.isActive ? "MECHWIRE · LIVE" : "MECHWIRE · WAITING"
      color: headView.colors.quiet
      font.family: Style.font.family
      font.pixelSize: Style.font.caption
      font.bold: true
    }

    RowLayout {
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.bottom: parent.bottom
      anchors.leftMargin: Style.spacing.sm
      anchors.rightMargin: Style.spacing.sm
      anchors.bottomMargin: Style.spacing.xs
      spacing: Style.spacing.md

      Text {
        textFormat: Text.PlainText
        text: "P " + Visuals.formatSignedDegrees(headView.pitch)
        color: headView.isActive ? headView.colors.foreground : headView.colors.quiet
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
      }

      Text {
        textFormat: Text.PlainText
        text: "Y " + Visuals.formatSignedDegrees(headView.yaw)
        color: headView.isActive ? headView.colors.foreground : headView.colors.quiet
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
      }

      Text {
        textFormat: Text.PlainText
        text: "R " + Visuals.formatSignedDegrees(headView.roll)
        color: headView.isActive ? headView.colors.foreground : headView.colors.quiet
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
      }

      Item { Layout.fillWidth: true }
    }
  }

  onDisplayPitchChanged: if (headCanvas.visible && activePanel) headCanvas.requestPaint()
  onDisplayYawChanged: if (headCanvas.visible && activePanel) headCanvas.requestPaint()
  onDisplayRollChanged: if (headCanvas.visible && activePanel) headCanvas.requestPaint()
  onStateChanged: if (headCanvas.visible && activePanel) headCanvas.requestPaint()
  onColorsChanged: if (headCanvas.visible && activePanel) headCanvas.requestPaint()
  onActivePanelChanged: if (headCanvas.visible && activePanel) headCanvas.requestPaint()
}
