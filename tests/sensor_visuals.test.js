function loadVisuals() {
  const source = Deno.readTextFileSync(new URL("../SensorVisuals.js", import.meta.url))
  return new Function(
    source +
      "; return { HR_MAX_SAMPLES, appendHeartRateSample, heartRateStats, heartRateBarFraction, formatSignedDegrees, projectHeadMesh }",
  )()
}

function assert(condition, message) {
  if (!condition) throw new Error(message)
}

Deno.test("heart rate history appends valid BPM and enforces ring-buffer limit", () => {
  const Visuals = loadVisuals()
  let history = []
  history = Visuals.appendHeartRateSample(history, 72.4, 4)
  history = Visuals.appendHeartRateSample(history, 0, 4)
  history = Visuals.appendHeartRateSample(history, Number.NaN, 4)
  history = Visuals.appendHeartRateSample(history, 75.8, 4)
  history = Visuals.appendHeartRateSample(history, 78, 4)
  history = Visuals.appendHeartRateSample(history, 80, 4)
  history = Visuals.appendHeartRateSample(history, 82, 4)
  assert(
    JSON.stringify(history) === JSON.stringify([76, 78, 80, 82]),
    "unexpected history: " + JSON.stringify(history),
  )
})

Deno.test("heart rate stats pad range, snap to 5, and compute fraction in bounds", () => {
  const Visuals = loadVisuals()
  const empty = Visuals.heartRateStats([])
  assert(empty.count === 0 && empty.scaleMin === 50 && empty.scaleMax === 110, "bad empty stats")

  const tight = Visuals.heartRateStats([71, 72])
  assert(tight.min === 71 && tight.max === 72 && tight.avg === 72, "bad min/max/avg")
  assert(tight.scaleMin % 5 === 0 && tight.scaleMax % 5 === 0, "scale bounds not snapped to 5")
  assert(tight.scaleMax - tight.scaleMin >= 20, "scale span shrank below HR_MIN_SPAN")

  const fLow = Visuals.heartRateBarFraction(tight.scaleMin, tight.scaleMin, tight.scaleMax)
  const fHigh = Visuals.heartRateBarFraction(tight.scaleMax, tight.scaleMin, tight.scaleMax)
  assert(Math.abs(fLow - 0.12) < 1e-6 && Math.abs(fHigh - 1) < 1e-6, "unexpected bar fractions")
})

Deno.test("formatSignedDegrees formats nulls, positives, negatives, and zero", () => {
  const Visuals = loadVisuals()
  assert(Visuals.formatSignedDegrees(null) === "--", "null should format as --")
  assert(Visuals.formatSignedDegrees(Number.NaN) === "--", "NaN should format as --")
  assert(Visuals.formatSignedDegrees(0) === "0°", "0 should format as 0°")
  assert(Visuals.formatSignedDegrees(12.4) === "+12°", "+12 expected")
  assert(Visuals.formatSignedDegrees(-7.6) === "-8°", "-8 expected")
})

Deno.test("mechwire head projection stays finite, sorts back-to-front, and moves intuitively", () => {
  const Visuals = loadVisuals()
  const neutral = Visuals.projectHeadMesh(0, 0, 0, 260, 160)
  assert(neutral.edges.length > 50, "expected full mechwire edge mesh")
  assert(neutral.nodes.length >= 6, "expected landmark nodes")

  for (let i = 1; i < neutral.edges.length; i++) {
    assert(
      neutral.edges[i - 1].depth <= neutral.edges[i].depth,
      "edges are not sorted back-to-front at index " + i,
    )
  }
  for (const edge of neutral.edges) {
    assert(
      Number.isFinite(edge.x1) && Number.isFinite(edge.y1) && Number.isFinite(edge.x2) && Number.isFinite(edge.y2),
      "non-finite edge coordinates",
    )
    assert(edge.depth01 >= 0 && edge.depth01 <= 1, "depth01 out of [0,1]")
  }

  // Vertex 31 is the nose tip; vertex 0 is the crown apex.
  const neutralNose = neutral.vertices[31]
  const neutralCrown = neutral.vertices[0]

  const pitchedUp = Visuals.projectHeadMesh(25, 0, 0, 260, 160)
  assert(pitchedUp.vertices[31].y < neutralNose.y, "positive pitch should lift nose tip upward (smaller y)")

  const yawedRight = Visuals.projectHeadMesh(0, 30, 0, 260, 160)
  assert(yawedRight.vertices[31].x > neutralNose.x, "positive yaw should move nose tip right (larger x)")

  const rolledRight = Visuals.projectHeadMesh(0, 0, 25, 260, 160)
  assert(rolledRight.vertices[0].x > neutralCrown.x, "positive roll should tilt crown right (larger x)")

  // Null/NaN safety.
  const safeNull = Visuals.projectHeadMesh(null, undefined, Number.NaN, 260, 160)
  assert(
    Math.abs(safeNull.vertices[31].x - neutralNose.x) < 1e-6 &&
      Math.abs(safeNull.vertices[31].y - neutralNose.y) < 1e-6,
    "non-finite angles should default safely to 0",
  )
})
