# Project boundaries

## Current responsibilities

The canonical selected tsconfig identifies the configuration. The loader retains the declaring
directory for inherited `files`, `include`, `exclude`, `baseUrl`, `paths`, and `rootDirs` before
converting them to root-relative values. The current `project_root` is the common ancestor of the
selected configuration directory and the directories declaring the effective `files` and `include`
settings. A relative base can therefore widen it; a package base can also do so if it supplies one
of those effective settings. Other inherited directories do not themselves determine this root.
Configured source roots and files outside the inferred root are rejected. An import or alias
target cannot expand it. The inferred root comes from config inheritance.

That same root is also the source-discovery start, base for POSIX candidate and referrer paths and
IDs, limit for package scopes, destination and plan validation, transaction root, compiler lookup
starting point and compiler working directory. The selected tsconfig path is passed separately to
the compiler. A root change can consequently alter package resolution and compiler selection as
well as the meaning of persisted paths. `projectPath` identifies the selected config. Apply
reloads it and rescans using the mode recorded in the plan. Legacy plans without a mode use Native.

## Native import boundary

Native checks statically spelled imports, side-effect imports, re-exports, and literal
`import()` types in analyzed sources. The filesystem probes cover relative paths, configured
`paths`, `baseUrl` and `rootDirs` targets, source extension substitutions such as `.js` to
`.ts`, `moduleSuffixes`, and supported directory indexes. Path mapping and `rootDirs`
alternatives are tried in TypeScript order; the first successfully resolved candidate is
authoritative for the supported subset. Before any candidate or plan is returned, a detected
implementation outside the canonical project root causes an error with the importer, specifier,
and target. Implementation probes use filesystem metadata. A source symlink, a broken relevant
link, or implementation code found under an unselected `node_modules` directory also stops the
scan. A detected import of an in-root generated implementation requires `--include-generated`.

When `allowJs` is enabled, existing `.js` / `.jsx` / `.mjs` / `.cjs` targets outside
`node_modules` are treated as implementation members and must satisfy the same project-boundary
and analysis-set checks. JavaScript under a `node_modules` segment becomes a program member only
when `maxNodeModuleJsDepth` is greater than zero; otherwise it may remain opaque even with
`allowJs`. Without `allowJs`, those files may remain opaque for application importers after a
successful resolution hit.

JSON module targets follow TypeScript membership evidence: `resolveJsonModule: true` always
authorizes them; `resolveJsonModule: false` leaves them opaque; when the option is omitted,
bundler / Node16+ / default-for-`module: esnext` still treat resolved `.json` as members while
classic/`node10` do not. Authorized JSON is never safely opaque: external JSON is rejected at the
boundary, and in-project JSON requires compiler evidence. Package `main`, `exports`, and exact
subpath entries that resolve to JavaScript or JSON use this same policy as direct imports.

Native can read reachable `.d.ts`, `.d.mts`, and `.d.cts` dependencies outside the root when
both the requested and canonical paths identify declarations. These dependencies supply types
and stay out of the candidate graph. Native follows their literal dependency edges with the same
source probes. Declaration traversal is bounded by deterministic limits on reachable declaration
count, per-file bytes, and total bytes; a limit violation fails closed with no candidate graph.
An edge that reaches an external implementation, or whose target cannot be verified, stops the
scan. Package JSON is inspected separately as metadata and cannot authorize an implementation
read.

Package probes inspect concrete files, simple `types`/`typings` and entry metadata, and the
literal targets of exact package exports and exact `typesVersions` declaration redirects. They
inspect alternatives conservatively without selecting a compiler condition or version range.
Unsupported mappings such as wildcard or array exports and wildcard `typesVersions` can
therefore reject otherwise compiler-valid projects. A reachable declaration with a `path` or
`types` reference directive also requires compiler evidence. Recognized dependency-free
`lib` and `no-default-lib` directives are allowed. Native can still leave ordinary unresolved
application imports opaque, including ambient or asset imports whose file target is unknown.
Its coverage excludes implicit declarations from `types` or `typeRoots`, compiler-dependent
resolution, and framework-generated virtual modules.
[Issue #58 tracks the remaining package and declaration cases](https://github.com/necoz-oss/type-tune/issues/58).

Use the opt-in Compiler Bridge when a TypeScript-only project needs compiler membership and
per-occurrence resolution evidence. The command keeps its configured resolver and rejects unsafe
targets in either mode. Diagnostics quote the selected `--project` path when recommending the
bridge.

```sh
type-tune scan --project tsconfig.json --resolution-mode compiler-bridge
```

## Compiler bridge boundary

The compiler bridge bounds implementation sources to the canonical directory of the selected
configuration. It rejects a configuration that would widen the Rust root above that directory.
It verifies the compiler's implementation inventory and edges against Rust discovery and rewrite
capabilities. A package, declaration, symlink, or compiler resolution result cannot authorize an
implementation source. External declaration and JSON metadata reads are allowed under the guarded
host. Apply verifies the current boundary and graph in the mode recorded in the reviewed plan.
See [compiler resolution and source-read limits](compiler-resolution-bridge.md) and
[the plan format](plan-format.md).

## Historical evidence

In a disposable project containing `.generated/tsconfig.app.json` with
`{"include":["../src/**/*.ts"]}` and `src/model.ts`, `src/first.ts`, `src/second.ts`,
`tsc --noEmit -p .generated/tsconfig.app.json --listFilesOnly` exited 0 and listed all three
sources. `type-tune scan --project .generated/tsconfig.app.json --format json --min-referrers 1`
exited 1: `tsconfig path "../src/**/*.ts" resolves outside native project root .../.generated.`
The equivalent root config scanned successfully, returning `src/model.ts#Shared#interface` with
two referrers. Neither config contained references.

There are two independent completeness and authorization problems which a root flag alone cannot
fix:

1. Previously, source discovery followed directory symlinks without checking that their canonical targets remain
   inside the root. A fixture with `workspace/linked` pointing to an external directory and
   `include: ["linked/**/*.ts"]` produced a successful scan with the external declaration as
   `linked/model.ts`. This demonstrates an external **read and candidate**, not an external write;
   write-path checks and transactions have separate protections. Discovery now rejects relevant
   directory and source-file symlinks before enumeration or source reads. Internal aliases are
   rejected as ambiguous; broken relevant links are errors. Excluded and unrelated links are skipped.
   Paths remain logical, project-relative identities; canonical paths are used to diagnose and check
   containment. Dependency metadata and compiler reads have their existing separate behavior.
2. Native previously expanded imports only against the discovered in-root files. In the
   regression fixture, `src/main.ts` imports `../../outside`. TypeScript 6.0.3
   `--listFilesOnly` included `outside.ts` and `src/main.ts`, while Native exited 0 with an
   empty candidate list. The probe now rejects that edge and imports through otherwise
   unselected directory symlinks. The compiler output establishes membership for the fixture's
   configuration. Other TypeScript resolver modes need their own evidence.

The native nuxt.com checkout at `71a7374d88f3747658eebb7e2384fc593aa706cc` also reproduced the
original generated-config rejection: scanning its unmodified `.nuxt/tsconfig.app.json` exited 1
on `../node_modules`. Scanning its root exited 1 with the existing four-reference diagnostic.
This does not establish generated-config compatibility. Historical preparation and typecheck
evidence is in [the compatibility report](https://github.com/necoz-oss/type-tune/blob/e6a2290/docs/vue-nuxt-compatibility.md).
The historical Vue RealWorld result used `tsconfig.json` at
`741c215ef0f674f90fcb03c5493a1b3a3a7f1b03`, which declares two references; its earlier success did
not establish complete single-config coverage and the current guard rejects that root.

## Proposed contract and remaining design work

Prefer an optional `--workspace-root` and corresponding core API argument, canonicalized from the
caller-supplied path. Reject a missing or non-directory root and a selected configuration outside
it. The boundary is an authorization limit and path representation base, not an include glob;
each configuration option still resolves against its declaring config directory. Keep compiler
lookup and working directory tied to the prior config-derived context unless explicitly redesigned.
Do not infer wider authority from configured paths, discovered sources, Git roots or package roots.
The legacy inferred default needs an explicit compatibility/security decision, because relative or
package inheritance can currently expand it.

The Native boundary probe covers a subset of import resolution. Remaining declaration roots,
package mappings, and resolver modes need independent fixtures before their coverage can be
claimed.

Plan/apply support additionally needs a versioned or otherwise unambiguous boundary identity,
explicit matching caller authority on apply, early mismatch rejection, and consistent rescan,
source, destination, barrel and transaction checks. Old plans must retain their existing semantics
or fail with a migration diagnostic; no value read from a plan may expand authority. Scan-only
support remains a possible intermediate step once the discovery requirements above are met.
Canonical checks do not defend against arbitrary concurrent filesystem replacement, and compiler
artifact isolation does not sandbox arbitrary compiler or plugin behavior.
