// Compare every matrix element, using the actual web WASM and the Rust twin's pinned golf.
import assert from 'node:assert/strict';
import { readFile, writeFile, mkdir } from 'node:fs/promises';
import { gunzipSync } from 'node:zlib';
import { execFileSync } from 'node:child_process';
import { DOMParser } from 'linkedom';
import init, { Robot } from '../../vendor/golf-js/golf_js.js';
import { poseInputs } from '../../robot-pose.js';
import { MODEL_SOURCES } from '../../model-sources.js';
globalThis.DOMParser = DOMParser;
await init({ module_or_path: await readFile('viewer/vendor/golf-js/golf_js_bg.wasm') });
const { meshReferences } = await import('../../robot-model.js');
const lines = gunzipSync(await readFile('viewer/recordings/demo.jsonl.gz')).toString().trim().split('\n');
const models = new Map();
for (const [name, source] of Object.entries(MODEL_SOURCES)) {
  const url = new URL(`../../../models/${name}/${source.path}`, import.meta.url);
  const xml = await readFile(url, 'utf8');
  const refs = meshReferences(xml, url);
  const robot = Robot.from_urdf(xml, refs.map(ref => ref.name),
    await Promise.all(refs.map(ref => readFile(new URL(ref.url)))));
  const joints = robot.joints().map(joint => ({ name: joint.name(), kind: joint.kind() }));
  models.set(name, { robot, joints, links: robot.links().map(link => link.name()), pose: robot.pose() });
}
await mkdir('target/placements', { recursive: true });
let maxTranslationMm = 0, maxRotation = 0, matrices = 0, worst;
for (const index of [101, 601, 1201, 1801, 2336]) {
  const frame = JSON.parse(lines[index]);
  const path = `target/placements/frame-${index}.json`;
  await writeFile(path, JSON.stringify(frame));
  const reference = JSON.parse(execFileSync('target/debug/examples/viewer_placements', [path]));
  for (const truth of frame.truth) {
    const { joints, links, pose } = models.get(truth.model);
    const positions = new Float64Array(joints.length), base = new Float64Array(4);
    poseInputs(joints, truth, truth, 0, positions, base);
    pose.update(positions, base);
    const actual = pose.placements();
    for (const [i, name] of links.entries()) {
      reference[truth.id][name].forEach((expected, j) => {
        const difference = Math.abs(actual[i * 16 + j] - expected);
        if (j >= 12 && j <= 14) maxTranslationMm = Math.max(maxTranslationMm, difference);
        else if (difference > maxRotation) { maxRotation = difference; worst = {index, robot:truth.id, name, j, actual:actual[i*16+j], expected}; }
      });
      matrices++;
    }
  }
}
// Twelve accumulated transforms at a stage size below 10,000 mm; arithmetic rounding only.
const TRANSLATION_ROUNDING_MM = 12 * 10000 * 1e-12;
const ROTATION_ROUNDING = 12 * 1e-12;
console.log(JSON.stringify({ frames: 5, matrices, maxTranslationMm, maxRotation, worst }));
assert.ok(maxTranslationMm <= TRANSLATION_ROUNDING_MM);
assert.ok(maxRotation <= ROTATION_ROUNDING);

