# Vue project membership investigation

Issue #53 needs three distinct facts before authorizing a Vue type move: which files belong to the
selected project, whether all relevant dependencies in those files are represented, and which SFCs
the production build actually compiled and consumed. Vite build receipts establish the third fact
under the existing trusted adapter contract. They do not establish that an unbundled file is outside
the project or has no type dependencies.

## Existing interfaces

Native discovery resolves the selected tsconfig, discovers its configured source roots, and expands
supported imports. Its Vue analysis is intentionally incomplete for templates and framework virtual
modules. TypeScript's `exclude` controls discovery through `include`; it does not prohibit imported
files from entering the program. See the [TypeScript tsconfig reference](https://www.typescriptlang.org/tsconfig/files.html).
The Compiler Bridge obtains TypeScript program membership and resolution information, but explicitly
rejects Vue configuration, `.vue` sources, and virtual Vue programs. Its host guards, edge
reconciliation, and treatment of generated sources cannot simply be bypassed for Vue.

The pinned `vue-tsc` 3.3.14 uses `@vue/language-core` 3.3.14 and Volar's TypeScript integration to
construct Vue virtual code. Its `--listFilesOnly` output is useful membership information, but it does
not itself provide a complete, validated account of source-level Vue dependency edges or establish
production compiler semantics. Its successful typecheck is not proof that all physical `.vue`
targets exist. In the original fixture, `src/env.d.ts` declares `*.vue` modules: a used import of a
missing `Missing.vue` produces neither a physical SFC in the file list nor a typecheck error. A
membership provider must identify and reconcile such edges rather than treating an absent diagnostic
as evidence that the file is outside the project. Dynamic imports, templates, custom blocks, compiler
options, plugins, and unsupported or unresolved edges need explicit handling as well.

Run the pinned, isolated experiment with:

```sh
node --test scripts/vue-project-membership-investigation.test.mjs
```

The experiment uses a disposable copy of the unchanged Vue 3 fixture and its lockfile. The baseline
file list omits `reproductions/Hidden.vue`; adding a static import from `src/main.ts` adds it to the
list. Replacing that import with a used import of a nonexistent `.vue` file yields a successful file
list and typecheck because the wildcard declaration supplies a module. This is a counterexample to
using a successful file list and typecheck as a complete dependency-edge receipt; it is not a proof
that a purpose-built Vue provider cannot provide stronger evidence.

## Required evidence before narrowing the inventory

A future opt-in provider needs a pinned, supported Vue-aware integration and a versioned contract
covering the selected tsconfig identity, inherited configuration inputs, effective options, physical
SFC membership, and relevant resolved and unresolved dependency edges. It must distinguish physical
SFCs from virtual files and independently reconcile compiler-reported membership and edges with
current project inputs, source digests, and Type Tune's supported analysis. Changed configuration,
added or removed files, unsupported edges, missing evidence, and inconsistent membership must fail
closed. Scan and reviewed plans must bind the membership evidence fingerprint and revalidate it on
apply. An unbundled member must not be assigned a Vite compiler or bundle receipt.

No such provider is established by this investigation. In particular, a programmatic use of
`@vue/language-core` and Volar still needs a reviewed completeness contract, identity mapping,
version pinning, guarded filesystem access, and independent edge reconciliation. The existing
Compiler Bridge is a useful starting point for those guards, but currently rejects the necessary Vue
inputs. A separate opt-in provider could preserve the native TypeScript workflow without imposing
Node on TypeScript-only projects. Neither approach is authorized merely by the experiment above.

The current root-wide inventory therefore stays fail closed. For the original fixture,
`reproductions/Hidden.vue` is outside the configured include patterns and absent from the observed
baseline vue-tsc list and Vite bundle, but Type Tune does not yet have evidence sufficient to exclude
it from the validated inventory. The original fixture remains unsupported; component tags, ordinary
script `data()` bindings, and barrel rewriting are separate limitations.
