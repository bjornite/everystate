// The twamp-light analysis reproduces: every config has the verdict run.py expects.
// Live checks against the C++ binaries are not part of CI (that tree is not vendored).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import path from 'node:path';

test('twamp-light models and ΔQ match the report', () => {
  const script = path.join('analysis', 'twamp-light', 'run.py');
  const run = spawnSync('python3', [script, '--no-live', '--traces', '0'], {
    encoding: 'utf8',
    timeout: 120_000,
  });
  if (run.status !== 0) {
    assert.fail(`${run.stdout}\n${run.stderr}`);
  }
  assert.match(run.stdout, /all expected verdicts hold/);
  assert.match(run.stdout, /TwampAccount\.cfg\s+ok/);
  assert.match(run.stdout, /NoDoubleCount/);
  assert.match(run.stdout, /P\(delivered and later than T\)=0\.0324/);
});
