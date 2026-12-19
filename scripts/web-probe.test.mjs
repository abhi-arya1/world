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

test('fill accepts number inputs and contenteditable, and click accepts label-backed checkboxes', () => {
  const numEl = {
    tagName: 'INPUT',
    type: 'number',
    readOnly: false,
    isContentEditable: false,
    checkVisibility: () => true,
    getClientRects: () => [{}],
    matches: (s) => s.includes('input'),
    scrollIntoView() {},
    getBoundingClientRect: () => ({ left: 10, top: 20, width: 80, height: 30 }),
    contains: node => node === numEl,
    focus() { doc.activeElement = numEl; },
    select() {},
  };
  const label = { control: null, contains: node => node === labelSpan };
  const labelSpan = { closest: s => (s === 'label' ? label : null) };
  const chkEl = {
    tagName: 'INPUT',
    type: 'checkbox',
    labels: [label],
    checkVisibility: () => true,
    getClientRects: () => [{}],
    matches: (s) => s.includes('checkbox'),
    scrollIntoView() {},
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 20, height: 20 }),
    contains: node => node === chkEl,
  };
  label.control = chkEl;
  const ceEl = {
    tagName: 'DIV',
    isContentEditable: true,
    checkVisibility: () => true,
    getClientRects: () => [{}],
    matches: () => false,
    scrollIntoView() {},
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 100, height: 40 }),
    contains: node => node === ceEl,
    focus() { doc.activeElement = ceEl; },
  };
  const doc = {
    activeElement: null,
    hasFocus: () => true,
    querySelectorAll: (sel) => sel === '#num' ? [numEl] : sel === '#chk' ? [chkEl] : [ceEl],
    elementFromPoint: () => currentHit,
  };
  let currentHit = numEl;
  const probe = runInNewContext(source, { document: doc, window: { getSelection: () => ({ selectAllChildren() {} }) } });
  assert.equal(probe('#num', 'fill'), true);
  currentHit = labelSpan;
  const pt = probe('#chk', 'click');
  assert.equal(pt.x, 10);
  assert.equal(pt.y, 10);
  currentHit = ceEl;
  assert.equal(probe('#ce', 'fill'), true);
});
