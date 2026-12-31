#!/usr/bin/env node
// Proves the exact Vite 6 Vue compiler profile on supported syntax without changing the six-fixture matrix.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const fixture = path.join(repo, 'fixtures/vue-vite6-positive');
const originalLock = path.join(repo, 'fixtures/framework-compatibility/vue3/package-lock.json');
const binary = path.join(repo, 'target/release', process.platform === 'win32' ? 'type-tune.exe' : 'type-tune');
const project = fs.mkdtempSync(path.join(os.tmpdir(), 'type-tune-vue-vite6-positive-'));
const env = { ...process.env, CI: '1' };

function run(executable, args, label) {
  const result = spawnSync(executable, args, {
    cwd: project,
    env,
    encoding: 'utf8',
    timeout: 240_000,
    maxBuffer: 16 * 1024 * 1024,
  });
  const output = `${result.stdout ?? ''}${result.stderr ?? ''}`.trim();
  console.log(`${label}: ${result.status === 0 ? 'PASS' : 'FAIL'}`);
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${label} failed:\n${output}`);
  return output;
}

function snapshot() {
  const files = {};
  const walk = (directory, relative = '') => {
    for (const entry of fs.readdirSync(directory, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name, 'en'))) {
      if (relative === '' && entry.name === 'node_modules') continue;
      const current = path.join(directory, entry.name);
      const name = relative ? `${relative}/${entry.name}` : entry.name;
      if (entry.isDirectory()) walk(current, name);
      else if (entry.isFile()) files[name] = createHash('sha256').update(fs.readFileSync(current)).digest('hex');
      else throw new Error(`Unexpected non-regular file in fixture: ${name}`);
    }
  };
  walk(project);
  return files;
}

function buildWithEvidence(label) {
  const config = path.join(project, 'vite.config.mjs');
  const adapter = pathToFileURL(path.join(repo, 'packages/vue-vite-evidence-adapter/src/index.mjs')).href;
  fs.writeFileSync(config, `import { typeTuneVueEvidence } from ${JSON.stringify(adapter)};\nexport default { plugins: typeTuneVueEvidence({ projectRoot: ${JSON.stringify(project)} }) };\n`);
  run(path.join(project, 'node_modules/.bin/vite'), ['build', '--config', 'vite.config.mjs'], label);
  const evidence = JSON.parse(fs.readFileSync(path.join(project, '.type-tune/vue-vite-build-evidence.json'), 'utf8'));
  assert.deepEqual(evidence.versions, { vite: '6.4.6', pluginVue: '5.2.4', vue: '3.5.45' });
  assert.deepEqual(evidence.sfc.map(sfc => sfc.file), ['src/Card.vue']);
  const card = evidence.sfc[0];
  assert(card.templateAnalysis.complete);
  assert.deepEqual(card.templateAnalysis.expressions.map(expression => expression.source), ['person.name']);
  const inlineCall = card.calls.find(call => call.kind === 'inline');
  assert(inlineCall, 'Vite 6 profile did not record inline compilation');
  assert.deepEqual(inlineCall.options.templateOptions.delimiters, ['{{', '}}']);
  assert.equal(inlineCall.options.templateOptions.transforms, 0);
  assert.deepEqual(inlineCall.options.templateOptions.directives, []);
  assert(card.viteTransforms.length > 0);
  assert(card.bundleFile && card.bundleSha256);
  assert(evidence.projectInputs.some(input => input.file === 'package.json' && input.sha256));
  assert(evidence.projectInputs.some(input => input.file === 'package-lock.json' && input.sha256));
  assert(evidence.projectInputs.some(input => input.file === 'vite.config.mjs' && input.sha256));
  return evidence;
}

function typecheck(label) {
  run(path.join(project, 'node_modules/.bin/tsc'), ['--noEmit', '--project', 'tsconfig.json'], `${label} tsc`);
  run(path.join(project, 'node_modules/.bin/vue-tsc'), ['--noEmit', '--project', 'tsconfig.json'], `${label} vue-tsc`);
}

try {
  assert(fs.existsSync(binary), 'Run pnpm build before this fixture.');
  fs.cpSync(fixture, project, { recursive: true });
  fs.copyFileSync(originalLock, path.join(project, 'package-lock.json'));
  const manifest = JSON.parse(fs.readFileSync(path.join(project, 'package.json'), 'utf8'));
  assert.deepEqual(manifest.dependencies, {
    vue: '3.5.45',
    typescript: '6.0.3',
    'vue-tsc': '3.3.14',
    vite: '6.4.6',
    '@vitejs/plugin-vue': '5.2.4',
  });
  run('npm', ['ci', '--no-audit', '--no-fund'], 'npm ci (original Vite 6 lockfile)');
  for (const [name, expected] of Object.entries({ vite: '6.4.6', '@vitejs/plugin-vue': '5.2.4', vue: '3.5.45' })) {
    assert.equal(JSON.parse(fs.readFileSync(path.join(project, 'node_modules', name, 'package.json'))).version, expected);
  }

  typecheck('baseline');
  buildWithEvidence('baseline Vite build');

  const evidencePath = path.join(project, '.type-tune/vue-vite-build-evidence.json');
  const savedEvidence = fs.readFileSync(evidencePath);
  const altered = JSON.parse(savedEvidence);
  altered.plugins.splice(altered.plugins.indexOf('vite:force-systemjs-wrap-complete'), 0, 'vite:force-amd-wrap-require');
  altered.plugins.splice(altered.plugins.indexOf('commonjs'), 0, 'vite:prepare-out-dir');
  altered.plugins.splice(altered.plugins.indexOf('vite:manifest'), 0, 'vite:license');
  fs.writeFileSync(evidencePath, JSON.stringify(altered));
  const rejected = JSON.parse(run(binary, ['scan', '--project', 'tsconfig.json', '--format', 'json', '--min-referrers', '2'], 'reject Vite 7 inventory with Vite 6 versions'));
  assert(rejected.analysisLimitations?.some(item => item.reason === 'unresolvedVueSfc'));
  fs.writeFileSync(evidencePath, savedEvidence);

  const scanArgs = ['scan', '--project', 'tsconfig.json', '--format', 'json', '--min-referrers', '2'];
  const scan = JSON.parse(run(binary, scanArgs, 'Rust scan with persisted evidence validation'));
  assert.deepEqual(scan.analysisLimitations ?? [], []);
  const person = scan.candidates.find(candidate => candidate.symbolName === 'Person');
  assert(person, 'Rust scan did not find Person');
  assert.equal(person.referrerCount, 2);
  assert(person.vueScriptStrategies?.some(strategy => strategy.referrerPath === 'src/Card.vue'));

  run(binary, ['plan', '--project', 'tsconfig.json', '--out', '.type-tune/plan.json', '--markdown', '.type-tune/plan.md', '--min-referrers', '2'], 'review plan');
  const planPath = path.join(project, '.type-tune/plan.json');
  const plan = JSON.parse(fs.readFileSync(planPath, 'utf8'));
  const entry = plan.entries.find(item => item.candidate.symbolName === 'Person');
  assert(entry, 'review plan omitted Person');
  const reviewPath = path.join(project, '.type-tune/plan.md');
  const oldReview = fs.readFileSync(reviewPath, 'utf8');
  const ignore = `- [ignore] ${entry.candidate.id} \`Person\``;
  assert(oldReview.includes(ignore));
  fs.writeFileSync(reviewPath, oldReview.replace(ignore, `- [apply] ${entry.candidate.id} \`Person\``));

  const beforeDryRun = snapshot();
  run(binary, ['apply', '--plan', '.type-tune/plan.json', '--markdown', '.type-tune/plan.md', '--dry-run'], 'reviewed dry-run');
  assert.deepEqual(snapshot(), beforeDryRun, 'dry-run did not restore the full project snapshot');

  const vueBefore = fs.readFileSync(path.join(project, 'src/Card.vue'), 'utf8');
  const sourceBeforeApply = Object.fromEntries(fs.readdirSync(path.join(project, 'src'), { recursive: true })
    .filter(name => fs.statSync(path.join(project, 'src', name)).isFile())
    .map(name => [name.split(path.sep).join('/'), fs.readFileSync(path.join(project, 'src', name), 'utf8')]));
  run(binary, ['apply', '--plan', '.type-tune/plan.json', '--markdown', '.type-tune/plan.md'], 'reviewed apply');
  const moved = fs.readFileSync(path.join(project, 'src/Card.vue'), 'utf8');
  const cardStrategy = entry.candidate.vueScriptStrategies.find(strategy => strategy.referrerPath === 'src/Card.vue');
  assert(cardStrategy, 'review plan omitted the Vue rewrite strategy');
  assert.equal(moved, vueBefore.replace("'./model'", `'${cardStrategy.strategy.moduleSpecifier}'`));
  assert(fs.existsSync(path.join(project, entry.candidate.destinationPath)));
  const sourceAfterApply = Object.fromEntries(fs.readdirSync(path.join(project, 'src'), { recursive: true })
    .filter(name => fs.statSync(path.join(project, 'src', name)).isFile())
    .map(name => [name.split(path.sep).join('/'), fs.readFileSync(path.join(project, 'src', name), 'utf8')]));
  const changedSourceFiles = [...new Set([...Object.keys(sourceBeforeApply), ...Object.keys(sourceAfterApply)])]
    .filter(name => sourceBeforeApply[name] !== sourceAfterApply[name]).sort();
  const destinationFromSource = path.posix.relative('src', entry.candidate.destinationPath);
  assert.deepEqual(changedSourceFiles, ['Card.vue', 'model.ts', destinationFromSource, 'view.ts'].sort());

  typecheck('post-move');
  const postEvidence = buildWithEvidence('post-move Vite build with regenerated evidence');
  assert.equal(postEvidence.sfc[0].templateAnalysis.expressionCount, 1);
  const postScan = JSON.parse(run(binary, scanArgs, 'post-move Rust scan with persisted evidence validation'));
  assert.deepEqual(postScan.analysisLimitations ?? [], []);
  console.log('Vite 6 positive type-move fixture: VERIFIED');
} finally {
  fs.rmSync(project, { recursive: true, force: true });
}
