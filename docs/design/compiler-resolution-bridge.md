# Compiler resolution bridge

Use `--resolution-mode compiler-bridge` on `scan`, `plan`, or `extract` to require compiler evidence for a TypeScript-only project. `apply` inherits the resolver from the plan. An explicit `--resolution-mode` on apply must match it. Native Rust resolution is the default. The native binary's scan and plan work without Node or TypeScript. Bridge runs start Node and load the project's TypeScript, which adds latency and memory use on every scan.

```sh
type-tune scan --project tsconfig.json --resolution-mode compiler-bridge
type-tune plan --project tsconfig.json --resolution-mode compiler-bridge
type-tune apply --plan .type-tune/plan.json --markdown .type-tune/plan.md --dry-run
```

Install TypeScript under the project's `node_modules` or an ancestor's `node_modules` and put Node on `PATH`. `TYPE_TUNE_NODE` can point to its executable. Missing dependencies, unsupported configurations, malformed responses, and incomplete evidence stop the command with an error. Bridge mode never falls back to native resolution.

Native checks the boundary for concrete implementation targets it can discover and follows
supported declaration dependencies. Select Compiler Bridge when a TypeScript-only project
requires evidence for conditional package selection or other compiler-specific resolution.
A Native scan does not establish TypeScript program equivalence. Both modes reject unauthorized
implementations, including those reached through a declaration dependency.
[Native coverage and limits](project-boundaries.md#native-import-boundary)

## Source and process boundaries

The canonical directory of the selected JSON config bounds implementation sources. If Rust config inheritance would widen that boundary, the bridge refuses the project. Rust authorizes regular, UTF-8 `.ts` and `.tsx` implementation sources with canonical identities inside that directory. Source symlinks, implementation files under dependency directories such as `node_modules`, and virtual identities are refused. Generated implementations are excluded as configured roots by default. An import that reaches one requires `--include-generated`.

The compiler's config and program hosts check the logical and canonical file identity before opening source contents. This check also applies to code reached through aliases, package exports, `typesVersions`, triple-slash paths, type imports, and declaration re-exports. Package and configuration JSON, directory listings and existence probes, compiler libraries, and dependency declarations may be accessed outside the implementation boundary. A declaration or metadata alias must still resolve to a file of that kind. The bridge does not treat package placement or a compiler path as authority to read implementation contents.

The selected Node executable and TypeScript package are trusted code. The built-in bridge installs a guarded host, clears `NODE_OPTIONS` and `NODE_PATH` for the child, and never invokes emit, package scripts, plugins, or a framework build. The host constrains reads made through the compiler APIs it uses. An instrumented regression tests the low-level reader for a declaration-mediated external implementation. A trusted runtime can access the filesystem directly. The guard checks path identity, and its guarantees assume no concurrent replacement, hard-link manipulation, or hostile filesystem. Directory metadata may reveal source names before contents are authorized.

## Complete evidence

The compiler uses its actual program and cached per-occurrence resolutions, including the import or require condition selected for that occurrence. The helper verifies root membership, loaded source identity, resolved edge endpoints, and diagnostics for configuration and syntax. It inventories imports, re-exports, import types, augmentations, and triple-slash references. A successful `createProgram()` alone does not establish evidence.

Rust independently checks canonical implementation paths and content digests. It compares compiler membership with its configured inputs and reconciles each represented import occurrence and target with the same resolver used for referrers and rewrites. Rust owns candidate IDs, parsing, referrer strategies, rewrite planning, and transactions. Declaration-only chains are supported. A declaration chain reaching an implementation is rejected when its referrer cannot be represented, even if the implementation is inside the project. Likewise, an unresolved specifier, unsupported edge into an implementation, compiler-only or Rust-only target, runtime import, project reference, or framework virtual source rejects the graph. The supported scope is the selected configuration and the source graph this pipeline can represent. Whole-workspace, runtime, bundler plugin, framework, and ambient-only module equivalence are outside that scope.

Bridge mode uses the verified implementation snapshot for rewrite planning. Apply independently rechecks plan metadata, paths, source freshness and graph freshness before staging writes. Apply and extract validate the resulting TypeScript project through the same guarded compiler, including semantic diagnostics and graph reconciliation. A validation failure restores the transaction. Dry-run uses the same validation and restores the staged files.

## Protocol

Rust embeds a small Node helper and runs it once per graph, with requests and responses versioned as `type-tune.compiler-resolution.v2`. A bounded response either contains the compiler version, effective module-resolution mode, source membership and identities, occurrence edges, metadata and source digests, and timings, or carries a rejection message. Rust verifies the version, graph shape, endpoint membership, and per-source edge counts. The limits are 120 seconds, 8 MiB per output stream, 20,000 program sources, and 100,000 edges. Limit failures reject the graph. Rust sorts the evidence before computing a graph digest. Project identities are represented relative to the project when hashing. External evidence keeps its absolute identity, so moving a checkout with external dependencies can require a new plan.

## Tested compiler versions

The integration suite exercises identical multiple-referrer scans on the pinned patch versions below. Native and bridge candidate JSON must agree in the supported cases. Accepted compiler versions still have to provide complete evidence for the selected project.

| TypeScript tested | Module resolution exercised |
| --- | --- |
| 4.9.5 | Classic, Node (`node`), Node16, NodeNext |
| 5.5.4 | Classic, Node10, Node16, NodeNext, Bundler |
| 5.8.3 | Classic, Node10, Node16, NodeNext, Bundler |
| 6.0.3 | Classic, Node10, Node16, NodeNext, Bundler |

TypeScript 4.9 rejects Bundler. The 6.0.3 matrix allows deprecated compiler options with `ignoreDeprecations: "6.0"`. Bridge mode respects the selected compiler's option diagnostics. The bridge accepts patch releases in these four minor lines and rejects other compiler versions. Vue and Nuxt are excluded from this contract. The native SFC analysis and its existing fail-closed behavior are covered in [Vue and Nuxt compatibility](../compatibility/vue-nuxt.md).

## Measured scan cost

The bridge remains opt-in. The table shows minimum / median / maximum across 12 interleaved
warm runs per mode on Linux x86-64, Node 26.15.0, TypeScript 6.0.3, and a Rust debug build.
The five-file fixture reproduces the benchmark in PR #38. The 201-file fixture repeats the same
referrer pattern at a larger size. Both fixtures use `{"include":["src"]}`, one interface, and
type-only imports. Native and bridge candidate JSON matched on every run. Each scan starts a new
CLI process and each bridge run starts a new Node process. Peak RSS uses GNU `time`, with Node's
own peak RSS recorded separately. This was a warm filesystem-cache test.

| Scan and resource | 5 files, 4 referrers | 201 files, 200 referrers |
| --- | ---: | ---: |
| Native total, ms | 5.2 / 5.6 / 6.9 | 49.5 / 52.2 / 53.8 |
| Bridge total, ms | 440.1 / 450.9 / 461.4 | 492.4 / 501.1 / 514.0 |
| Native peak RSS, MiB | 14.4 / 14.6 / 14.8 | 15.6 / 15.8 / 16.1 |
| Bridge peak RSS, MiB | 218.6 / 222.4 / 223.9 | 218.7 / 221.2 / 224.0 |
| Node peak RSS, MiB | 218.4 / 222.2 / 223.8 | 218.1 / 220.8 / 223.4 |

| Bridge phase, ms | 5 files | 201 files |
| --- | ---: | ---: |
| Node startup and helper imports | 16 / 17 / 18 | 15 / 16 / 19 |
| TypeScript package load | 101 / 106 / 111 | 96 / 101 / 106 |
| Compiler config parsing | 5 / 5 / 8 | 7 / 7 / 9 |
| Program construction and graph diagnostics | 270 / 277 / 292 | 287 / 294 / 304 |
| Compiler graph collection | 1 / 1 / 2 | 2 / 2 / 3 |
| Rust config and inventory preparation | <1 / <1 / <1 | 2 / 2 / 2 |
| Rust graph reconciliation | 7 / 7 / 7 | 30 / 31 / 33 |
| Node subprocess wall time, including phases above | 428 / 439 / 449 | 444 / 453 / 466 |

Set `TYPE_TUNE_BRIDGE_TIMINGS=1` to print the phase and RSS measurements on stderr.
Apply and extract additionally run a guarded validation after staging the rewrite. The table
measures scan only.
