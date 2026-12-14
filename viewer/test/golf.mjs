import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { modelSource } from '../model-sources.js';
import { GOLF_VARIANTS } from '../golf-variants.js';
test('golf variants preserve mesh origins and match the checked Rust geometry', async () => {
  for (const name of ['golfer', 'target']) {
    const xml = await readFile(new URL(`../../demos/golf/src/${name}.xml`, import.meta.url), 'utf8');
    assert.equal(GOLF_VARIANTS[name], xml);
    const model = await modelSource(name, 'http://localhost/', async () => ({ok:true, text:async()=>'<robot name="rpo"><link name="base_link"/></robot>'}));
    assert.equal(model.url, 'http://localhost/models/rpo/urdf/rpo.urdf');
    assert.ok(model.text.includes(xml));
  }
  assert.ok(GOLF_VARIANTS.golfer.includes('<visual>'));
  assert.ok(GOLF_VARIANTS.target.includes('name="fall"'));
});
test('ball geometry keeps its physical radius independent of the visibility marker', async () => {
  const model = await modelSource('golf-ball', 'http://localhost/', () => {throw Error('embedded ball must not fetch');});
  assert.ok(model.text.includes('radius="0.021335"'));
});
