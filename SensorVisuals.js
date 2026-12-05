// Plain JS math and mesh helpers for heart-rate histogram and mechwire head tracking.

var HR_MAX_SAMPLES = 40
var HR_MIN_SPAN = 20
var HR_MIN_BPM = 30
var DEG_TO_RAD = Math.PI / 180

function appendHeartRateSample(history, bpm, maxSamples) {
  var list = Array.isArray(history) ? history.slice() : []
  if (typeof bpm !== "number" || !isFinite(bpm) || bpm <= 0) return list
  var cap = typeof maxSamples === "number" && maxSamples > 0 ? Math.round(maxSamples) : HR_MAX_SAMPLES
  list.push(Math.round(bpm))
  if (list.length > cap) list = list.slice(list.length - cap)
  return list
}

function heartRateStats(history) {
  var list = Array.isArray(history)
    ? history.filter(function (v) { return typeof v === "number" && isFinite(v) && v > 0 })
    : []
  if (list.length === 0) {
    return {
      count: 0,
      latest: null,
      min: null,
      max: null,
      avg: null,
      scaleMin: 50,
      scaleMax: 110
    }
  }
  var min = list[0]
  var max = list[0]
  var sum = 0
  for (var i = 0; i < list.length; i++) {
    var value = list[i]
    if (value < min) min = value
    if (value > max) max = value
    sum += value
  }
  var avg = Math.round(sum / list.length)
  var low = Math.max(HR_MIN_BPM, Math.floor((min - 5) / 5) * 5)
  var high = Math.ceil((max + 5) / 5) * 5
  while (high - low < HR_MIN_SPAN) {
    if (low >= HR_MIN_BPM + 5) low -= 5
    if (high - low < HR_MIN_SPAN) high += 5
  }
  return {
    count: list.length,
    latest: list[list.length - 1],
    min: min,
    max: max,
    avg: avg,
    scaleMin: low,
    scaleMax: high
  }
}

function heartRateBarFraction(bpm, scaleMin, scaleMax) {
  if (typeof bpm !== "number" || !isFinite(bpm)) return 0.12
  var span = scaleMax - scaleMin
  if (!(span > 0)) return 0.5
  var ratio = (bpm - scaleMin) / span
  return Math.max(0.12, Math.min(1, 0.12 + ratio * 0.88))
}

function formatSignedDegrees(value) {
  if (value === null || value === undefined || typeof value !== "number" || !isFinite(value)) {
    return "--"
  }
  var rounded = Math.round(value)
  if (rounded > 0) return "+" + String(rounded) + "°"
  return String(rounded) + "°"
}

// Coordinate axes: +x screen-right, +y up, +z forward (toward the viewer).
var MECH_HEAD_VERTICES = [
  // 0: crown apex
  [0.00, 0.96, -0.04],
  // 1..8: upper cranium ring
  [0.00, 0.72, 0.62],
  [0.42, 0.72, 0.44],
  [0.58, 0.72, 0.00],
  [0.42, 0.72, -0.46],
  [0.00, 0.72, -0.64],
  [-0.42, 0.72, -0.46],
  [-0.58, 0.72, 0.00],
  [-0.42, 0.72, 0.44],
  // 9..16: brow ridge ring
  [0.00, 0.34, 0.78],
  [0.48, 0.36, 0.56],
  [0.68, 0.32, 0.04],
  [0.50, 0.32, -0.56],
  [0.00, 0.32, -0.76],
  [-0.50, 0.32, -0.56],
  [-0.68, 0.32, 0.04],
  [-0.48, 0.36, 0.56],
  // 17..24: midface / cheek ring
  [0.00, 0.02, 0.86],
  [0.46, -0.04, 0.60],
  [0.68, -0.06, 0.02],
  [0.44, -0.10, -0.56],
  [0.00, -0.12, -0.70],
  [-0.44, -0.10, -0.56],
  [-0.68, -0.06, 0.02],
  [-0.46, -0.04, 0.60],
  // 25..30: jawline ring
  [0.00, -0.34, 0.78],
  [0.50, -0.38, 0.24],
  [0.34, -0.46, -0.30],
  [0.00, -0.48, -0.50],
  [-0.34, -0.46, -0.30],
  [-0.50, -0.38, 0.24],
  // 31..36: nose tip, chin & mouth plate
  [0.00, -0.14, 0.98],
  [0.00, -0.72, 0.60],
  [0.22, -0.68, 0.48],
  [-0.22, -0.68, 0.48],
  [0.20, -0.44, 0.68],
  [-0.20, -0.44, 0.68],
  // 37..44: mech visor optics (right 37..40, left 41..44)
  [0.09, 0.24, 0.78],
  [0.46, 0.26, 0.58],
  [0.44, 0.08, 0.60],
  [0.10, 0.10, 0.79],
  [-0.09, 0.24, 0.78],
  [-0.46, 0.26, 0.58],
  [-0.44, 0.08, 0.60],
  [-0.10, 0.10, 0.79],
  // 45..50: neck collar ring
  [0.00, -0.92, 0.22],
  [0.28, -0.94, 0.08],
  [0.26, -0.96, -0.28],
  [0.00, -0.96, -0.40],
  [-0.26, -0.96, -0.28],
  [-0.28, -0.94, 0.08],
  // 51..58: AirPods Pro left & right ear-pod wireframe beacons
  [0.78, 0.06, 0.04],
  [0.85, -0.02, 0.12],
  [0.78, -0.10, 0.02],
  [0.76, -0.34, 0.14],
  [-0.78, 0.06, 0.04],
  [-0.85, -0.02, 0.12],
  [-0.78, -0.10, 0.02],
  [-0.76, -0.34, 0.14]
]

function ringEdges(start, count, role) {
  var out = []
  for (var i = 0; i < count; i++) {
    out.push([start + i, start + ((i + 1) % count), role])
  }
  return out
}

var MECH_HEAD_EDGES = (function () {
  var e = []
  var i
  // Crown spokes to upper cranium
  for (i = 1; i <= 8; i++) e.push([0, i, "mesh"])
  // Horizontal cranium, brow, cheek rings
  e = e.concat(ringEdges(1, 8, "mesh"))
  e = e.concat(ringEdges(9, 8, "mesh"))
  e = e.concat(ringEdges(17, 8, "mesh"))
  // Vertical cranium meridians + diagonal mech triangulation on sides
  for (i = 0; i < 8; i++) {
    e.push([1 + i, 9 + i, "mesh"])
    e.push([9 + i, 17 + i, "mesh"])
  }
  e.push([2, 11, "mesh"], [3, 12, "mesh"], [8, 15, "mesh"], [7, 14, "mesh"])
  e.push([10, 19, "mesh"], [11, 20, "mesh"], [16, 23, "mesh"], [15, 22, "mesh"])
  // Cheek to jaw & chin triangulation
  e = e.concat(ringEdges(25, 6, "mesh"))
  e.push(
    [18, 26, "mesh"], [19, 26, "mesh"], [19, 27, "mesh"], [20, 27, "mesh"], [20, 28, "mesh"], [21, 28, "mesh"],
    [24, 30, "mesh"], [23, 30, "mesh"], [23, 29, "mesh"], [22, 29, "mesh"], [22, 28, "mesh"],
    [25, 35, "mesh"], [25, 36, "mesh"], [18, 35, "mesh"], [24, 36, "mesh"],
    [35, 26, "mesh"], [36, 30, "mesh"], [35, 33, "mesh"], [36, 34, "mesh"],
    [26, 33, "mesh"], [30, 34, "mesh"], [33, 32, "mesh"], [34, 32, "mesh"],
    [27, 33, "mesh"], [29, 34, "mesh"]
  )
  // Neck collar and jaw-to-collar struts
  e = e.concat(ringEdges(45, 6, "mesh"))
  e.push(
    [32, 45, "mesh"], [33, 46, "mesh"], [34, 50, "mesh"],
    [26, 46, "mesh"], [27, 47, "mesh"], [28, 48, "mesh"], [29, 49, "mesh"], [30, 50, "mesh"]
  )
  // Accent visor frames, bridge, nose crest, and mouth vent
  e = e.concat(ringEdges(37, 4, "accent"))
  e = e.concat(ringEdges(41, 4, "accent"))
  e.push(
    [37, 41, "accent"], [40, 44, "accent"],
    [9, 17, "accent"], [17, 31, "accent"], [31, 25, "accent"], [25, 32, "accent"],
    [10, 38, "accent"], [16, 42, "accent"],
    [36, 35, "accent"]
  )
  // Side AirPods Pro wireframe housings & stems
  e.push(
    [19, 51, "pod"], [19, 53, "pod"],
    [51, 52, "pod"], [52, 53, "pod"], [53, 51, "pod"], [53, 54, "pod"],
    [23, 55, "pod"], [23, 57, "pod"],
    [55, 56, "pod"], [56, 57, "pod"], [57, 55, "pod"], [57, 58, "pod"]
  )
  return e
}())

var MECH_HEAD_NODES = [
  { index: 0, role: "mesh" },
  { index: 9, role: "accent" },
  { index: 31, role: "accent" },
  { index: 32, role: "accent" },
  { index: 38, role: "accent" },
  { index: 42, role: "accent" },
  { index: 52, role: "pod" },
  { index: 56, role: "pod" }
]

function finiteAngle(deg) {
  return typeof deg === "number" && isFinite(deg) ? deg : 0
}

function rotatePoint(point, pitchDeg, yawDeg, rollDeg) {
  var p = finiteAngle(pitchDeg) * DEG_TO_RAD
  var y = finiteAngle(yawDeg) * DEG_TO_RAD
  var r = finiteAngle(rollDeg) * DEG_TO_RAD

  var x0 = point[0]
  var y0 = point[1]
  var z0 = point[2]

  // 1. Roll around Z (+roll tilts crown right).
  var cosR = Math.cos(r)
  var sinR = Math.sin(r)
  var x1 = x0 * cosR + y0 * sinR
  var y1 = -x0 * sinR + y0 * cosR
  var z1 = z0

  // 2. Pitch around X (+pitch tilts nose +z upward toward +y).
  var cosP = Math.cos(p)
  var sinP = Math.sin(p)
  var x2 = x1
  var y2 = y1 * cosP + z1 * sinP
  var z2 = -y1 * sinP + z1 * cosP

  // 3. Yaw around Y (+yaw turns nose +z right toward +x).
  var cosY = Math.cos(y)
  var sinY = Math.sin(y)
  var x3 = x2 * cosY + z2 * sinY
  var y3 = y2
  var z3 = -x2 * sinY + z2 * cosY

  return [x3, y3, z3]
}

function clamp01(v) {
  return Math.max(0, Math.min(1, v))
}

function projectHeadMesh(pitchDeg, yawDeg, rollDeg, width, height) {
  var w = typeof width === "number" && isFinite(width) && width > 0 ? width : 200
  var h = typeof height === "number" && isFinite(height) && height > 0 ? height : 150
  var cx = w / 2
  var cy = h / 2
  var zCam = 3.6
  var focal = Math.min(w, h) * 1.45

  var projected = []
  var i
  for (i = 0; i < MECH_HEAD_VERTICES.length; i++) {
    var rot = rotatePoint(MECH_HEAD_VERTICES[i], pitchDeg, yawDeg, rollDeg)
    var dz = Math.max(0.8, zCam - rot[2])
    var k = focal / dz
    projected.push({
      x: cx + rot[0] * k,
      y: cy - rot[1] * k,
      z: rot[2],
      depth01: clamp01((rot[2] + 1) / 2)
    })
  }

  var edges = []
  for (i = 0; i < MECH_HEAD_EDGES.length; i++) {
    var spec = MECH_HEAD_EDGES[i]
    var a = projected[spec[0]]
    var b = projected[spec[1]]
    var depth = (a.z + b.z) / 2
    edges.push({
      x1: a.x,
      y1: a.y,
      x2: b.x,
      y2: b.y,
      depth: depth,
      depth01: (a.depth01 + b.depth01) / 2,
      role: spec[2]
    })
  }
  edges.sort(function (first, second) { return first.depth - second.depth })

  var nodes = []
  for (i = 0; i < MECH_HEAD_NODES.length; i++) {
    var nodeSpec = MECH_HEAD_NODES[i]
    var pt = projected[nodeSpec.index]
    nodes.push({
      x: pt.x,
      y: pt.y,
      depth: pt.z,
      depth01: pt.depth01,
      role: nodeSpec.role
    })
  }
  nodes.sort(function (first, second) { return first.depth - second.depth })

  return {
    vertices: projected,
    edges: edges,
    nodes: nodes
  }
}
