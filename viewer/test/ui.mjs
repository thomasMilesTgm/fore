import assert from 'node:assert/strict';
import { test } from 'node:test';
import { length, claimWords } from '../ui.js';

test('margin formatting preserves sub-micrometre signs and magnitudes', () => {
  assert.equal(length(-0.00012636041729940928), '-1.26e-4 mm');
  assert.equal(length(0.00012636041729940928), '1.26e-4 mm');
  assert.equal(length(-0.0005), '-1 µm');
  assert.equal(length(-0.001), '-1 µm');
  assert.equal(length(0), '0 µm');
  assert.equal(length(-0), '0 µm');
  assert.equal(length(1), '1.0 mm');
  assert.equal(length(1000), '1.00 m');
});

test('claim wording follows the recording check type', () => {
  assert.equal(claimWords('golf_displacement').failed, 'certificate failed');
  assert.equal(claimWords('golf_displacement').passed, 'certified');
  assert.equal(claimWords(undefined).failed, 'outside');
  assert.equal(claimWords(undefined).title, 'cap violations');
});
