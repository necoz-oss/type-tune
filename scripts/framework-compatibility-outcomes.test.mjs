import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { expectedOutcomes, validateOutcomes } from './framework-compatibility-outcomes.mjs';

const all = Object.entries(expectedOutcomes).map(([name, classification]) => ({ name, classification }));
const cases = [
  ['all expected outcomes', all, 0],
  ['verified fixture blocked', all.map(s => s.name === 'vue3' ? { ...s, classification: 'BLOCKED' } : s), 1],
  ['verified fixture regression', all.map(s => s.name === 'vue3' ? { ...s, classification: 'REGRESSION' } : s), 1],
  ['unsupported fixture blocked', all.map(s => s.name === 'nuxt3' ? { ...s, classification: 'BLOCKED' } : s), 1],
  ['unsupported fixture verified', all.map(s => s.name === 'nuxt3' ? { ...s, classification: 'VERIFIED' } : s), 1],
  ['missing classification', all.map(s => s.name === 'vue3' ? { name: s.name } : s), 1],
  ['unknown classification', all.map(s => s.name === 'vue3' ? { ...s, classification: 'UNKNOWN' } : s), 1],
  ['selected subset', all.filter(s => ['vue3', 'nuxt4'].includes(s.name)), 0],
];

for (const [label, summaries, status] of cases) {
  test(label, () => {
    const names = label === 'selected subset' ? ['vue3', 'nuxt4'] : Object.keys(expectedOutcomes);
    assert.equal(Number(validateOutcomes(names, summaries).length > 0), status);
    const script = `import { finishRun } from './scripts/framework-compatibility-outcomes.mjs'; finishRun(${JSON.stringify(names)}, ${JSON.stringify(summaries)});`;
    assert.equal(spawnSync(process.execPath, ['--input-type=module', '-e', script]).status, status);
  });
}

test('missing fixture result fails', () => {
  assert.notEqual(validateOutcomes(Object.keys(expectedOutcomes), all.slice(1)).length, 0);
});

test('runner writes a failure report and exits nonzero when npm is missing', () => {
  const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'type-tune-outcomes-test-'));
  try {
    const report = path.join(dir, 'report.json');
    const result = spawnSync(process.execPath, [path.join(repo, 'scripts/framework-compatibility.mjs'), 'vue3'], {
      cwd: repo, env: { ...process.env, PATH: dir, TYPE_TUNE_COMPAT_REPORT: report }, encoding: 'utf8',
    });
    assert.equal(result.status, 1, result.stderr);
    const [summary] = JSON.parse(fs.readFileSync(report, 'utf8'));
    assert.equal(summary.classification, 'BLOCKED');
    assert.match(summary.notes.join(' '), /npm version/);
    assert.equal(summary.steps[0].command, 'npm');
    assert.notEqual(summary.steps[0].status, 0);
    assert.ok(summary.steps[0].error);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('runner writes a failure report when the temporary directory is unavailable', () => {
  const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'type-tune-outcomes-test-'));
  try {
    const report = path.join(dir, 'report.json');
    const result = spawnSync(process.execPath, [path.join(repo, 'scripts/framework-compatibility.mjs'), 'vue3'], {
      cwd: repo, env: { ...process.env, TMPDIR: path.join(dir, 'missing'), TYPE_TUNE_COMPAT_REPORT: report }, encoding: 'utf8',
    });
    assert.equal(result.status, 1, result.stderr);
    const [summary] = JSON.parse(fs.readFileSync(report, 'utf8'));
    assert.equal(summary.classification, 'REGRESSION');
    assert.match(summary.notes.join(' '), /ENOENT/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
