import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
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
    const script = `import { validateOutcomes } from './scripts/framework-compatibility-outcomes.mjs'; process.exitCode = Number(validateOutcomes(${JSON.stringify(names)}, ${JSON.stringify(summaries)}).length > 0);`;
    assert.equal(spawnSync(process.execPath, ['--input-type=module', '-e', script]).status, status);
  });
}

test('missing fixture result fails', () => {
  assert.notEqual(validateOutcomes(Object.keys(expectedOutcomes), all.slice(1)).length, 0);
});
