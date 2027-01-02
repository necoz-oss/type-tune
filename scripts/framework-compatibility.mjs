#!/usr/bin/env node
// Run pinned framework fixtures only in newly created temporary directories.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { expectedOutcomes, finishRun } from './framework-compatibility-outcomes.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const binary = path.join(repo, 'target/release/type-tune');
const selected = process.argv.slice(2);
const names = selected.length ? selected : Object.keys(expectedOutcomes);
const env = { ...process.env, CI: '1', NUXT_TELEMETRY_DISABLED: '1', NUXT_TELEMETRY_DISABLED_BY_ENV: '1' };
const summaries = [];
function run(dir, executable, args, label) {
  const output = spawnSync(executable, args, { cwd: dir, env, encoding: 'utf8', timeout: 240_000, maxBuffer: 32 * 1024 * 1024 });
  const result = { label, cwd: dir, command: executable, args, status: output.status, output: `${output.stdout ?? ''}${output.stderr ?? ''}`.trim() };
  if (output.error) { result.error = output.error.message; result.status = null; }
  console.log(`${label}: ${result.status === 0 ? 'PASS' : 'FAIL'}${result.error ? ` (${result.error})` : ''}`);
  return result;
}
function snapshots(dir) {
  const files = {}, directories = [], symlinks = {};
  function walk(folder, rel = '') {
    for (const entry of fs.readdirSync(folder, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name, 'en'))) {
      if (rel === '' && entry.name === 'node_modules') continue;
      const name = path.posix.join(rel, entry.name), target = path.join(folder, entry.name);
      if (entry.isSymbolicLink()) symlinks[name] = fs.readlinkSync(target);
      else if (entry.isDirectory()) { directories.push(name); walk(target, name); }
      else if (entry.isFile()) files[name] = createHash('sha256').update(fs.readFileSync(target)).digest('hex');
      else throw new Error(`Unexpected special file ${name}`);
    }
  }
  walk(dir); return { files, directories, symlinks };
}
function must(result) {
  if (result.status !== 0) throw new Error(`${result.label} failed:\n${result.output}`);
  return result;
}
function json(result) { must(result); return JSON.parse(result.output); }
function local(dir, name) { return path.join(dir, 'node_modules', '.bin', name); }
function compile(dir, name) { return run(dir, local(dir, name), ['--noEmit', '--project', 'tsconfig.json'], name); }
function vue3Build(dir, step, label) {
  const entry = path.join(dir, 'src/main.ts');
  const existing = fs.readFileSync(entry, 'utf8');
  const components = [];
  const visit = folder => {
    for (const item of fs.readdirSync(folder, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name, 'en'))) {
      const target = path.join(folder, item.name);
      if (item.isDirectory()) visit(target);
      else if (item.isFile() && item.name.endsWith('.vue')) components.push(`./${path.relative(path.dirname(entry), target).split(path.sep).join('/')}`);
    }
  };
  visit(path.join(dir, 'src'));
  const added = components.filter(specifier => !existing.includes(specifier)).map(specifier => `import ${JSON.stringify(specifier)};`).join('\n');
  if (added) fs.writeFileSync(entry, `${existing}\n${added}\n`);
  const config = path.join(dir, 'vite.config.mjs');
  const adapter = pathToFileURL(path.join(repo, 'packages/vue-vite-evidence-adapter/src/index.mjs')).href;
  fs.writeFileSync(config, `import { fileURLToPath, URL } from 'node:url';\nimport { typeTuneVueEvidence } from ${JSON.stringify(adapter)};\nexport default { plugins: typeTuneVueEvidence({ projectRoot: ${JSON.stringify(dir)} }), resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } } };\n`);
  return step(run(dir, local(dir, 'vite'), ['build', '--config', path.basename(config)], label));
}
function select(plan, markdown, symbol) {
  const entry = plan.entries.find(e => e.candidate.symbolName === symbol);
  assert(entry, `missing ${symbol}`);
  const before = `- [ignore] ${entry.candidate.id} \`${symbol}\``;
  const after = `- [apply] ${entry.candidate.id} \`${symbol}\``;
  assert(markdown.includes(before)); return markdown.replace(before, after);
}
function changed(before, after) { return [...new Set([...Object.keys(before), ...Object.keys(after)])].filter(key => before[key] !== after[key]).sort(); }
function prepareAndVerifyBaseline(dir, name, summary, step) {
  const npmVersion = step(run(dir, 'npm', ['--version'], 'npm --version'));
  if (npmVersion.status !== 0) { summary.classification = 'BLOCKED'; summary.notes.push('Could not determine npm version.'); return false; }
  summary.npm = npmVersion.output;
  const install = step(run(dir, 'npm', ['ci', '--no-audit', '--no-fund'], 'npm ci'));
  if (install.status !== 0) { summary.classification = 'BLOCKED'; summary.notes.push('Dependency installation failed.'); return false; }
  const pkg = name => { try { return JSON.parse(fs.readFileSync(path.join(dir, 'node_modules', name, 'package.json'))).version; } catch { return null; } };
  summary.versions = Object.fromEntries(['nuxt', 'vue', 'typescript', 'vue-tsc', '@vue/compiler-sfc', 'vue-template-compiler', 'vite', 'webpack'].map(name => [name, pkg(name)]).filter(([,v]) => v));
  if (name === 'nuxt3' || name === 'nuxt3-pages' || name === 'nuxt4') {
    const prepared = step(run(dir, local(dir, 'nuxt'), ['prepare'], 'nuxt prepare'));
    if (prepared.status !== 0) { summary.classification = 'BLOCKED'; summary.notes.push('Framework preparation failed.'); return false; }
    const generatedPath = name === 'nuxt4' ? '.nuxt/tsconfig.app.json' : '.nuxt/tsconfig.json';
    const generated = JSON.parse(fs.readFileSync(path.join(dir, generatedPath)));
    const rootConfig = JSON.parse(fs.readFileSync(path.join(dir, 'tsconfig.json')));
    summary.generatedConfig = {
      path: generatedPath,
      rootExtends: rootConfig.extends ?? null,
      rootReferences: rootConfig.references?.map(reference => reference.path) ?? [],
      aliases: Object.fromEntries(['~/*', '@/*', '#imports', '#build'].map(key => [key, generated.compilerOptions.paths[key] ?? null])),
      includes: generated.include,
      excludesNodeModules: generated.exclude.some(entry => entry.includes('node_modules')),
      nuxtDeclarationsExist: fs.existsSync(path.join(dir, '.nuxt/nuxt.d.ts')),
    };
    assert(summary.generatedConfig.aliases['~/*']);
    assert(summary.generatedConfig.nuxtDeclarationsExist);
  }
  const typecheck = name === 'nuxt3' || name === 'nuxt3-pages' || name === 'nuxt4'
    ? step(run(dir, local(dir, 'nuxt'), ['typecheck'], 'baseline nuxt typecheck'))
    : step(compile(dir, 'tsc'));
  const vuecheck = name === 'nuxt3' || name === 'nuxt3-pages' || name === 'nuxt4' ? typecheck : step(compile(dir, 'vue-tsc'));
  const build = name === 'vue3' ? vue3Build(dir, step, 'baseline vite build with compiler evidence')
    : name === 'vue27' ? step(run(dir, process.execPath, ['build.cjs'], 'baseline Vue 2 template compile'))
    : step(run(dir, local(dir, 'nuxt'), ['build'], 'baseline nuxt build'));
  summary.buildViteVersion = build.output.match(/vite v([\d.]+) building/i)?.[1] ?? null;
  if (name === 'vue3' && build.status === 0) {
    const evidence = JSON.parse(fs.readFileSync(path.join(dir, '.type-tune/vue-vite-build-evidence.json'), 'utf8'));
    const inventory = [];
    const visit = (folder, prefix = '') => {
      for (const entry of fs.readdirSync(folder, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name, 'en'))) {
        if (entry.name.startsWith('.') || entry.name === 'node_modules') continue;
        const relative = prefix ? `${prefix}/${entry.name}` : entry.name;
        if (entry.isDirectory()) visit(path.join(folder, entry.name), relative);
        else if (entry.isFile() && entry.name.endsWith('.vue')) inventory.push(relative);
      }
    };
    visit(dir);
    summary.sfcInventory = inventory;
    summary.compilerObservedSfc = evidence.sfc.map(sfc => sfc.file);
    assert.deepEqual(inventory, ['reproductions/Hidden.vue', 'src/App.vue', 'src/Card.vue', 'src/OrderCard.vue', 'src/Plain.vue']);
    assert(!summary.compilerObservedSfc.includes('reproductions/Hidden.vue'));
    summary.versions.compilerEvidence = evidence.versions;
    summary.versions.evidenceSfc = evidence.sfc.map(sfc => ({ file: sfc.file, calls: sfc.calls.map(call => ({ kind: call.kind, options: call.options })), templateComplete: sfc.templateAnalysis.complete, viteTransforms: sfc.viteTransforms.length, bundle: sfc.bundleFile }));
    assert.deepEqual(evidence.versions, { vite: '6.4.6', pluginVue: '5.2.4', vue: '3.5.45' });
    assert.deepEqual(evidence.sfc.map(sfc => sfc.file), ['src/App.vue', 'src/Card.vue', 'src/OrderCard.vue', 'src/Plain.vue']);
    assert(evidence.sfc.find(sfc => sfc.file === 'src/Card.vue').calls.some(call => call.kind === 'inline'));
    assert(evidence.sfc.find(sfc => sfc.file === 'src/OrderCard.vue').calls.some(call => call.kind === 'separate'));
    for (const call of evidence.sfc.flatMap(sfc => sfc.calls)) {
      const options = call.kind === 'separate' ? call.options : call.options.templateOptions;
      assert.deepEqual(options.delimiters, ['{{', '}}']);
      assert.equal(options.transforms, 0);
      assert.deepEqual(options.directives, []);
    }
  }
  if (typecheck.status !== 0 || vuecheck.status !== 0 || build.status !== 0) { summary.classification = 'BLOCKED'; summary.notes.push('Baseline compiler or build failed; no rewrite attempted.'); return false; }
  return true;
}

function verifyVue3Scan(dir, args, summary, step) {
  assert.equal(summary.candidates, 2);
  assert(summary.candidateDetails.some(c => c.symbol === 'Person' && c.referrers === 2 && c.vue.includes('src/Card.vue')));
  assert(summary.candidateDetails.some(c => c.symbol === 'Order' && c.blockers.length));
  // vue-tsc sees this template-only type import; scan must report it as unresolved.
  const hidden = path.join(dir, 'src/Hidden.vue');
  fs.copyFileSync(path.join(dir, 'reproductions/Hidden.vue'), hidden);
  must(step(compile(dir, 'vue-tsc')));
  const hiddenScan = json(step(run(dir, binary, args, 'scan with TypeScript template import')));
  const hiddenPerson = hiddenScan.candidates.find(candidate => candidate.symbolName === 'Person');
  assert(hiddenPerson && hiddenPerson.referrerCount === 2);
  assert(!hiddenPerson.readonlyReferrers?.some(referrer => referrer.path === 'src/Hidden.vue'));
  assert(hiddenScan.analysisLimitations?.some(l => l.path === 'src/Hidden.vue' && l.reason === 'unresolvedVueSfc'));
  const modelPath = path.join(dir, 'src/feature/model.ts');
  const model = fs.readFileSync(modelPath, 'utf8');
  fs.writeFileSync(modelPath, 'export interface Person { other: string }\n');
  const brokenTemplate = step(compile(dir, 'vue-tsc'));
  assert.notEqual(brokenTemplate.status, 0);
  assert(brokenTemplate.output.includes('src/Hidden.vue') && brokenTemplate.output.includes("Property 'name'"));
  fs.writeFileSync(modelPath, model);
  fs.unlinkSync(hidden);
  summary.notes.push('TypeScript template-only import is typechecked by vue-tsc and reported as unresolved.');
  const blocked = path.join(dir, 'src/Blocked.vue');
  fs.writeFileSync(blocked, "<template>{{ (/** @type {import('./feature/model').Person} */ ({})).name }}</template><script>export default {}</script>\n");
  const blockedScan = json(step(run(dir, binary, args, 'scan with unsafe component')));
  assert(blockedScan.analysisLimitations?.some(l => l.path === 'src/Blocked.vue'));
  const blockedExplain = json(step(run(dir, binary, [...args, '--explain'], 'explain with unsafe component')));
  assert.deepEqual(blockedExplain.analysisLimitations, blockedScan.analysisLimitations);
  must(step(run(dir, binary, ['plan', '--project', 'tsconfig.json', '--out', 'plan.json', '--markdown', 'plan.md', '--min-referrers', '1'], 'plan with unsafe component')));
  const blockedPlan = JSON.parse(fs.readFileSync(path.join(dir, 'plan.json')));
  const review = path.join(dir, 'plan.md');
  fs.writeFileSync(review, select(blockedPlan, fs.readFileSync(review, 'utf8'), 'Person'));
  const blockedBefore = snapshots(dir);
  for (const flags of [['--dry-run'], []]) {
    const attempt = step(run(dir, binary, ['apply', '--plan', 'plan.json', '--markdown', 'plan.md', ...flags], flags.length ? 'unsafe dry-run' : 'unsafe apply'));
    assert.notEqual(attempt.status, 0, 'unresolved component must block moves');
    assert(attempt.output.includes('src/Blocked.vue'));
    assert.deepEqual(snapshots(dir), blockedBefore, 'blocked move changed project');
  }
  fs.unlinkSync(blocked);
}

function verifyCompilerRollback(dir, step) {
  const broken = path.join(dir, 'src/broken.ts');
  fs.writeFileSync(broken, 'export const broken: string = 42;\n');
  const brokenBaseline = step(compile(dir, 'tsc'));
  assert.notEqual(brokenBaseline.status, 0);
  assert(brokenBaseline.output.includes('TS2322'));
  const failingBefore = snapshots(dir);
  for (const flags of [['--dry-run'], []]) {
    const failed = step(run(dir, binary, ['apply', '--plan', 'plan.json', '--markdown', 'plan.md', ...flags], flags.length ? 'compiler failure dry-run' : 'compiler failure apply'));
    assert.notEqual(failed.status, 0);
    assert(failed.output.includes('TS2322'));
    assert.deepEqual(snapshots(dir), failingBefore, 'validation failure did not restore all files');
  }
  fs.unlinkSync(broken);
}

function verifyAppliedFiles({ dir, name, summary, before, personCandidate, vuePaths, vueBefore, priorVue, plain }) {
  const after = snapshots(dir);
  summary.changedFiles = changed(before.files, after.files);
  assert.deepEqual(after.symlinks, before.symlinks, 'apply changed symlinks');
  const priorDirectories = new Set(before.directories);
  const expectedDirectories = [];
  for (let parent = path.posix.dirname(personCandidate.destinationPath); parent !== '.'; parent = path.posix.dirname(parent)) {
    if (!priorDirectories.has(parent)) expectedDirectories.push(parent);
  }
  assert.deepEqual(after.directories.filter(name => !priorDirectories.has(name)).sort(), expectedDirectories.sort(), 'unexpected directories after apply');
  assert(before.directories.every(name => after.directories.includes(name)), 'apply removed a directory');
  assert(![...Object.keys(after.files), ...after.directories, ...Object.keys(after.symlinks)].some(name => name.includes('.type-tune-')), 'transaction artifact remains');
  const oldSpecifier = name === 'nuxt3-pages' ? '~/model' : name === 'nuxt2' ? '../model' : './model';
  if (name !== 'vue3') {
    for (const strategy of personCandidate.vueScriptStrategies) {
      const updated = fs.readFileSync(path.join(dir, strategy.referrerPath), 'utf8');
      assert.equal(updated, vueBefore[strategy.referrerPath].replace(oldSpecifier, strategy.strategy.moduleSpecifier), 'Vue changes must be specifier only');
    }
    const expected = [personCandidate.sourcePath, personCandidate.destinationPath, ...personCandidate.referrerPaths, ...vuePaths].sort();
    assert.deepEqual(summary.changedFiles, expected, 'unexpected changes after apply');
  }
  if (name === 'vue3') {
    const updated = fs.readFileSync(path.join(dir, 'src/Card.vue'), 'utf8');
    assert.equal(updated, priorVue.replace("@/feature/model", "@/feature/types/feature"));
    assert.deepEqual(fs.readFileSync(path.join(dir, 'src/Plain.vue')), plain);
    assert(!summary.changedFiles.some(file => file.startsWith('src/beta/') || file === 'src/OrderCard.vue'));
    assert.deepEqual(summary.changedFiles, ['src/Card.vue', 'src/feature/model.ts', 'src/feature/types/feature.ts', 'src/feature/view.tsx']);
  }
}

for (const name of names) {
  assert(Object.hasOwn(expectedOutcomes, name), `unknown fixture ${name}`);
  const fixtureName = name === 'nuxt3-pages' ? 'nuxt3' : name;
  const fixture = path.join(repo, 'fixtures/framework-compatibility', fixtureName);
  const summary = { name, node: process.version, npm: null, fixture: `fixtures/framework-compatibility/${fixtureName}`, config: 'tsconfig.json', steps: [], notes: [] };
  const step = result => { summary.steps.push(result); return result; };
  let dir;
  try {
    assert(fs.existsSync(binary), 'Build with pnpm build first');
    dir = fs.mkdtempSync(path.join(os.tmpdir(), `type-tune-compat-${name}-`));
    fs.cpSync(fixture, dir, { recursive: true });
    if (name === 'nuxt3-pages') fs.unlinkSync(path.join(dir, 'app.vue'));
    if (!prepareAndVerifyBaseline(dir, name, summary, step)) continue;
    const args = ['scan', '--project', 'tsconfig.json', '--format', 'json', '--min-referrers', '1'];
    const preScan = snapshots(dir);
    const scan = step(run(dir, binary, args, 'scan'));
    assert.deepEqual(snapshots(dir), preScan, 'scan changed source files');
    if (scan.status !== 0) {
      if (name !== 'nuxt4') throw new Error(`Unexpected scan failure: ${scan.output}`);
      assert(scan.output.includes('unsupported project references (4)'));
      const generatedScan = step(run(dir, binary, ['scan', '--project', '.nuxt/tsconfig.app.json', '--format', 'json', '--min-referrers', '1'], 'scan generated app config'));
      assert.notEqual(generatedScan.status, 0);
      assert(generatedScan.output.includes('resolves outside native project root'));
      summary.classification = 'UNSUPPORTED'; summary.notes.push('Native configuration was rejected; no fallback was substituted.'); continue;
    }
    const scanData = JSON.parse(scan.output);
    summary.candidates = scanData.candidates.length;
    summary.candidateDetails = scanData.candidates.map(c => ({ symbol: c.symbolName, referrers: c.referrerCount, vue: c.readonlyReferrers?.map(r => r.path) ?? [], blockers: c.vueRewriteBlockers?.map(b => b.message) ?? [] }));
    summary.limitations = scanData.analysisLimitations ?? [];
    if (name !== 'vue3') {
      const vuePath = name === 'vue27' ? 'src/Card.vue' : 'pages/index.vue';
      assert.equal(summary.candidates, 1);
      assert(summary.candidateDetails.some(candidate => candidate.symbol === 'Person' && candidate.referrers === 2 && candidate.vue.includes(vuePath)));
    }
    // Keep evidence-boundary failures separate from independent SFC content limitations (recovered from b8dd545).
    const expectedLimitations = {
      vue3: ['src/App.vue', 'src/App.vue', 'src/Card.vue', 'src/OrderCard.vue'],
      nuxt3: ['app.vue', 'app.vue', 'pages/index.vue'],
      'nuxt3-pages': ['pages/index.vue', 'pages/index.vue'],
      vue27: ['src/Card.vue', 'src/Card.vue'],
      nuxt2: ['pages/index.vue', 'pages/index.vue'],
    };
    assert.deepEqual(summary.limitations.map(l => l.path), expectedLimitations[name], 'unexpected global analysis limitations');
    assert(summary.limitations.every(l => l.reason === 'unresolvedVueSfc'));
    assert(summary.limitations.every(l => l.path === 'app.vue' || ((l.message.includes('template') || l.message.includes('build evidence')) && !l.message.includes('style'))), 'unexpected limitation cause');
    const second = step(run(dir, binary, args, 'repeat scan'));
    assert.equal(second.output, scan.output, 'scan output is not deterministic');
    const explain = json(step(run(dir, binary, [...args, '--explain'], 'scan --explain')));
    assert.deepEqual(explain.analysisLimitations ?? [], summary.limitations);
    if (name === 'vue3') verifyVue3Scan(dir, args, summary, step);
    const plan = step(run(dir, binary, ['plan', '--project', 'tsconfig.json', '--out', 'plan.json', '--markdown', 'plan.md', '--min-referrers', '1'], 'plan'));
    if (plan.status !== 0) { summary.classification = 'REGRESSION'; summary.notes.push('Plan failed despite passing baseline.'); continue; }
    const planPath = path.join(dir, 'plan.json');
    const planData = JSON.parse(fs.readFileSync(planPath));
    const firstMarkdown = fs.readFileSync(path.join(dir, 'plan.md'), 'utf8');
    must(step(run(dir, binary, ['plan', '--project', 'tsconfig.json', '--out', 'plan.json', '--markdown', 'plan.md', '--min-referrers', '1'], 'repeat plan')));
    const secondPlan = JSON.parse(fs.readFileSync(planPath));
    assert.deepEqual(secondPlan.entries, planData.entries, 'plan entries are not deterministic');
    assert.deepEqual(secondPlan.options, planData.options, 'plan options are not deterministic');
    const withoutCreated = text => text.replace(/^Created: `[^`]+`$/m, 'Created: <timestamp>');
    assert.equal(withoutCreated(fs.readFileSync(path.join(dir, 'plan.md'), 'utf8')), withoutCreated(firstMarkdown), 'plan review differs beyond timestamp');
    const symbol = 'Person';
    const reviewPath = path.join(dir, 'plan.md');
    fs.writeFileSync(reviewPath, select(planData, fs.readFileSync(reviewPath, 'utf8'), symbol));
    if (name === 'vue3' && !summary.limitations.length) verifyCompilerRollback(dir, step);
    const before = snapshots(dir);
    const dry = step(run(dir, binary, ['apply', '--plan', 'plan.json', '--markdown', 'plan.md', '--dry-run'], 'reviewed dry-run'));
    assert.deepEqual(snapshots(dir), before, 'dry-run did not restore files');
    if (summary.limitations.length) {
      assert.notEqual(dry.status, 0, 'unresolved component must block apply');
      assert(summary.limitations.every(limitation => dry.output.includes(limitation.path)));
      const blockedApply = step(run(dir, binary, ['apply', '--plan', 'plan.json', '--markdown', 'plan.md'], 'reviewed apply with limitation'));
      assert.notEqual(blockedApply.status, 0, 'unresolved component must block actual apply');
      assert(summary.limitations.every(limitation => blockedApply.output.includes(limitation.path)));
      assert.deepEqual(snapshots(dir), before, 'blocked apply changed files');
      summary.classification = 'UNSUPPORTED'; summary.notes.push('Unresolved Vue component blocks all moves by design.'); continue;
    }
    if (dry.status !== 0) { summary.classification = 'REGRESSION'; summary.notes.push('Reviewed dry-run failed despite passing baseline.'); continue; }
    const personCandidate = planData.entries.find(entry => entry.candidate.symbolName === 'Person').candidate;
    const vuePaths = personCandidate.vueScriptStrategies.map(strategy => strategy.referrerPath);
    const vueBefore = Object.fromEntries(vuePaths.map(file => [file, fs.readFileSync(path.join(dir, file), 'utf8')]));
    const priorVue = name === 'vue3' ? fs.readFileSync(path.join(dir, 'src/Card.vue'), 'utf8') : null;
    const plain = name === 'vue3' ? fs.readFileSync(path.join(dir, 'src/Plain.vue')) : null;
    const applied = step(run(dir, binary, ['apply', '--plan', 'plan.json', '--markdown', 'plan.md'], 'reviewed apply'));
    if (applied.status !== 0) { summary.classification = 'REGRESSION'; summary.notes.push('Reviewed apply failed despite passing baseline.'); continue; }
    verifyAppliedFiles({ dir, name, summary, before, personCandidate, vuePaths, vueBefore, priorVue, plain });
    const finalTsc = step(compile(dir, 'tsc'));
    const finalVue = step(compile(dir, 'vue-tsc'));
    const finalNuxtCheck = name === 'nuxt3-pages' ? step(run(dir, local(dir, 'nuxt'), ['typecheck'], 'final nuxt typecheck')) : null;
    const finalBuild = name === 'vue3' ? vue3Build(dir, step, 'final vite build with regenerated compiler evidence')
      : name === 'vue27' ? step(run(dir, process.execPath, ['build.cjs'], 'final Vue 2 template compile'))
      : step(run(dir, local(dir, 'nuxt'), ['build'], 'final nuxt build'));
    summary.classification = [finalTsc, finalVue, finalBuild, ...(finalNuxtCheck ? [finalNuxtCheck] : [])].every(r => r.status === 0) ? 'VERIFIED' : 'REGRESSION';
    if (summary.classification === 'REGRESSION') summary.notes.push('Final compiler or build failed.');
  } catch (error) { summary.classification = 'REGRESSION'; summary.notes.push(String(error.stack ?? error)); }
  finally {
    summaries.push(summary);
    if (dir) {
      try { fs.rmSync(dir, { recursive: true, force: true }); }
      catch (error) { summary.classification = 'REGRESSION'; summary.notes.push(`Cleanup failed: ${String(error.stack ?? error)}`); }
    }
  }
}
const report = process.env.TYPE_TUNE_COMPAT_REPORT;
if (report) fs.writeFileSync(report, JSON.stringify(summaries, null, 2) + '\n');
for (const summary of summaries) console.log(`${summary.name}: ${summary.classification}${summary.notes.length ? ` — ${summary.notes.join(' ')}` : ''}`);
finishRun(names, summaries);
