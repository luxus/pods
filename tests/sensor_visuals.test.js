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

Deno.test("sculpted head mesh projects finite sorted studio-shaded faces and moves intuitively", () => {
  const Visuals = loadVisuals()
  const neutral = Visuals.projectHeadMesh(0, 0, 0, 260, 200)
  assert(neutral.faces.length > 200, "expected detailed low-poly front faces")
  assert(neutral.edges.length > 20, "expected feature crease edges")
  assert(neutral.nodes.length >= 4, "expected landmark nodes")

  const roles = new Set(neutral.faces.map((face) => face.role))
  for (const expected of ["head", "eye", "lip", "ear", "neck", "pod"]) {
    assert(roles.has(expected), "missing anatomical face role: " + expected)
  }

  for (let i = 1; i < neutral.faces.length; i++) {
    assert(
      neutral.faces[i - 1].depth <= neutral.faces[i].depth,
      "faces are not sorted back-to-front at index " + i,
    )
  }
  for (const face of neutral.faces) {
    assert(face.points.length === 3, "expected triangle face")
    for (const pt of face.points) {
      assert(Number.isFinite(pt.x) && Number.isFinite(pt.y), "non-finite face point")
    }
    assert(face.depth01 >= 0 && face.depth01 <= 1, "depth01 out of [0,1]")
    assert(face.shade >= 0 && face.shade <= 1, "shade out of [0,1]")
    assert(face.rim >= 0 && face.rim <= 1, "rim out of [0,1]")
    assert(face.spec >= 0 && face.spec <= 1, "spec out of [0,1]")
  }

  const neutralNose = neutral.vertices[neutral.noseIndex]
  const neutralCrown = neutral.vertices[neutral.crownIndex]

  const pitchedUp = Visuals.projectHeadMesh(25, 0, 0, 260, 200)
  assert(pitchedUp.vertices[pitchedUp.noseIndex].y < neutralNose.y, "positive pitch should lift nose tip upward (smaller y)")

  const yawedRight = Visuals.projectHeadMesh(0, 30, 0, 260, 200)
  assert(yawedRight.vertices[yawedRight.noseIndex].x > neutralNose.x, "positive yaw should move nose tip right (larger x)")

  const rolledRight = Visuals.projectHeadMesh(0, 0, 25, 260, 200)
  assert(rolledRight.vertices[rolledRight.crownIndex].x > neutralCrown.x, "positive roll should tilt crown right (larger x)")

  // Null/NaN safety.
  const safeNull = Visuals.projectHeadMesh(null, undefined, Number.NaN, 260, 200)
  assert(
    Math.abs(safeNull.vertices[safeNull.noseIndex].x - neutralNose.x) < 1e-6 &&
      Math.abs(safeNull.vertices[safeNull.noseIndex].y - neutralNose.y) < 1e-6,
    "non-finite angles should default safely to 0",
  )
})
