import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import { coneAge, wellFormed } from '../connection.js';
import { parseRecording } from '../replay.js';

const fixture = JSON.parse(readFileSync(
  new URL('../../src/bridge/recording-fixture.json', import.meta.url)));

test('cone ages use the envelope and preserve legacy instantaneous ages', () => {
  assert.equal(coneAge({ age_ms: 2, envelope_age_ms: 22 }), 22);
  assert.equal(coneAge({ age_ms: 2 }), 2);
  assert.equal(coneAge({ age_ms: 2, envelope_age_ms: null }), null);
});

test('recording reader accepts both age formats and rejects invalid envelope ages', () => {
  const frame = structuredClone(fixture.frame);
  const neighbor = frame.views[0].neighbors[0];
  for (const peak of [22, null, undefined]) {
    if (peak === undefined) delete neighbor.envelope_age_ms;
    else neighbor.envelope_age_ms = peak;
    neighbor.bounded = peak !== null;
    assert.equal(wellFormed(frame), true);
    const text = JSON.stringify({ hello: fixture.hello }) + '\n' + JSON.stringify(frame);
    assert.equal(parseRecording(text).frames.length, 1);
  }
  neighbor.bounded = true;
  for (const peak of [null, -1, '22']) {
    neighbor.envelope_age_ms = peak;
    assert.equal(wellFormed(frame), false);
  }
});

test('optional trajectory samples survive replay; malformed and oversized tubes are rejected', () => {
  const frame = structuredClone(fixture.frame);
  const neighbor = frame.views[0].neighbors[0];
  const cone = { samples: [[0.02, 0, 0, 1, 0.03], [0.045, 1, 0, 2, 0.04]], end: 'ground' };
  neighbor.trajectory_cone = cone;
  assert.equal(wellFormed(frame), true);
  const text = JSON.stringify({ hello: fixture.hello }) + '\n' + JSON.stringify(frame);
  assert.deepEqual(parseRecording(text).frames[0].views[0].neighbors[0].trajectory_cone, cone);
  for (const invalid of [null, { ...cone, end: 'unknown' },
    { ...cone, samples: Array(402).fill(cone.samples[0]) },
    { ...cone, samples: [[0, 0, 0, 0, -1]] }]) {
    neighbor.trajectory_cone = invalid;
    assert.equal(wellFormed(frame), false);
  }
  delete neighbor.trajectory_cone;
  assert.equal(wellFormed(frame), true);
});
