pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.Commons
import "SensorVisuals.js" as Visuals

Item {
  id: hrChart
  required property var colors
  property string state: "off"
  property var bpm: null
  property var history: []

  readonly property var stats: Visuals.heartRateStats(history)
  readonly property bool isActive: state === "active" && typeof bpm === "number" && isFinite(bpm) && bpm > 0

  implicitHeight: Style.space(116)

  Rectangle {
    anchors.fill: parent
    anchors.leftMargin: Style.spacing.controlPaddingX
    anchors.rightMargin: Style.spacing.controlPaddingX
    radius: Style.cornerRadius
    color: hrChart.colors.toggleOffFill
    border.width: Style.spacing.hairline
    border.color: hrChart.colors.toggleOff

    ColumnLayout {
      anchors.fill: parent
      anchors.margins: Style.spacing.md
      spacing: Style.spacing.xs

      RowLayout {
        Layout.fillWidth: true
        spacing: Style.spacing.xs

        Rectangle {
          width: Style.space(7)
          height: width
          radius: width / 2
          Layout.alignment: Qt.AlignVCenter
          color: hrChart.isActive ? hrChart.colors.lowBattery : hrChart.colors.quiet
        }

        Text {
          textFormat: Text.PlainText
          text: hrChart.isActive ? (String(Math.round(hrChart.bpm)) + " bpm") : "WAITING"
          color: hrChart.isActive ? hrChart.colors.foreground : hrChart.colors.quiet
          font.family: Style.font.family
          font.pixelSize: Style.font.bodySmall
          font.bold: true
        }

        Item { Layout.fillWidth: true }

        Text {
          textFormat: Text.PlainText
          text: hrChart.stats.count > 1
            ? ("MIN " + hrChart.stats.min + "  AVG " + hrChart.stats.avg + "  MAX " + hrChart.stats.max)
            : "--"
          color: hrChart.colors.quiet
          font.family: Style.font.family
          font.pixelSize: Style.font.caption
        }
      }

      Canvas {
        id: histogramCanvas
        Layout.fillWidth: true
        Layout.fillHeight: true

        function fillRoundRect(ctx, x, y, w, h, r) {
          var radius = Math.min(r, w / 2, h / 2)
          ctx.beginPath()
          ctx.moveTo(x + radius, y)
          ctx.lineTo(x + w - radius, y)
          ctx.quadraticCurveTo(x + w, y, x + w, y + radius)
          ctx.lineTo(x + w, y + h - radius)
          ctx.quadraticCurveTo(x + w, y + h, x + w - radius, y + h)
          ctx.lineTo(x + radius, y + h)
          ctx.quadraticCurveTo(x, y + h, x, y + h - radius)
          ctx.lineTo(x, y + radius)
          ctx.quadraticCurveTo(x, y, x + radius, y)
          ctx.closePath()
          ctx.fill()
        }

        onPaint: {
          var ctx = getContext("2d")
          ctx.reset()
          var w = width
          var h = height
          if (w <= 4 || h <= 4) return

          var stats = hrChart.stats
          var fg = hrChart.colors.foreground
          var quiet = hrChart.colors.quiet
          var accent = hrChart.colors.lowBattery
          var labelPad = 24
          var plotW = Math.max(20, w - labelPad)
          var plotTop = 3
          var plotBot = h - 3
          var plotH = Math.max(8, plotBot - plotTop)

          // Reference horizontal gridlines and min/max scale bounds.
          ctx.save()
          ctx.strokeStyle = Qt.rgba(quiet.r, quiet.g, quiet.b, 0.25)
          ctx.lineWidth = 1
          ctx.fillStyle = Qt.rgba(quiet.r, quiet.g, quiet.b, 0.85)
          ctx.font = "10px " + Style.font.family
          ctx.textBaseline = "middle"
          ctx.textAlign = "right"

          var midY = plotTop + plotH / 2
          ctx.beginPath()
          ctx.moveTo(0, plotTop)
          ctx.lineTo(plotW, plotTop)
          ctx.moveTo(0, midY)
          ctx.lineTo(plotW, midY)
          ctx.moveTo(0, plotBot)
          ctx.lineTo(plotW, plotBot)
          ctx.stroke()

          ctx.fillText(String(stats.scaleMax), w, plotTop + 4)
          ctx.fillText(String(stats.scaleMin), w, plotBot - 3)
          ctx.restore()

          var samples = Array.isArray(hrChart.history) ? hrChart.history : []
          if (samples.length === 0) {
            ctx.save()
            ctx.strokeStyle = Qt.rgba(quiet.r, quiet.g, quiet.b, 0.45)
            ctx.lineWidth = 1.5
            ctx.setLineDash([4, 4])
            ctx.beginPath()
            ctx.moveTo(0, midY)
            ctx.lineTo(plotW, midY)
            ctx.stroke()
            ctx.restore()
            return
          }

          var slots = Visuals.HR_MAX_SAMPLES
          var startSlot = Math.max(0, slots - samples.length)
          var step = plotW / slots
          var gap = Math.max(1, Math.min(2, step * 0.22))
          var barW = Math.max(1.5, step - gap)
          var barRadius = Math.min(2, barW / 2)

          for (var i = 0; i < samples.length; i++) {
            var frac = Visuals.heartRateBarFraction(samples[i], stats.scaleMin, stats.scaleMax)
            var barH = Math.max(2, Math.round(plotH * frac))
            var x = (startSlot + i) * step + gap / 2
            var y = plotBot - barH
            var isLatest = (i === samples.length - 1) && hrChart.isActive
            if (isLatest) {
              ctx.fillStyle = Qt.rgba(accent.r, accent.g, accent.b, 1)
            } else {
              var age = samples.length > 1 ? i / (samples.length - 1) : 1
              var alpha = 0.40 + 0.45 * age
              ctx.fillStyle = Qt.rgba(fg.r, fg.g, fg.b, alpha)
            }
            fillRoundRect(ctx, x, y, barW, barH, barRadius)
          }
        }

        Connections {
          target: hrChart
          function onHistoryChanged() { histogramCanvas.requestPaint() }
          function onStateChanged() { histogramCanvas.requestPaint() }
          function onBpmChanged() { histogramCanvas.requestPaint() }
          function onColorsChanged() { histogramCanvas.requestPaint() }
        }
        onWidthChanged: requestPaint()
        onHeightChanged: requestPaint()
        onVisibleChanged: if (visible) requestPaint()
        Component.onCompleted: requestPaint()
      }
    }
  }
}
