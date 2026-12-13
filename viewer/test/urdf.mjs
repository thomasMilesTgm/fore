import assert from 'node:assert/strict';
import { DOMParser, Document, Element } from 'linkedom';
import { LoadingManager, Vector3 } from 'three';
import { parseRobot, poseRobot } from '../urdf.js';
import { MODEL_SOURCES } from '../model-sources.js';
import { readFile } from 'node:fs/promises';
globalThis.DOMParser = DOMParser;
globalThis.Document = Document; globalThis.Element = Element;
const requests = [];
const parse = (xml, url) => parseRobot(xml, url, new LoadingManager(), url => requests.push(url));
const robot = parse(`<robot name="test"><link name="base"/><link name="tip">
<visual><origin xyz="0 0 1"/><geometry><mesh filename="../meshes/tip.STL" scale="2 3 4"/></geometry></visual>
</link><link name="finger"/><joint name="slide" type="prismatic"><parent link="base"/>
<child link="tip"/><origin xyz="1 0 0"/><axis xyz="0 1 0"/><limit lower="0" upper="1"/>
</joint><joint name="mimic" type="prismatic"><parent link="tip"/><child link="finger"/>
<axis xyz="1 0 0"/><mimic joint="slide" multiplier="-2" offset="0.5"/>
<limit lower="-1" upper="1"/></joint></robot>`, 'https://example.test/model/urdf/a.urdf');
assert.equal(new URL(requests[0]).href, 'https://example.test/model/meshes/tip.STL');
poseRobot(robot, { x: 2, y: 3, z: 4, yaw: 0 }, { slide: 2 });
assert.deepEqual(robot.links.tip.getWorldPosition(new Vector3()).toArray(), [3, 5, 4]);
assert.deepEqual(robot.links.finger.getWorldPosition(new Vector3()).toArray(), [-0.5, 5, 4]);
assert.deepEqual(robot.links.tip.children[0].scale.toArray(), [2, 3, 4]);
for (const [name, source] of Object.entries(MODEL_SOURCES)) {
  const xml = await readFile(new URL(`../../models/${name}/${source.path}`, import.meta.url), 'utf8');
  requests.length = 0;
  const parsed = parse(xml, new URL(source.path, source.remote).href);
  assert.equal(Object.keys(parsed.links).length, name === 'rpo' ? 24 : 10);
  assert.ok(requests.every(url => new URL(url).href.startsWith(source.remote + 'meshes/')));
}
console.log('URDF: URL resolution, origins, scale, prismatic, mimic and unclamped poses passed');
if (process.argv[2]) {
  const frame = JSON.parse(await readFile(process.argv[2], 'utf8'));
  const reference = JSON.parse(await readFile(process.argv[3], 'utf8'));
  let maximum = 0, links = 0;
  for (const truth of frame.truth) {
    const source = MODEL_SOURCES[truth.model];
    const xml = await readFile(new URL(`../../models/${truth.model}/${source.path}`, import.meta.url), 'utf8');
    const robot = parse(xml, new URL(source.path, source.remote).href);
    poseRobot(robot, truth.pose, truth.joints);
    for (const [name, expected] of Object.entries(reference[truth.id])) {
      const actual = robot.links[name].getWorldPosition(new Vector3()).toArray();
      maximum = Math.max(maximum, Math.hypot(...actual.map((v, i) => v - expected[i])));
      links++;
    }
  }
  console.log(JSON.stringify({ links, maxDifferenceMetres: maximum }));
  // One picometre per metre per transform, accumulated over at most ten links.
  const placementRoundingMetres = 1e-11;
  assert.ok(maximum <= placementRoundingMetres, 'URDF placement agrees with golf');
}
