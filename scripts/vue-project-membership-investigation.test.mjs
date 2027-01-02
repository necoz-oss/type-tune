import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const fixture = path.join(repo, 'fixtures/framework-compatibility/vue3');

test('vue-tsc lists imported SFCs but a wildcard declaration can mask a missing Vue import', () => {
  const project = fs.mkdtempSync(path.join(os.tmpdir(), 'type-tune-vue-membership-'));
  try {
    fs.cpSync(fixture, project, {
      recursive: true,
      filter: source => !['node_modules', 'dist', '.type-tune'].includes(path.basename(source)),
    });
    const run = (command, args) => {
      const result = spawnSync(command, args, { cwd: project, encoding: 'utf8', timeout: 240_000 });
      if (result.error) throw result.error;
      return result;
    };
    const install = run('npm', ['ci', '--no-audit', '--no-fund']);
    assert.equal(install.status, 0, install.stderr);
    const compiler = path.join(project, 'node_modules', '.bin', process.platform === 'win32' ? 'vue-tsc.cmd' : 'vue-tsc');
    const invoke = args => process.platform === 'win32'
      ? run(process.env.ComSpec || 'cmd.exe', ['/d', '/s', '/c', `"${compiler}" ${args.join(' ')}`])
      : run(compiler, args);
    const list = () => {
      const result = invoke(['--listFilesOnly', '--project', 'tsconfig.json']);
      assert.equal(result.status, 0, result.stderr);
      return result.stdout.split(/\r?\n/).map(name => name.replaceAll('\\', '/'));
    };
    assert(!list().some(name => name.endsWith('/reproductions/Hidden.vue')));
    const entry = path.join(project, 'src/main.ts');
    const source = fs.readFileSync(entry, 'utf8');
    fs.writeFileSync(entry, `${source}\nimport Hidden from '../reproductions/Hidden.vue';\nconsole.log(Hidden);\n`);
    assert(list().some(name => name.endsWith('/reproductions/Hidden.vue')));
    fs.writeFileSync(entry, `${source}\nimport Missing from '../reproductions/Missing.vue';\nconsole.log(Missing);\n`);
    const missing = list();
    assert(!missing.some(name => name.endsWith('/reproductions/Missing.vue')));
    const typecheck = invoke(['--noEmit', '--project', 'tsconfig.json']);
    assert.equal(typecheck.status, 0, `${typecheck.stdout}\n${typecheck.stderr}`);
  } finally {
    fs.rmSync(project, { recursive: true, force: true });
  }
});
