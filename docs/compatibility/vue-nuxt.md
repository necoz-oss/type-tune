# Vue and Nuxt compatibility evidence

This record covers small **synthetic** applications, not every application or the unnamed projects
in issue #28. The final run used Linux x64, Node 22.23.5, npm 10.9.9, type-tune 1.1.0 and each
fixture's lockfile. Each was installed using `npm ci` in a fresh temporary directory. Nuxt used its
native generated configuration; none was edited or replaced.

`VERIFIED` means a reviewed apply and the local typecheck and framework build or compiler passed.
`UNSUPPORTED` means the input or selected move was intentionally rejected. `BLOCKED` means fixture
installation, preparation or baseline failed; `REGRESSION` means a previously expected operation or
runner assertion failed. A successful scan alone is not a successful apply. Expected nonzero
negative-test commands are checked explicitly and do not make a failing baseline supported.

## Compatibility comparison

The PR #47 column records the original published results. The initial PR #48 run used Node 26.14.0
and successfully installed and built all six fixtures. Its runner stopped on the newly introduced
limitations before trying apply for four fixtures, reporting them as `REGRESSION`. The final run used
the documented Node 22 toolchain and verified the expected dry-run and apply rejections. Fixtures
were unchanged throughout. The final `UNSUPPORTED` classifications are intentional restrictions,
not a claim that the four previously verified moves remain compatible.

| Fixture | Toolchain | PR #47 | Initial PR #48 | Final | Exact remaining restriction |
| --- | --- | --- | --- | --- | --- |
| Vue 3 | Vue 3.5.45, TypeScript 6.0.3, vue-tsc 3.3.14, Vite 6.4.6, `@vitejs/plugin-vue` 5.2.4 | VERIFIED | REGRESSION | UNSUPPORTED | The evidence inventory includes `reproductions/Hidden.vue`, which the fixture build does not compile. `src/App.vue` contains unsupported component tags, `src/OrderCard.vue` uses an unsupported ordinary-script template binding, and `Order` has a Vue barrel rewrite blocker. |
| Nuxt 3 with `app.vue` | Nuxt 3.17.7, Vue 3.5.46, TypeScript 5.8.3, vue-tsc 2.2.12 | UNSUPPORTED | UNSUPPORTED | UNSUPPORTED | Template-only `app.vue` contains `<NuxtPage />`; `pages/index.vue` also has dynamic interpolation. |
| Nuxt 3 pages-only | Same Nuxt 3 toolchain | VERIFIED | REGRESSION | UNSUPPORTED | `pages/index.vue` contains `{{ person.name }}`. |
| Nuxt 4 | Nuxt 4.2.2, Vue 3.5.46, TypeScript 5.8.3, vue-tsc 3.3.14 | UNSUPPORTED | UNSUPPORTED | UNSUPPORTED | The root config has four project references; the generated app config crosses the native project boundary. |
| Vue 2.7 | Vue 2.7.16, TypeScript 4.9.5, vue-tsc 1.8.27, vue-template-compiler 2.7.16 | VERIFIED | REGRESSION | UNSUPPORTED | `src/Card.vue` contains `{{ person.name }}`. |
| Nuxt 2 | Nuxt 2.18.1, Vue 2.7.16, TypeScript 4.9.5, vue-tsc 1.8.27, webpack 4.47.0 | VERIFIED | REGRESSION | UNSUPPORTED | `pages/index.vue` contains `{{ person.name }}`. |

All six final fixture installations and original baseline compiler and build commands passed. For
all five scannable fixtures, scan and plan results were deterministic and reviewed dry-run and apply
returned nonzero with the expected unresolved file names; full non-dependency snapshots were
unchanged. Nuxt 4's two scan failures were the expected project-boundary rejections. Final framework
builds after apply were not run because no move was applied. Vue 2.7's baseline uses SFC template
compilation, not a full application bundler. Nuxt 2's fixture pins webpack 4.47.0 because the
unfixed dependency graph initially installed webpack 5 and failed its baseline.

## Issue #53 Vue 3 compiler profile check

The original Vue 3 lockfile resolves exactly to Vite 6.4.6, `@vitejs/plugin-vue` 5.2.4, and Vue
3.5.45. A production build using the public plugin-vue compiler override completed with inline and
separate template calls, effective option receipts, UTF-8 expression ranges, Vite transform links,
bundle membership, and project fingerprints. The Rust verifier recognizes the exact version and
plugin profile, then rejects the artifact because the build does not cover the SFC inventory:
`reproductions/Hidden.vue` is inventoried but not compiled. Independently, `src/App.vue` uses
component tags outside the template AST subset, and `src/OrderCard.vue` uses a binding from an
ordinary script's `data()` option, which the current interpolation resolver does not support.
These limitations block the selected move.
The fixture's successful type-move assertion was not weakened, and Vue 3 is not marked supported.
The Vite 7.2.2 / plugin-vue 6.0.2 / Vue 3.5.45 adapter fixture continues to pass separately.

An additional positive regression fixture at `fixtures/vue-vite6-positive` isolates the same exact
Vite 6.4.6 / plugin-vue 5.2.4 / Vue 3.5.45 profile and uses only the already supported interpolation
subset. It reuses the original Vue 3 lockfile, validates complete evidence through the Rust scan,
performs a reviewed type move with a dry-run snapshot check, runs real `vue-tsc`, rebuilds with Vite,
and validates regenerated evidence in a post-move Rust scan. This proves the older compiler
integration on supported syntax. It is an additional regression fixture and does not replace or
change the original six-fixture Vue 3 outcome.

## Safety boundary

Supported TypeScript scripts still contribute referrers and can receive specifier-only edits.
Template and style text are not rewritten. Dynamic or unrecognized templates stay unresolved even
when their visible bindings appear to come from the script: custom compiler settings, directives,
type expressions, aliases, barrels and inline `import()` references need complete analysis before
independence can be established. External, preprocessed and malformed templates remain unresolved.
A limitation blocks all selected moves, including partially approved plans. This is a material
compatibility reduction; [#49](https://github.com/necoz-oss/type-tune/issues/49) tracks safe recovery.

Issue #51 adds a Vue compiler evidence boundary. `establish-vue-compiler-evidence` can verify a
pinned analysis profile (compiler artifact, default delimiters, no executable Vite/Vue CLI/Nuxt
config) but does **not** prove effective project build semantics. `establish-vue-compiler-integration`
can verify a Type Tune-controlled compiler invocation that compiles inventoried SFC templates with
recorded options. That invocation still does **not** prove that the project's actual build consumes
those compilation results, so effective semantics remain unverified. This is not general Vue, Nuxt,
or Vite support. Ordinary Vite and Nuxt fixtures remain unsupported: their executable configuration
cannot be inspected without running project-controlled code. Verified compiler invocation still does
not prove template dependency completeness. See
[Vue compiler evidence](../design/vue-compiler-evidence-boundary.md).

For supported TypeScript-script components, a narrow inline CSS subset is accepted: simple tag,
class or ID selectors and identifier-valued declarations, with no style attributes except an
optional `scoped`. The structural whitelist rejects functions, escapes, strings, comments, custom
properties, at-rules, imports, external sources and preprocessors. It therefore cannot contain a
Vue CSS `v-bind()` expression. Other CSS remains unresolved, including static CSS outside this
subset. The real vue-tsc tests show that both a template inline type import and a CSS `v-bind()`
type expression can affect typechecking in unchanged components; the scan reports them unresolved.
The real Vue compiler apply test exercises an accepted static style and checks specifier-only edits.

The Vue 3 matrix adds a TypeScript template-only `import()` consumer, confirms vue-tsc typechecks
it, and checks its `unresolvedVueSfc` limitation. It also checks a JavaScript template dependency
and rejected dry-run/apply snapshots. Real compiler integration tests separately verify successful
reviewed partial apply and compiler-failure rollback. The matrix no longer claims the selected Vue 3
move succeeds, and does not run its old post-approval compiler-rollback scenario when that move is
blocked earlier.

The opt-in TypeScript compiler bridge rejects Vue and Nuxt configurations whose graphs require
SFCs, project references or virtual sources. TypeScript program membership cannot establish
template or style coverage. Native Vue limitations, including `unresolvedVueSfc`, continue to
gate supported moves. [Compiler bridge scope](../design/compiler-resolution-bridge.md)

Native checks TypeScript dependencies in the SFC scripts it can analyze for external
implementation targets. Vue template and style coverage still depends on the existing SFC
checks. Nuxt-generated virtual modules and configurations with project references can require
framework-specific evidence. [Native import boundary](../design/project-boundaries.md#native-import-boundary)

## Reproduce

```sh
pnpm build
pnpm test:vue-vite6-positive
TYPE_TUNE_COMPAT_REPORT=/tmp/type-tune-framework-results.json node scripts/framework-compatibility.mjs
node --test scripts/framework-compatibility-outcomes.test.mjs
mise exec rust@stable -- cargo test --test vue_tsc_apply -- --ignored
```

Use Node 22.23.5 and npm 10.9.9. The runner makes fresh temporary copies, performs clean installs,
runs the native baselines, checks exact limitation paths and causes, repeats scans and plans, and
compares file, directory and symlink snapshots around rejected moves. Snapshots exclude
`node_modules`; generated files inside dependencies are outside that comparison. `FAIL` lines for
explicit negative tests and intentional safety rejections are expected; inspect their statuses and
outputs in the JSON report. Individual names (`vue3`, `nuxt3`, `nuxt3-pages`, `nuxt4`, `vue27`,
`nuxt2`) select a subset. The pages-only variant omits the optional fixture `app.vue` before Nuxt
prepare; generated configuration is unchanged.

The manually dispatched **Framework compatibility** workflow runs this matrix and uploads its JSON
report. Regular CI also runs narrower compiler and transaction tests. No existing public application
was tested, and fixture copies do not modify an upstream checkout.
