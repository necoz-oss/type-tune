# Vue and Nuxt compatibility evidence

This is an execution record for small **synthetic** applications, not a claim of support for every
application or a reproduction of the unnamed real projects in issue #28. Runs used Linux x64,
Node 22.23.5, npm 10.9.9, type-tune 1.1.0 and the fixture lockfiles. Each fixture was installed
with `npm ci` and tested in a fresh temporary directory. All selected configs below are the fixture's
native configs; no generated Nuxt configuration was edited or replaced.

`VERIFIED` means a reviewed apply passed the actual local TypeScript and Vue typecheckers and the
listed framework build or compiler step for that fixture. It does not imply template reference
coverage outside the tested scenario. `UNSUPPORTED` means type-tune intentionally rejected the
selected input or move. A scan success alone is not an apply result.

| Fixture | Framework and compiler versions | Config and baseline | Scan | Reviewed dry-run / apply | Final typecheck / build | Classification |
| --- | --- | --- | --- | --- | --- | --- |
| Vue 3 | Vue 3.5.45; TypeScript 6.0.3; vue-tsc 3.3.14; compiler-sfc 3.5.45; Vite 6.4.6 | Native `tsconfig.json`; tsc, vue-tsc and Vite build passed | 2 candidates; no global limitation. `Person`: 2 referrers including direct alias Vue import; `Order`: 2 including a Vue barrel blocker | `Person` passed / passed; `Order` left ignored | tsc, vue-tsc and Vite build passed | VERIFIED for this selected move |
| Nuxt 3 with `app.vue` | Nuxt 3.17.7; Vue 3.5.46; TypeScript 5.8.3; vue-tsc 2.2.12; compiler-sfc 3.5.46; Vite 6.4.6 | Native root `tsconfig.json` extends generated `.nuxt/tsconfig.json`; Nuxt prepare, typecheck and build passed | 1 candidate; 2 referrers; template-only `app.vue` is unresolved | Both rejected before writes | Not applicable; original baseline passed | UNSUPPORTED for this selected project |
| Nuxt 3 pages-only | Same pinned Nuxt 3 toolchain | Same native generated config; the separate fixture variant omits `app.vue` and uses Nuxt's default app. Prepare, typecheck and build passed | 1 candidate; 2 referrers, including `~/model` in a Vue page; no global limitation | Passed / passed | tsc, vue-tsc, Nuxt typecheck and Nuxt build passed | VERIFIED for this selected move |
| Nuxt 4 | Nuxt 4.2.2; Vue 3.5.46; TypeScript 5.8.3; vue-tsc 3.3.14; compiler-sfc 3.5.46; Nuxt build used Vite 7.3.8 | Native root solution `tsconfig.json`; prepare, Nuxt typecheck and build passed | Root scan rejected: 4 project references. Direct generated app-config scan rejected at project boundary | Not attempted | Not applicable; original baseline passed | UNSUPPORTED native configuration |
| Vue 2.7 | Vue 2.7.16; TypeScript 4.9.5; vue-tsc 1.8.27; vue-template-compiler 2.7.16 | Native fixture `tsconfig.json`; tsc, vue-tsc and Vue 2 SFC template compilation passed | 1 candidate; 2 referrers including Vue script; no global limitation | Passed / passed | tsc, vue-tsc and Vue 2 SFC template compilation passed | VERIFIED for this selected move; no full application bundler build |
| Nuxt 2 | Nuxt 2.18.1; Vue 2.7.16; TypeScript 4.9.5; vue-tsc 1.8.27; vue-template-compiler 2.7.16; webpack 4.47.0; @nuxt/typescript-build 2.1.0 | Native fixture `tsconfig.json` and `nuxt.config.js`; tsc, vue-tsc and Nuxt production build passed | 1 candidate; 2 referrers including Vue page; no global limitation | Passed / passed | tsc, vue-tsc and Nuxt production build passed | VERIFIED for this selected move |

Nuxt 2 initially installed webpack 5 through the dependency graph and its baseline build failed
before type-tune ran. The final pinned fixture explicitly installs Nuxt 2's expected webpack 4.47.0;
its clean-install baseline and post-apply build passed. This is a fixture setup correction, not a
rewrite regression. Vue 2 and Nuxt 2 are end-of-life toolchains; results are limited to these exact
versions and do not imply that modern Vue compiler behavior applies to them.

## Scope and safety observations

- The Vue 3 fixture includes `.ts` and `.tsx` consumers, `<script setup lang="ts">`,
  `<script lang="ts">`, relative and `@/` aliases, a Vue barrel import, two independently reviewed
  candidates and a static `v-pre` JavaScript component. The selected `Person` move changed only
  the source, destination, TypeScript referrer and Vue import specifier; template and style bytes,
  the JavaScript component, and the ignored barrel-dependent candidate remained unchanged.
- An added JavaScript SFC with a JSDoc import in its template produced an analysis limitation.
  Both a reviewed dry-run and apply were rejected, and full non-dependency snapshots were unchanged.
  The Vue 3 fixture also injected a known TypeScript error *after* its successful baseline; failed
  validation restored the full snapshot for dry-run and apply. The error was removed before the
  successful moves.
- The Nuxt 3 generated config maps `~/*` to `../*`, has `#imports` and `#build` aliases, includes
  generated `.nuxt/nuxt.d.ts`, and excludes `../node_modules`. The pages-only fixture retained that
  config and rewrote `~/model` to `~/types/model`. The project-local compiler binaries were used.
  Generated paths remain excluded from type-tune's default scan; the successful fixture does not
  establish that arbitrary generated consumers are covered.
- The Nuxt 4 root references `.nuxt/tsconfig.app.json`, `.server.json`, `.shared.json` and
  `.node.json`. The generated app config maps `~/*` to `../app/*`, includes `.nuxt/nuxt.d.ts`,
  and refers to `../node_modules`. Selecting the root is rejected for project references; selecting
  `.nuxt/tsconfig.app.json` separately fails because `../node_modules` resolves outside the inferred
  `.nuxt` project root. No workspace-wide coverage is inferred from a generated subproject.
- **Known discovery regression:** [#46](https://github.com/necoz-oss/type-tune/issues/46) records a
  Vue 3 TypeScript-template-only `import()` reference that vue-tsc typechecks but type-tune omits
  from referrers without a limitation. The runner reproduces the discrepancy; it does not claim a
  broken rewrite for that example. The verified Vue 3 row above excludes that extra component and
  is not a claim of complete template coverage.
- No existing public application was tested in this run. Generated Nuxt files and build artifacts
  were produced in temporary copies only. Rewrites did not modify upstream repositories.

## Reproduce

Use Node 22.23.5 and npm 10.9.9, install the repository's normal dependencies, then build type-tune:

```sh
pnpm build
TYPE_TUNE_COMPAT_REPORT=/tmp/type-tune-framework-results.json node scripts/framework-compatibility.mjs
```

The runner copies each fixture and its lockfile to a fresh temporary directory, installs its pinned
packages, runs the native prepare/typecheck/build commands, and cleans up afterward. It checks scan
and plan determinism (excluding plan creation timestamps), approved Markdown selection, file,
directory and symlink snapshots around dry-runs, selected changed files after apply, and remaining
transaction artifacts. Snapshots exclude `node_modules` and record symlink targets without following
them, so generated files located inside dependencies are outside that comparison. It does not touch
a source checkout of an upstream application. It prints
`FAIL` for deliberate negative tests and intentional safety rejections; the JSON output contains
exact commands' outputs, statuses, versions and classifications. Pass individual names such as
`vue3`, `nuxt3`, `nuxt3-pages`, `nuxt4`, `vue27` or `nuxt2` to run a subset. The `nuxt3-pages`
variant is produced by removing the optional fixture `app.vue` **before** Nuxt prepare; the
native tsconfig and generated files are unchanged.

The manually dispatched **Framework compatibility** workflow runs the same clean-install matrix;
it is not part of every pull request. The existing `pnpm test:vue-tsc` and
`pnpm test:compiler-versions` provide the regular, narrower compiler checks. The separate Windows
job exercises compiler validation, not these full Linux framework builds.
