// Quality attenuation: the analytic time-to-target, a requirement, and a Monte Carlo sample.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { check, deltaq } from '../wasm/everystate.mjs';

const SPEC = `---- MODULE G ----
VARIABLE s
Init == s = 0
Ok == s = 0 /\\ s' = 1
Loop == s = 0 /\\ s' = 0
Next == Ok \\/ Loop
Spec == Init /\\ [][Next]_s
Done == s = 1
====`;

const CFG = `SPECIFICATION Spec
CHECK_DEADLOCK FALSE
DELTAQ_OPTIONS dt = 1, horizon = 20, unroll = 4
DELTAQ Ok = det(2) weight 1
DELTAQ Loop = det(2) weight 1
DELTAQ_TARGET Done
DELTAQ_DEADLINE 4
DELTAQ_REQUIRE 0.7 BY 4
`;

test('analytic ΔQ of a geometric retry', () => {
  const r = deltaq({ root: 'G', modules: { G: SPEC }, config: CFG });
  assert.equal(r.status, 'ok');
  assert.equal(r.met, true);
  assert.equal(r.code, 0);
  assert.ok(Math.abs(r.success - 0.9375) < 1e-8, String(r.success));
  assert.ok(Math.abs(r.failure - 0.0625) < 1e-8, String(r.failure));
  assert.ok(Math.abs(r.deadlines[0].within - 0.75) < 1e-8);
  assert.ok(Math.abs(r.deadlines[0].timeout - 0.25) < 1e-8);
  assert.equal(r.quantiles.find(q => q.p === 0.5).t, 2);
});

test('a requirement the distribution misses', () => {
  const r = deltaq({
    root: 'G',
    modules: { G: SPEC },
    config: CFG.replace('0.7 BY 4', '0.99 BY 4, FAIL <= 0.01'),
  });
  assert.equal(r.status, 'requirement');
  assert.equal(r.met, false);
  assert.equal(r.code, 12);
  assert.equal(r.requirement.met, false);
});

test('Monte Carlo stays close to the analytic CDF', () => {
  const r = deltaq({ root: 'G', modules: { G: SPEC }, config: CFG, traces: 8000, seed: 1 });
  assert.ok(r.simulation.maxAbsCdfError < 0.03, String(r.simulation.maxAbsCdfError));
  assert.ok(Math.abs(r.simulation.success - r.success) < 0.03);
  assert.equal(r.simulation.seed, 1);
});

test('DELTAQ lines do not change an ordinary check', () => {
  const plain = 'SPECIFICATION Spec\nCHECK_DEADLOCK FALSE\n';
  const a = check({ root: 'G', modules: { G: SPEC }, config: plain, deadlock: false });
  const b = check({ root: 'G', modules: { G: SPEC }, config: CFG, deadlock: false });
  assert.equal(a.result.status, 'ok');
  assert.equal(b.result.status, 'ok');
  assert.equal(a.result.distinct, b.result.distinct);
  assert.equal(a.result.generated, b.result.generated);
});
