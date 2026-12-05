// Plain JS math and sculpted low-poly mesh helpers for heart-rate histogram and head tracking.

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
// Right half-head rings (c = 0 front midline to c = 9 back midline), automatically mirrored across x = 0.
var HALF_COLS = 10
var HEAD_RING_DEFS = [
  // r = 0: upper crown
  [
    [0.00, 0.86, 0.36], [0.11, 0.86, 0.34], [0.22, 0.86, 0.28], [0.31, 0.85, 0.16], [0.36, 0.85, 0.00],
    [0.35, 0.85, -0.18], [0.30, 0.84, -0.34], [0.20, 0.83, -0.46], [0.10, 0.83, -0.52], [0.00, 0.83, -0.54]
  ],
  // r = 1: upper forehead & parietal dome
  [
    [0.00, 0.68, 0.58], [0.12, 0.68, 0.56], [0.25, 0.67, 0.50], [0.38, 0.66, 0.36], [0.49, 0.65, 0.15],
    [0.52, 0.64, -0.11], [0.46, 0.62, -0.37], [0.34, 0.60, -0.56], [0.18, 0.59, -0.68], [0.00, 0.59, -0.71]
  ],
  // r = 2: mid forehead
  [
    [0.00, 0.47, 0.70], [0.11, 0.47, 0.69], [0.23, 0.47, 0.64], [0.37, 0.45, 0.50], [0.50, 0.44, 0.27],
    [0.56, 0.43, -0.03], [0.52, 0.41, -0.33], [0.39, 0.39, -0.58], [0.21, 0.38, -0.72], [0.00, 0.38, -0.76]
  ],
  // r = 3: calm brow ridge & glabella
  [
    [0.00, 0.29, 0.75], [0.11, 0.30, 0.74], [0.24, 0.32, 0.69], [0.38, 0.29, 0.58], [0.51, 0.28, 0.34],
    [0.57, 0.26, 0.02], [0.53, 0.24, -0.32], [0.40, 0.22, -0.59], [0.22, 0.21, -0.73], [0.00, 0.21, -0.77]
  ],
  // r = 4: nasion & upper eyelid crease (one-eye spacing c1=0.125..c3=0.365)
  [
    [0.00, 0.20, 0.73], [0.125, 0.20, 0.69], [0.245, 0.21, 0.68], [0.365, 0.19, 0.59], [0.50, 0.19, 0.35],
    [0.56, 0.17, 0.02], [0.52, 0.14, -0.32], [0.39, 0.10, -0.58], [0.21, 0.08, -0.71], [0.00, 0.08, -0.75]
  ],
  // r = 5: mid nose bridge & sleek almond eye band
  [
    [0.00, 0.10, 0.81], [0.125, 0.14, 0.68], [0.245, 0.15, 0.695], [0.365, 0.14, 0.61], [0.51, 0.12, 0.38],
    [0.55, 0.10, 0.03], [0.50, 0.06, -0.30], [0.37, 0.00, -0.54], [0.19, -0.04, -0.66], [0.00, -0.04, -0.69]
  ],
  // r = 6: lower nose bridge, lower lid & cheekbone top
  [
    [0.00, 0.01, 0.86], [0.11, 0.07, 0.73], [0.24, 0.09, 0.71], [0.375, 0.06, 0.65], [0.51, 0.01, 0.41],
    [0.54, -0.03, 0.04], [0.47, -0.07, -0.27], [0.33, -0.12, -0.49], [0.16, -0.15, -0.59], [0.00, -0.16, -0.62]
  ],
  // r = 7: nose tip (balanced profile), alae & malar cheek
  [
    [0.00, -0.07, 0.895], [0.11, -0.08, 0.77], [0.25, -0.08, 0.71], [0.40, -0.10, 0.60], [0.50, -0.13, 0.36],
    [0.51, -0.16, 0.04], [0.42, -0.20, -0.25], [0.29, -0.24, -0.43], [0.14, -0.26, -0.52], [0.00, -0.27, -0.54]
  ],
  // r = 8: subnasale (under nose) & mid cheek
  [
    [0.00, -0.15, 0.78], [0.10, -0.16, 0.76], [0.23, -0.18, 0.70], [0.38, -0.20, 0.56], [0.47, -0.23, 0.32],
    [0.47, -0.26, 0.03], [0.38, -0.30, -0.22], [0.27, -0.34, -0.38], [0.14, -0.36, -0.45], [0.00, -0.37, -0.47]
  ],
  // r = 9: upper lip edge
  [
    [0.00, -0.23, 0.80], [0.09, -0.23, 0.78], [0.20, -0.24, 0.70], [0.35, -0.27, 0.54], [0.44, -0.31, 0.29],
    [0.42, -0.35, 0.01], [0.33, -0.39, -0.21], [0.24, -0.42, -0.35], [0.12, -0.44, -0.41], [0.00, -0.44, -0.43]
  ],
  // r = 10: calm mouth crease
  [
    [0.00, -0.27, 0.76], [0.09, -0.27, 0.75], [0.19, -0.27, 0.69], [0.33, -0.31, 0.52], [0.41, -0.36, 0.26],
    [0.39, -0.40, -0.01], [0.31, -0.44, -0.21], [0.22, -0.47, -0.34], [0.11, -0.48, -0.39], [0.00, -0.49, -0.41]
  ],
  // r = 11: lower lip prominence
  [
    [0.00, -0.32, 0.78], [0.09, -0.32, 0.76], [0.19, -0.33, 0.68], [0.31, -0.37, 0.50], [0.37, -0.41, 0.23],
    [0.35, -0.46, -0.02], [0.28, -0.49, -0.21], [0.20, -0.52, -0.33], [0.11, -0.53, -0.38], [0.00, -0.53, -0.40]
  ],
  // r = 12: labiomental fold & jawline
  [
    [0.00, -0.39, 0.73], [0.10, -0.40, 0.70], [0.20, -0.42, 0.62], [0.29, -0.46, 0.44], [0.33, -0.49, 0.19],
    [0.31, -0.53, -0.05], [0.26, -0.56, -0.21], [0.19, -0.58, -0.32], [0.10, -0.59, -0.37], [0.00, -0.59, -0.39]
  ],
  // r = 13: chin apex & mandible
  [
    [0.00, -0.51, 0.75], [0.11, -0.51, 0.70], [0.20, -0.52, 0.58], [0.27, -0.54, 0.39], [0.29, -0.56, 0.14],
    [0.27, -0.59, -0.08], [0.24, -0.61, -0.22], [0.18, -0.63, -0.32], [0.09, -0.64, -0.36], [0.00, -0.64, -0.38]
  ],
  // r = 14: submental tuck under chin
  [
    [0.00, -0.58, 0.40], [0.09, -0.59, 0.37], [0.17, -0.60, 0.29], [0.23, -0.62, 0.17], [0.25, -0.64, 0.03],
    [0.24, -0.66, -0.11], [0.21, -0.67, -0.23], [0.16, -0.68, -0.31], [0.08, -0.69, -0.35], [0.00, -0.69, -0.37]
  ],
  // r = 15: mid neck
  [
    [0.00, -0.74, 0.26], [0.09, -0.74, 0.25], [0.17, -0.75, 0.20], [0.23, -0.75, 0.11], [0.26, -0.76, 0.00],
    [0.25, -0.76, -0.12], [0.22, -0.77, -0.23], [0.16, -0.77, -0.31], [0.08, -0.78, -0.35], [0.00, -0.78, -0.37]
  ],
  // r = 16: bust collar base
  [
    [0.00, -0.89, 0.36], [0.13, -0.89, 0.33], [0.26, -0.89, 0.25], [0.38, -0.90, 0.13], [0.46, -0.90, -0.01],
    [0.43, -0.90, -0.16], [0.34, -0.90, -0.29], [0.22, -0.90, -0.37], [0.11, -0.90, -0.41], [0.00, -0.90, -0.42]
  ]
]

function buildHeadGeometry() {
  var vertices = []
  var faces = []
  var edgePairs = {}
  var edges = []

  function addVertex(pt) {
    vertices.push([pt[0], pt[1], pt[2]])
    return vertices.length - 1
  }

  function addSymmetricPair(pt) {
    var r = addVertex([pt[0], pt[1], pt[2]])
    if (Math.abs(pt[0]) < 1e-6) {
      return [r, r]
    }
    var l = addVertex([-pt[0], pt[1], pt[2]])
    return [r, l]
  }

  function addTri(i0, i1, i2, role) {
    faces.push([i0, i1, i2, role])
  }

  function addEdge(i0, i1, role) {
    if (i0 === i1) return
    var a = Math.min(i0, i1)
    var b = Math.max(i0, i1)
    var key = a + ":" + b
    if (edgePairs[key]) return
    edgePairs[key] = true
    edges.push([i0, i1, role])
  }

  function distSq(i0, i1) {
    var a = vertices[i0]
    var b = vertices[i1]
    var dx = a[0] - b[0]
    var dy = a[1] - b[1]
    var dz = a[2] - b[2]
    return dx * dx + dy * dy + dz * dz
  }

  // Crown and bust pole landmarks; crown stays at index 0.
  var crownIdx = addVertex([0.00, 0.96, -0.06])
  var bustIdx = addVertex([0.00, -0.92, -0.04])

  // Build mirrored ring tables [rightGrid, leftGrid].
  var rightGrid = []
  var leftGrid = []
  var r, c
  for (r = 0; r < HEAD_RING_DEFS.length; r++) {
    var rRow = []
    var lRow = []
    for (c = 0; c < HALF_COLS; c++) {
      var pair = addSymmetricPair(HEAD_RING_DEFS[r][c])
      rRow.push(pair[0])
      lRow.push(pair[1])
    }
    rightGrid.push(rRow)
    leftGrid.push(lRow)
  }

  function quadRole(row, col) {
    if (row === 3 && (col === 1 || col === 2)) return "brow"
    if (row === 5 && (col === 1 || col === 2)) return "eye"
    if ((row === 9 || row === 11) && col === 0) return "lip"
    if (row >= 14) return "neck"
    return "head"
  }

  function addSymQuad(r00, r10, r11, r01, l00, l10, l11, l01, role) {
    // Choose shorter 3D diagonal so cheek, brow, and jaw facets fold naturally.
    if (distSq(r00, r11) <= distSq(r10, r01)) {
      addTri(r00, r10, r11, role)
      addTri(r00, r11, r01, role)
      addTri(l00, l11, l10, role)
      addTri(l00, l01, l11, role)
    } else {
      addTri(r00, r10, r01, role)
      addTri(r10, r11, r01, role)
      addTri(l00, l01, l10, role)
      addTri(l10, l01, l11, role)
    }
  }

  // Crown fan
  for (c = 0; c < HALF_COLS - 1; c++) {
    addTri(crownIdx, rightGrid[0][c], rightGrid[0][c + 1], "head")
    addTri(crownIdx, leftGrid[0][c + 1], leftGrid[0][c], "head")
  }

  // Ring strips
  for (r = 0; r < HEAD_RING_DEFS.length - 1; r++) {
    for (c = 0; c < HALF_COLS - 1; c++) {
      var role = quadRole(r, c)
      addSymQuad(
        rightGrid[r][c],
        rightGrid[r + 1][c],
        rightGrid[r + 1][c + 1],
        rightGrid[r][c + 1],
        leftGrid[r][c],
        leftGrid[r + 1][c],
        leftGrid[r + 1][c + 1],
        leftGrid[r][c + 1],
        role
      )
    }
  }

  // Bottom bust cap
  var lastRow = HEAD_RING_DEFS.length - 1
  for (c = 0; c < HALF_COLS - 1; c++) {
    addTri(bustIdx, rightGrid[lastRow][c + 1], rightGrid[lastRow][c], "neck")
    addTri(bustIdx, leftGrid[lastRow][c], leftGrid[lastRow][c + 1], "neck")
  }

  // Sculpted ears (closed low-poly pinna attached cleanly to side cranium x = 0.52).
  var earBasePts = [
    [0.52, 0.14, -0.02],  // 0: helix root
    [0.53, 0.15, -0.15],  // 1: upper back attach
    [0.51, -0.01, -0.18], // 2: mid back attach
    [0.49, -0.16, -0.12], // 3: lobe back attach
    [0.50, -0.14, 0.00]   // 4: tragus attach
  ]
  var earRimPts = [
    [0.59, 0.18, -0.06],  // 0: upper helix peak
    [0.64, 0.11, -0.19],  // 1: upper outer helix
    [0.63, -0.04, -0.21], // 2: mid outer helix
    [0.59, -0.18, -0.12], // 3: lower lobe
    [0.57, -0.07, 0.02]   // 4: tragus bump
  ]
  var earConcha = addSymmetricPair([0.55, 0.01, -0.09])

  var earBaseR = []
  var earBaseL = []
  var earRimR = []
  var earRimL = []
  var eIdx
  for (eIdx = 0; eIdx < earBasePts.length; eIdx++) {
    var eb = addSymmetricPair(earBasePts[eIdx])
    earBaseR.push(eb[0])
    earBaseL.push(eb[1])
    var er = addSymmetricPair(earRimPts[eIdx])
    earRimR.push(er[0])
    earRimL.push(er[1])
  }
  for (eIdx = 0; eIdx < earBasePts.length; eIdx++) {
    var eNext = (eIdx + 1) % earBasePts.length
    // Back/outer bevel from head attach to outer helix rim, plus front concha pocket.
    addTri(earBaseR[eIdx], earRimR[eIdx], earRimR[eNext], "ear")
    addTri(earBaseR[eIdx], earRimR[eNext], earBaseR[eNext], "ear")
    addTri(earBaseL[eIdx], earRimL[eNext], earRimL[eIdx], "ear")
    addTri(earBaseL[eIdx], earBaseL[eNext], earRimL[eNext], "ear")

    addTri(earConcha[0], earRimR[eNext], earRimR[eIdx], "ear")
    addTri(earConcha[1], earRimL[eIdx], earRimL[eNext], "ear")
  }

  // Sculpted AirPods Pro on both ears: faceted bud head in concha + angled stem.
  function addPrism(ring0Pts, ring1Pts, capStartPt, capEndPt, role) {
    var r0R = []
    var r0L = []
    var r1R = []
    var r1L = []
    var n = ring0Pts.length
    var k
    for (k = 0; k < n; k++) {
      var p0 = addSymmetricPair(ring0Pts[k])
      var p1 = addSymmetricPair(ring1Pts[k])
      r0R.push(p0[0])
      r0L.push(p0[1])
      r1R.push(p1[0])
      r1L.push(p1[1])
    }
    var c0 = capStartPt ? addSymmetricPair(capStartPt) : null
    var c1 = capEndPt ? addSymmetricPair(capEndPt) : null
    for (k = 0; k < n; k++) {
      var kn = (k + 1) % n
      addTri(r0R[k], r1R[k], r1R[kn], role)
      addTri(r0R[k], r1R[kn], r0R[kn], role)
      addTri(r0L[k], r1L[kn], r1L[k], role)
      addTri(r0L[k], r0L[kn], r1L[kn], role)
      if (c0) {
        addTri(c0[0], r0R[k], r0R[kn], role)
        addTri(c0[1], r0L[kn], r0L[k], role)
      }
      if (c1) {
        addTri(c1[0], r1R[kn], r1R[k], role)
        addTri(c1[1], r1L[k], r1L[kn], role)
      }
    }
    return { r0R: r0R, r0L: r0L, r1R: r1R, r1L: r1L }
  }

  // Earbud main acoustic chamber tucked into the concha.
  addPrism(
    [
      [0.57, 0.08, -0.02],
      [0.59, 0.04, -0.11],
      [0.59, -0.06, -0.08],
      [0.58, -0.04, 0.04]
    ],
    [
      [0.67, 0.06, -0.01],
      [0.68, 0.03, -0.08],
      [0.68, -0.05, -0.06],
      [0.67, -0.03, 0.03]
    ],
    [0.56, 0.01, -0.04],
    [0.70, 0.00, -0.03],
    "pod"
  )

  // Angled AirPods Pro stem pointing forward & slightly downward along jawline.
  var stem = addPrism(
    [
      [0.64, -0.02, 0.01],
      [0.67, -0.03, -0.02],
      [0.65, -0.05, -0.05],
      [0.62, -0.04, -0.02]
    ],
    [
      [0.62, -0.28, 0.14],
      [0.65, -0.29, 0.11],
      [0.63, -0.30, 0.09],
      [0.60, -0.29, 0.11]
    ],
    [0.64, -0.01, -0.02],
    [0.625, -0.31, 0.12],
    "pod"
  )

  // Key accent edges on centerline profile, jaw ridge, brow ridge, and collar rim.
  for (r = 0; r < HEAD_RING_DEFS.length - 1; r++) {
    addEdge(rightGrid[r][0], rightGrid[r + 1][0], "accent")
  }
  for (c = 0; c < HALF_COLS - 1; c++) {
    addEdge(rightGrid[lastRow][c], rightGrid[lastRow][c + 1], "mesh")
    addEdge(leftGrid[lastRow][c], leftGrid[lastRow][c + 1], "mesh")
    if (c < 5) {
      addEdge(rightGrid[13][c], rightGrid[13][c + 1], "mesh")
      addEdge(leftGrid[13][c], leftGrid[13][c + 1], "mesh")
    }
  }

  var noseTipIdx = rightGrid[7][0]
  var chinIdx = rightGrid[13][0]
  var nodes = [
    { index: crownIdx, role: "mesh" },
    { index: noseTipIdx, role: "accent" },
    { index: chinIdx, role: "accent" },
    { index: stem.r1R[0], role: "pod" },
    { index: stem.r1L[0], role: "pod" }
  ]

  return {
    vertices: vertices,
    faces: faces,
    edges: edges,
    nodes: nodes,
    crownIndex: crownIdx,
    noseIndex: noseTipIdx
  }
}

var SCULPTED_HEAD = buildHeadGeometry()
var HEAD_CROWN_INDEX = SCULPTED_HEAD.crownIndex
var HEAD_NOSE_INDEX = SCULPTED_HEAD.noseIndex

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

function normalize3(vx, vy, vz) {
  var len = Math.sqrt(vx * vx + vy * vy + vz * vz)
  if (!(len > 1e-8)) return [0, 0, 1]
  return [vx / len, vy / len, vz / len]
}

// Key light (upper front-left studio softbox) + cool fill light (right side).
var KEY_LIGHT = normalize3(-0.42, 0.56, 0.71)
var FILL_LIGHT = normalize3(0.60, 0.12, 0.42)
var HALF_VEC = normalize3(KEY_LIGHT[0], KEY_LIGHT[1], KEY_LIGHT[2] + 1.0)

function projectHeadMesh(pitchDeg, yawDeg, rollDeg, width, height) {
  var w = typeof width === "number" && isFinite(width) && width > 0 ? width : 220
  var h = typeof height === "number" && isFinite(height) && height > 0 ? height : 180
  var cx = w / 2
  var cy = h * 0.515
  var zCam = 3.6
  var focal = Math.min(w, h) * 1.28

  var rawVerts = SCULPTED_HEAD.vertices
  var rotated = []
  var projected = []
  var i
  for (i = 0; i < rawVerts.length; i++) {
    var rot = rotatePoint(rawVerts[i], pitchDeg, yawDeg, rollDeg)
    rotated.push(rot)
    var dz = Math.max(0.8, zCam - rot[2])
    var k = focal / dz
    projected.push({
      x: cx + rot[0] * k,
      y: cy - rot[1] * k,
      z: rot[2],
      depth01: clamp01((rot[2] + 1) / 2)
    })
  }

  var rawFaces = SCULPTED_HEAD.faces
  var faces = []
  for (i = 0; i < rawFaces.length; i++) {
    var tri = rawFaces[i]
    var r0 = rotated[tri[0]]
    var r1 = rotated[tri[1]]
    var r2 = rotated[tri[2]]

    var ux = r1[0] - r0[0]
    var uy = r1[1] - r0[1]
    var uz = r1[2] - r0[2]
    var vx = r2[0] - r0[0]
    var vy = r2[1] - r0[1]
    var vz = r2[2] - r0[2]

    var nx = uy * vz - uz * vy
    var ny = uz * vx - ux * vz
    var nz = ux * vy - uy * vx
    var nLen = Math.sqrt(nx * nx + ny * ny + nz * nz)
    if (!(nLen > 1e-8)) continue

    var mx = (r0[0] + r1[0] + r2[0]) / 3
    var my = (r0[1] + r1[1] + r2[1]) / 3
    var mz = (r0[2] + r1[2] + r2[2]) / 3

    // Perspective view direction from face centroid toward camera at [0, 0, zCam].
    var toCam = normalize3(-mx, -my, zCam - mz)
    var nUnit = [nx / nLen, ny / nLen, nz / nLen]
    var viewDot = nUnit[0] * toCam[0] + nUnit[1] * toCam[1] + nUnit[2] * toCam[2]
    if (viewDot <= -0.02) continue

    var keyDot = Math.max(0, nUnit[0] * KEY_LIGHT[0] + nUnit[1] * KEY_LIGHT[1] + nUnit[2] * KEY_LIGHT[2])
    var fillDot = Math.max(0, nUnit[0] * FILL_LIGHT[0] + nUnit[1] * FILL_LIGHT[1] + nUnit[2] * FILL_LIGHT[2])
    var shade = clamp01(0.18 + 0.68 * keyDot + 0.24 * fillDot)

    var specDot = Math.max(0, nUnit[0] * HALF_VEC[0] + nUnit[1] * HALF_VEC[1] + nUnit[2] * HALF_VEC[2])
    var spec = Math.pow(specDot, 14)
    var rim = Math.pow(clamp01(1 - Math.max(0, viewDot)), 2.2)

    var p0 = projected[tri[0]]
    var p1 = projected[tri[1]]
    var p2 = projected[tri[2]]

    faces.push({
      points: [
        { x: p0.x, y: p0.y },
        { x: p1.x, y: p1.y },
        { x: p2.x, y: p2.y }
      ],
      depth: mz,
      depth01: clamp01((mz + 1) / 2),
      shade: shade,
      rim: rim,
      spec: spec,
      role: tri[3]
    })
  }
  faces.sort(function (a, b) { return a.depth - b.depth })

  var rawEdges = SCULPTED_HEAD.edges
  var edges = []
  for (i = 0; i < rawEdges.length; i++) {
    var specEdge = rawEdges[i]
    var a = projected[specEdge[0]]
    var b = projected[specEdge[1]]
    edges.push({
      x1: a.x,
      y1: a.y,
      x2: b.x,
      y2: b.y,
      depth: (a.z + b.z) / 2,
      depth01: (a.depth01 + b.depth01) / 2,
      role: specEdge[2]
    })
  }
  edges.sort(function (first, second) { return first.depth - second.depth })

  var rawNodes = SCULPTED_HEAD.nodes
  var nodes = []
  for (i = 0; i < rawNodes.length; i++) {
    var nodeSpec = rawNodes[i]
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
    faces: faces,
    edges: edges,
    nodes: nodes,
    crownIndex: HEAD_CROWN_INDEX,
    noseIndex: HEAD_NOSE_INDEX
  }
}
