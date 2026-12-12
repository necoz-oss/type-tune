# Project boundary investigation

Native source discovery rejects selected symlinks. The opt-in compiler bridge applies a stricter
implementation boundary and verifies the selected TypeScript graph before scanning or writing.
The historical evidence below predates the bridge and describes Native behavior.

## Current responsibilities

The canonical selected tsconfig identifies the configuration. The loader retains the declaring
directory for inherited `files`, `include`, `exclude`, `baseUrl`, `paths`, and `rootDirs` before
converting them to root-relative values. The current `project_root` is the common ancestor of the
selected configuration directory and the directories declaring the effective `files` and `include`
settings. A relative base can therefore widen it; a package base can also do so if it supplies one
of those effective settings. Other inherited directories do not themselves determine this root.
Configured paths outside the inferred root are rejected, rather than expanding it based on their
contents. This default is compatibility behavior, not independent caller authorization.

That same root is also the source-discovery start, base for POSIX candidate and referrer paths and
IDs, limit for package scopes, destination and plan validation, transaction root, compiler lookup
starting point and compiler working directory. The selected tsconfig path is passed separately to
the compiler. A root change can consequently alter package resolution and compiler selection as
well as the meaning of persisted paths. `projectPath` in a v1 plan does not encode a workspace
boundary; apply reloads it and rescans, so a plan-supplied boundary must not become write authority.

## Compiler bridge boundary

The compiler bridge bounds implementation sources to the canonical directory of the selected
configuration. It rejects a configuration that would widen the Rust root above that directory.
It verifies the compiler's implementation inventory and edges against Rust discovery and rewrite
capabilities. A package, declaration, symlink, or compiler resolution result cannot authorize an
implementation source. External declaration and JSON metadata reads are allowed under the guarded
host. Apply verifies the current boundary and graph in the mode recorded in the reviewed plan.
See [compiler resolution and source-read limits](compiler-resolution-bridge.md) and
[the plan format](plan-format.md).

## Evidence and blocker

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
2. Import expansion resolves only against the already discovered in-root universe. In a fixture
   where `src/main.ts` imports `../../external/model`, TypeScript listed the external source and
   exited 0; type-tune exited 0 with zero candidates and no boundary diagnostic. A correct boundary
   contract must distinguish such project sources from legitimate external dependency metadata and
   declarations rather than silently losing program members. The same limitation remains when
   `files` selects only `src/main.ts` and its import resolves through an otherwise unselected
   `src/linked` symlink to an external source: discovery does not traverse that link, but the scan
   still exits successfully with no candidates while TypeScript lists the linked source. This
   incomplete-analysis case still applies in Native mode. The compiler bridge rejects it.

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

Native discovery would need a fail-closed way to identify
out-of-bound project imports without prohibiting normal package/config dependency reads. This needs a bounded resolution
policy and tests against TypeScript, including symlinks, declaration inputs and package managers;
the current in-root-only resolver cannot establish completeness by itself. Reject unsupported cases
rather than treating missing resolution as proof that no external source exists. Preserve the
non-empty references guard.

Plan/apply support additionally needs a versioned or otherwise unambiguous boundary identity,
explicit matching caller authority on apply, early mismatch rejection, and consistent rescan,
source, destination, barrel and transaction checks. Old plans must retain their existing semantics
or fail with a migration diagnostic; no value read from a plan may expand authority. Scan-only
support remains a possible intermediate step once the discovery requirements above are met.
Canonical checks do not defend against arbitrary concurrent filesystem replacement, and compiler
artifact isolation does not sandbox arbitrary compiler or plugin behavior.
