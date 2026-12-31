import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { mkdtemp, mkdir, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const suppliedRoot = process.env.TYPE_TUNE_VUE_BUILD_ROOT;
const existingProject = process.env.TYPE_TUNE_VUE_BUILD_EXISTING === '1';
const replayExistingRoot = process.env.TYPE_TUNE_VUE_BUILD_REPLAY === '1';
const repositoryRoot = fileURLToPath(new URL('../../../', import.meta.url));
process.env.NODE_ENV = 'production';
const [{ build }, { typeTuneVueEvidence }] = await Promise.all([
  import('vite'),
  import('../src/index.mjs'),
]);
const requestedRoot = suppliedRoot ? path.resolve(suppliedRoot) : await mkdtemp(path.join(os.tmpdir(), 'type-tune-vite-evidence-'));
if (suppliedRoot) await mkdir(requestedRoot, { recursive: true });
const root = realpathSync.native(requestedRoot);
try {
  assert.throws(() => typeTuneVueEvidence({ projectRoot: root, compiler: {} }), /rejects injected/);
  assert.throws(() => typeTuneVueEvidence({ projectRoot: root, vuePlugin: () => ({}) }), /rejects injected/);
  if (!replayExistingRoot && !existingProject) {
    assert.throws(() => typeTuneVueEvidence({ projectRoot: root }), /Cannot find module/);
  }
  await writeFile(path.join(root, 'vite.input.mjs'), "export const evidenceDefine = 'pinned-input';\n");
  if (existingProject || replayExistingRoot) {
    const files = await findVueFiles(root);
    if (!files.length) throw new Error('existing Type Tune fixture has no Vue SFCs');
    try { await readFile(path.join(root, 'package.json')); }
    catch { await writePinnedManifest(root); }
    try { await readFile(path.join(root, 'package-lock.json')); }
    catch { await writePinnedLockfile(root); }
    const imports = files.map((file, index) => {
      const relative = path.relative('src', file).replaceAll(path.sep, '/');
      return `import Component${index} from './${relative}';`;
    }).join('\n');
    if (!replayExistingRoot) {
      await writeFile(path.join(root, 'index.html'), '<div id="app"></div><script type="module" src="/src/type-tune-vite-entry.js"></script>\n');
      await writeFile(path.join(root, 'src/type-tune-vite-entry.js'), `${imports}\nconsole.log(${files.map((_, index) => `Component${index}`).join(', ')});\n`);
    }
    await linkVueRuntime(root);
  } else {
    await mkdir(path.join(root, 'src'));
    await linkVueRuntime(root);
    await writePinnedManifest(root);
    await writePinnedLockfile(root);
    await writeFile(path.join(root, 'index.html'), '<div id="app"></div><script type="module" src="/src/main.js"></script>\n');
    await writeFile(path.join(root, 'src/main.js'), "import Inline from './Inline.vue'; import Separate from './Separate.vue'; console.log(Inline, Separate);\n");
    await writeFile(path.join(root, 'src/types.d.ts'), 'export type Person = { name: string };\n');
    await writeFile(path.join(root, 'src/Inline.vue'), '<script setup lang="ts">import type { Person } from "./types"; defineProps<{ owner: Person }>(); const person: Person = { name: "Ada" };</script><template><p>🧭 {{ person.name }} + {{ person.name }} · {{ person.name }}</p></template>\n');
    await writeFile(path.join(root, 'src/Separate.vue'), '<script lang="ts">export default { name: "Separate" }</script><template><p>🧭 {{ person.name }} + {{ person.name }} · {{ person.name }}</p></template>\n');
  }
  const config = path.join(root, 'vite.config.mjs');
  const adapter = fileURLToPath(new URL('../src/index.mjs', import.meta.url));
  await writeFile(config, `import { evidenceDefine } from './vite.input.mjs';\nimport { typeTuneVueEvidence } from ${JSON.stringify(pathToFileURL(adapter).href)};\nexport default { define: { __TYPE_TUNE_EVIDENCE_INPUT__: JSON.stringify(evidenceDefine) }, plugins: typeTuneVueEvidence({ projectRoot: ${JSON.stringify(root)} }) };\n`);
  await build({ root, configFile: config, logLevel: 'silent' });
  const evidencePath = path.join(root, '.type-tune/vue-vite-build-evidence.json');
  const firstEvidence = await readFile(evidencePath);
  if (!replayExistingRoot) {
    const replay = spawnSync(process.execPath, [fileURLToPath(import.meta.url)], {
      cwd: repositoryRoot,
      env: { ...process.env, TYPE_TUNE_VUE_BUILD_ROOT: root, TYPE_TUNE_VUE_BUILD_REPLAY: '1' },
      encoding: 'utf8',
    });
    if (replay.status !== 0) throw new Error(`fresh-process Vite replay failed:\n${replay.stdout}\n${replay.stderr}`);
  }
  const secondEvidence = await readFile(evidencePath);
  if (!replayExistingRoot) {
    const first = JSON.parse(firstEvidence.toString('utf8'));
    const second = JSON.parse(secondEvidence.toString('utf8'));
    const differences = [];
    const compare = (left, right, key = '$') => {
      if (differences.length >= 30) return;
      if (left && right && typeof left === 'object' && typeof right === 'object') {
        for (const property of new Set([...Object.keys(left), ...Object.keys(right)])) compare(left[property], right[property], `${key}.${property}`);
      } else if (left !== right) differences.push(`${key}: ${JSON.stringify(left)} -> ${JSON.stringify(right)}`);
    };
    compare(first, second);
    assert.deepEqual(secondEvidence, firstEvidence, `repeated fresh-process pinned builds must emit deterministic evidence\n${differences.join('\n')}`);
  }
  const evidence = JSON.parse(secondEvidence.toString('utf8'));
  assert.equal(evidence.verifiedByAdapter, true);
  assert.deepEqual(evidence.versions, { vite: '7.2.2', pluginVue: '6.0.2', vue: '3.5.45' });
  if (existingProject) {
    assert.ok(evidence.sfc.some((item) => item.file === 'src/Card.vue'));
  } else if (!replayExistingRoot) {
    assert.deepEqual(evidence.sfc.map((item) => item.file), ['src/Inline.vue', 'src/Separate.vue']);
    assert.ok(evidence.sfc.find((item) => item.file === 'src/Inline.vue').calls.some((call) => call.kind === 'inline'));
    assert.ok(evidence.sfc.find((item) => item.file === 'src/Separate.vue').calls.some((call) => call.kind === 'separate'));
    for (const call of evidence.sfc.flatMap(item => item.calls)) {
      const options = call.kind === 'separate' ? call.options : call.options.templateOptions;
      assert.deepEqual(options.delimiters, ['{{', '}}']);
      assert.equal(options.transforms, 0);
      assert.deepEqual(options.directives, []);
    }
    for (const file of ['src/Inline.vue', 'src/Separate.vue']) {
      const analysis = evidence.sfc.find((item) => item.file === file).templateAnalysis;
      assert.deepEqual(analysis.expressions.map(expression => expression.source), ['person.name', 'person.name', 'person.name'], JSON.stringify(analysis));
      assert.equal(analysis.expressionCount, 3);
      assert.equal(analysis.complete, true);
      assert.ok(analysis.expressions.every((expression, index) => index === 0 || analysis.expressions[index - 1].endByte <= expression.startByte));
    }
    assert.ok(evidence.configDependencies.includes('vite.input.mjs'));
    assert.ok(evidence.projectInputs.some((input) => input.file === 'src/types.d.ts'));
  }
  assert.ok(evidence.sfc.every((item) => item.viteTransforms.length > 0 && item.bundleSha256));
} finally {
  if (!suppliedRoot) await rm(root, { recursive: true, force: true });
}

async function linkVueRuntime(projectRoot) {
  const projectNodeModules = path.join(projectRoot, 'node_modules');
  await mkdir(projectNodeModules, { recursive: true });
  for (const name of ['vite', '@vitejs/plugin-vue']) {
    const target = path.join(projectNodeModules, name);
    await mkdir(path.dirname(target), { recursive: true });
    try { await symlink(path.join(repositoryRoot, 'packages/vue-vite-evidence-adapter/node_modules', name), target, 'junction'); }
    catch (error) { if (error.code !== 'EEXIST') throw error; }
  }
  const projectVue = path.join(projectNodeModules, 'vue');
  const adapterVue = path.join(repositoryRoot, 'packages/vue-vite-evidence-adapter/node_modules/vue');
  try { await symlink(adapterVue, projectVue, 'junction'); }
  catch (error) { if (error.code !== 'EEXIST') throw error; }
}

async function writePinnedManifest(projectRoot) {
  await writeFile(path.join(projectRoot, 'package.json'), JSON.stringify({
    type: 'module',
    devDependencies: { vite: '7.2.2', '@vitejs/plugin-vue': '6.0.2', vue: '3.5.45' },
  }, null, 2) + '\n');
}
async function writePinnedLockfile(projectRoot) {
  await writeFile(path.join(projectRoot, 'package-lock.json'), JSON.stringify({
    name: 'type-tune-vue-vite-evidence-fixture',
    version: '1.0.0',
    lockfileVersion: 3,
    packages: { '': { devDependencies: { vite: '7.2.2', '@vitejs/plugin-vue': '6.0.2', vue: '3.5.45' } } },
  }, null, 2) + '\n');
}

async function findVueFiles(directory, relative = '') {
  const found = [];
  for (const entry of (await readdir(directory, { withFileTypes: true })).sort((a, b) => a.name.localeCompare(b.name, 'en'))) {
    if (['.type-tune', 'dist', 'node_modules', '.git'].includes(entry.name)) continue;
    const next = relative ? `${relative}/${entry.name}` : entry.name;
    if (entry.isDirectory()) found.push(...await findVueFiles(path.join(directory, entry.name), next));
    else if (entry.isFile() && entry.name.endsWith('.vue')) found.push(next);
  }
  return found;
}
