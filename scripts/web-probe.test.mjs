// Optional, dependency-free probe check: node --test scripts/web-probe.test.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';

const source = readFileSync(new URL('../src/platform/web_probe.js', import.meta.url), 'utf8');

test('wait can read visibility while focus is transferring; input polls until focused', () => {
  let focused = false;
  const el = {
    checkVisibility: () => true,
    getClientRects: () => [{}],
    matches: () => false,
    scrollIntoView() {},
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 20, height: 10 }),
    contains: node => node === el,
  };
  const document = {
    hasFocus: () => focused,
    querySelectorAll: () => [el],
    elementFromPoint: () => el,
  };
  const probe = runInNewContext(source, { document });
  assert.equal(probe('#go', 'wait'), true);
  assert.equal(probe('#go', 'fill'), null);
  assert.equal(probe('#go', 'click'), null);
  focused = true;
  const point = probe('#go', 'click');
  assert.equal(point.x, 10);
  assert.equal(point.y, 5);
});
