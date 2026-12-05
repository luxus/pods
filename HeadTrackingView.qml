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

  implicitHeight: Style.space(204)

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

      function lerpRgb(c1, c2, t) {
        var u = Math.max(0, Math.min(1, t))
        return {
          r: c1.r + (c2.r - c1.r) * u,
          g: c1.g + (c2.g - c1.g) * u,
          b: c1.b + (c2.b - c1.b) * u
        }
      }

      function rgbString(c, alpha) {
        var r = Math.max(0, Math.min(255, Math.round(c.r * 255)))
        var g = Math.max(0, Math.min(255, Math.round(c.g * 255)))
        var b = Math.max(0, Math.min(255, Math.round(c.b * 255)))
        return "rgba(" + r + "," + g + "," + b + "," + alpha + ")"
      }

      onPaint: {
        var ctx = getContext("2d")
        ctx.reset()
        var w = width
        var h = height
        if (w <= 8 || h <= 8) return

        var bg = headView.colors.toggleOffFill
        var fg = headView.colors.foreground
        var quiet = headView.colors.quiet
        var accent = headView.colors.toggleOnKnob
        var podAccent = headView.colors.lowBattery

        var cx = w / 2
        var cy = h / 2
        var reticleR = Math.min(w, h) * 0.42

        // Soft studio glow behind the bust and subtle horizon ring.
        var glow = ctx.createRadialGradient(cx, cy - reticleR * 0.12, reticleR * 0.08, cx, cy, reticleR * 1.15)
        glow.addColorStop(0, rgbString(lerpRgb(bg, accent, 0.16), headView.isActive ? 0.55 : 0.25))
        glow.addColorStop(1, rgbString(bg, 0.0))
        ctx.fillStyle = glow
        ctx.beginPath()
        ctx.arc(cx, cy, reticleR * 1.15, 0, Math.PI * 2)
        ctx.fill()

        ctx.save()
        ctx.strokeStyle = Qt.rgba(quiet.r, quiet.g, quiet.b, 0.16)
        ctx.lineWidth = 1
        ctx.beginPath()
        ctx.arc(cx, cy, reticleR, 0, Math.PI * 2)
        ctx.moveTo(cx - reticleR * 1.08, cy)
        ctx.lineTo(cx - reticleR * 0.92, cy)
        ctx.moveTo(cx + reticleR * 0.92, cy)
        ctx.lineTo(cx + reticleR * 1.08, cy)
        ctx.moveTo(cx, cy - reticleR * 1.08)
        ctx.lineTo(cx, cy - reticleR * 0.92)
        ctx.moveTo(cx, cy + reticleR * 0.92)
        ctx.lineTo(cx, cy + reticleR * 1.08)
        ctx.stroke()
        ctx.restore()

        var mesh = Visuals.projectHeadMesh(
          headView.displayPitch,
          headView.displayYaw,
          headView.displayRoll,
          w,
          h
        )

        var dimFactor = headView.isActive ? 1.0 : 0.52
        var darkTone = lerpRgb(bg, fg, 0.14)
        var lightTone = lerpRgb(bg, fg, 0.84)

        ctx.lineJoin = "round"
        ctx.lineWidth = 0.75

        for (var i = 0; i < mesh.faces.length; i++) {
          var face = mesh.faces[i]
          var pts = face.points
          var col = lerpRgb(darkTone, lightTone, 0.12 + face.shade * 0.82)

          if (face.role === "neck") {
            col = lerpRgb(col, darkTone, 0.18)
          } else if (face.role === "ear") {
            col = lerpRgb(col, darkTone, 0.10)
          } else if (face.role === "brow") {
            col = lerpRgb(col, darkTone, 0.24)
          } else if (face.role === "eye") {
            col = lerpRgb(darkTone, col, 0.54)
          } else if (face.role === "lip") {
            col = lerpRgb(col, podAccent, 0.12)
            col = lerpRgb(col, darkTone, 0.12)
          } else if (face.role === "pod") {
            col = lerpRgb(quiet, fg, 0.55 + face.shade * 0.45)
          }

          col = lerpRgb(col, accent, face.rim * (face.role === "pod" ? 0.35 : 0.22))
          col = lerpRgb(col, fg, face.spec * (face.role === "pod" ? 0.45 : (face.role === "eye" ? 0.24 : 0.10)))

          var seamTone = face.role === "pod"
            ? lerpRgb(col, accent, 0.22)
            : lerpRgb(col, darkTone, 0.16)

          ctx.fillStyle = rgbString(col, dimFactor)
          ctx.strokeStyle = rgbString(seamTone, dimFactor * 0.92)
          ctx.beginPath()
          ctx.moveTo(pts[0].x, pts[0].y)
          ctx.lineTo(pts[1].x, pts[1].y)
          ctx.lineTo(pts[2].x, pts[2].y)
          ctx.closePath()
          ctx.fill()
          ctx.stroke()
        }

        // Crisp subtle pod glow accents.
        for (var j = 0; j < mesh.nodes.length; j++) {
          var node = mesh.nodes[j]
          if (node.role !== "pod" || node.depth01 <= 0.42) continue
          ctx.fillStyle = Qt.rgba(accent.r, accent.g, accent.b, (0.45 + 0.50 * node.depth01) * dimFactor)
          ctx.beginPath()
          ctx.arc(node.x, node.y, 1.8, 0, Math.PI * 2)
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
      text: headView.isActive ? "3D HEAD · LIVE" : "3D HEAD · WAITING"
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
