# Compiler Bridge real-world validation

Phase 2 tested the merge of [PR #55](https://github.com/necoz-oss/type-tune/pull/55) at `487cbbe1bc7f2f1942050f5fce7a45a4720ac6f0` and the package-directory fix on `test/compiler-bridge-real-world`. Native remains the default. The matrix covers four pinned repositories. Three isolated source profiles met the verification criteria. The four upstream configurations remained outside the current contract after the fix.

The workspace test found a Bridge failure before the expected unsupported edge. TypeScript 5.8.3 calls `realpath` on a symlinked package **directory** when determining peer-dependency identity. In the fast-check workspace that directory was `packages/vitest/node_modules/vite`. The bridge sent the directory through its regular-file guard, which rejected it. The fix allows directory metadata probes. Source reads and file aliases still go through their existing checks. A pnpm-shaped regression failed before the fix, then passed with byte-identical Native and Bridge candidate JSON for a declaration-only dependency. Changing the same package entry to an implementation still rejected before reading it and preserved the snapshot.

## Pinned upstream matrix

The npm projects were installed with `npm ci --ignore-scripts --no-audit --no-fund` using their committed lockfiles. The fast-check workspace was installed with `pnpm install --frozen-lockfile --ignore-scripts` using its declared pnpm **10.12.4**. The first pair of scans used the config shown and default scan settings, changing only `--resolution-mode`. All four Native scans returned zero candidates with no diagnostic. All Bridge rejections below returned exit 1 and empty stdout. The independent compiler check used the installed TypeScript executable with `--noEmit`.

| Repository and commit | TypeScript and configuration | Bridge result |
| --- | --- | --- |
| [lossless-json v4.1.1](https://github.com/josdejong/lossless-json/tree/ba1830e277c8148002dc532d9a0a6903948c007e) | `ba1830e277c8148002dc532d9a0a6903948c007e`, 5.8.3. Standalone library, `tsconfig.json`, Bundler, source and co-located tests. | **UNSUPPORTED.** The compiler check passed. The Bridge rejects the unresolved optional `jsdom` edge in Vitest's `optional-types.d.ts`. |
| [TS-Pattern v5.7.1](https://github.com/gvergnaud/ts-pattern/tree/8517f7f3ce8c08ac306931164dac232b10a47c58) | `8517f7f3ce8c08ac306931164dac232b10a47c58`, 5.7.2. Standalone library with re-exports, `tsconfig.json`, Bundler. | **UNSUPPORTED.** The compiler check passed. The Bridge rejects the locked compiler line. With 5.8.3 substituted, it rejects the ambient `fs` edge in `@types/node/child_process.d.ts`. |
| [Remeda v2.23.0](https://github.com/remeda/remeda/tree/7f988aaca479d1be37a83dae31fb02b7bdc939d5) | `7f988aaca479d1be37a83dae31fb02b7bdc939d5`, 5.8.3. npm workspace, `packages/remeda/tsconfig.json`, Preserve/Bundler, barrel exports, `checkJs: true`, Vitest globals. | **UNSUPPORTED.** The compiler check passed. The Bridge rejects unsupported source options. |
| [fast-check v4.2.0](https://github.com/dubzzz/fast-check/tree/ec317dcf0da5a73b44c87dfc1900d837183a4e37) | `ec317dcf0da5a73b44c87dfc1900d837183a4e37`, 5.8.3. pnpm workspace, `packages/vitest/tsconfig.json`, inherited CommonJS with Node10 resolution. | **FAILURE → UNSUPPORTED.** The package-directory probe was fixed. The next edge, `events` from `undici-types/dispatcher.d.ts`, resolves to external dependency JavaScript. The Bridge refuses it before reading it. |

For fast-check, the install alone left workspace build artifacts missing. The two declaration steps below produced the expected workspace package entry points without running package scripts. After that, `tsc --noEmit` passed. Its trace confirmed that `fast-check` resolved to `packages/fast-check/lib/types/fast-check.d.ts` and that the `events` edge reached `events@3.3.0`'s JavaScript entry. The compiler's file list contains the workspace declarations and excludes that JavaScript. The Bridge still refuses that edge under its current contract.

```sh
node node_modules/typescript/bin/tsc -p packages/fast-check/tsconfig.publish.types.json
node node_modules/typescript/bin/tsc -p packages/vitest/tsconfig.publish.types.json
node node_modules/typescript/bin/tsc --noEmit -p packages/vitest/tsconfig.json --traceResolution
```

## Verified source profiles

The following sibling configs were added in disposable checkouts. All used TypeScript 5.8.3 and Bundler resolution. The TS-Pattern checkout substituted the TypeScript 5.8.3 package from Type Tune's pinned `tests/compiler-versions` lockfile. Remeda's added DOM library supplies timers, `structuredClone`, and `crypto` in the isolated compiler profile. Its stock validation still uses the upstream Node/Vitest environment.

| Selected config | Added config content |
| --- | --- |
| lossless-json `tsconfig.phase2-source.json` | `{"extends":"./tsconfig.json","exclude":["**/*.test.ts"],"compilerOptions":{"types":[]}}` |
| TS-Pattern `tsconfig.phase2-source.json` | `{"extends":"./tsconfig.json","compilerOptions":{"types":[]}}` |
| Remeda `packages/remeda/tsconfig.phase2-source.json` | `{"extends":"./tsconfig.source.json","compilerOptions":{"checkJs":false,"types":[],"lib":["ES2022","DOM"]}}` |

```sh
type-tune scan --project "$config" --resolution-mode native --format json --include-existing-types
type-tune scan --project "$config" --resolution-mode compiler-bridge --format json --include-existing-types
node node_modules/typescript/bin/tsc --noEmit --project "$config"
```

All three profiles were **VERIFIED**. Native and Bridge candidate JSON matched byte-for-byte, including IDs, project-relative paths, unique referrer counts, destinations, and strategies. `--include-existing-types` made shared declarations in existing type files eligible. The independent audit built a TypeScript program with its standard host, walked the compiler AST for import and re-export occurrences, and compared the full set of implementation paths and implementation edges with the guarded helper's evidence. It checked the candidate IDs against SHA-256 and resolved each reported referrer through TypeScript's type checker, including aliases. The Rust bridge independently reconciled those compiler targets with the Native resolver used for rewrites. Native scan JSON itself exposes candidates. Both the standard compiler check and guarded semantic validation recorded zero diagnostics for these profiles.

| Profile | Implementation files / edges | All program files / edges | Candidates | Implementation graph SHA-256 |
| --- | ---: | ---: | ---: | --- |
| lossless-json | 10 / 20 | 56 / 83 | 2 | `8b0ad8a8f5d4a3efd592fe606379adfb6d2f13174f66930cb303649df844b537` |
| TS-Pattern | 18 / 50 | 102 / 164 | 3 | `93f6a539c19e4a8c16d4e3d87e6e30006186cacb71be18aeddd2769afc6cf6ad` |
| Remeda | 201 / 506 | 424 / 1,112 | 26 | `dbc62cca17caab9b3a81824db344722803347b800b362961e29fe3cba0b8c1cb` |

The audit hash covers a compact JSON array of sorted project-relative implementation member paths and sorted stringified `[from, kind, specifier, to]` occurrence tuples. It is independent of the plan fingerprint. For example, lossless-json's `GenericObject` (`071bb668558c`) had three checked referrers and `Reviver` (`96a8f59e602c`) had two. Both scans proposed `src/types/src.ts` with relative imports.

## Reviewed application and safety

On a disposable lossless-json copy, `scan` and `plan` found both candidates. The interactive `review` toggled `GenericObject` to apply and left `Reviver` ignored. The reviewed `apply --dry-run` passed and restored the 14,664-entry snapshot. The same plan applied successfully. The snapshot differed at exactly these five files and the new `src/types/` directory.

| Path | Observed change |
| --- | --- |
| `src/types/src.ts` | New file containing exactly `export type GenericObject<T> = Record<string, T>` followed by a newline. SHA-256 `c51eea8accc6868b6766c2dbad80262d4663347df405a0dab78cdc918a399894`. |
| `src/types.ts` | Removed the original declaration and added a type re-export. The package's existing `src/index.ts` barrel continued to expose it. |
| `src/parse.ts`, `src/revive.ts`, `src/stringify.ts` | Redirected only the `GenericObject` imports. The other type imports and runtime imports were preserved. |

TypeScript 5.8.3 returned zero diagnostics before and after the move. The final compiler run did not change the applied snapshot. Each rejection below compared file content SHA-256, directory membership, and symlink targets immediately before and after the command. Git's internal directory was excluded.

| Drift probe | Result | Snapshot entries checked |
| --- | --- | ---: |
| Appended a comment to `src/parse.ts` | Stale compiler resolution graph, exit 1 | 14,664 |
| Changed the installed compiler from 5.8.3 to 5.5.4 | Stale compiler resolution graph, exit 1 | 14,519 |
| Passed `--resolution-mode native` to the reviewed Bridge plan | Resolution mode conflict, exit 2 | 14,664 |
| Changed a local declaration dependency's `types` target from `first.d.ts` to `second.d.ts` | Stale compiler resolution graph, exit 1 | 14,669 |
| Changed only the local dependency's `description` | Stale compiler resolution graph, exit 1 | 14,669 |

The last two probes used the same upstream sources with an added test-only declaration package and one importing file. Independent `tsc --traceResolution` confirmed the target change and confirmed that the metadata-only edit preserved the target. Restoring the package manifest made the reviewed dry-run pass again.

### PR #38

[PR #55](https://github.com/necoz-oss/type-tune/pull/55) supersedes the opt-in Compiler Bridge implementation in [PR #38](https://github.com/necoz-oss/type-tune/pull/38). PR #38 also contains a Native-mode import-boundary guard that rejects some externally resolved implementation sources. A fixture with `files: ["src/main.ts"]` and an import of `../../outside` reproduced the difference. TypeScript listed the external `outside.ts`, PR #38's Native build rejected it, and current Native succeeded with an empty candidate list. Current Bridge rejected the external file before reading it. PR #38 was left open because the Native safety behavior has no equivalent on current main.

## Performance

Release builds on Linux x86-64 with Node 26.15.0. Each profile used the same checkout, compiler, config, and options for all three variants. Measurements used eight interleaved runs per variant after one warm-up, one fresh process per scan, and a warm filesystem cache. GNU `time` measured peak RSS, including the compiler subprocess where applicable. Exit status, diagnostics, and output hashes were consistent within each variant.

Wall time is median (min–max) in milliseconds. Peak RSS is median in MiB. The upstream rows measure time to rejection when using Bridge.

| Profile | Native ms | Bridge before ms | Bridge after ms | Peak RSS Native / before / after MiB |
| --- | ---: | ---: | ---: | ---: |
| lossless-json source | 16.0 (15.3–17.8) | 419.6 (405.7–442.4) | 420.5 (399.7–453.5) | 8.0 / 203.5 / 204.1 |
| TS-Pattern source | 49.0 (47.5–58.9) | 485.7 (470.1–551.9) | 500.2 (459.2–708.8) | 8.7 / 216.4 / 218.2 |
| Remeda source | 138.7 (137.4–161.4) | 654.0 (629.7–697.1) | 658.7 (635.2–699.6) | 9.9 / 226.8 / 226.4 |
| lossless-json upstream | 37.9 (37.2–49.3) | 744.2 (694.9–762.8) | 741.8 (703.8–803.9) | 8.3 / 278.6 / 278.9 |
| TS-Pattern upstream | 47.4 (46.8–48.5) | 137.9 (130.7–150.5) | 135.2 (130.3–156.0) | 8.7 / 99.3 / 99.4 |
| Remeda upstream | 645.6 (635.2–669.3) | 153.1 (152.3–157.7) | 152.4 (147.3–162.6) | 11.7 / 103.4 / 103.3 |
| fast-check workspace | 18.0 (17.6–18.8) | 166.0 (159.0–178.6) | 235.2 (214.4–252.0) | 8.1 / 104.0 / 125.1 |

Successful Bridge phase medians before → after, in milliseconds except Node RSS.

| Profile | Node startup | TS load | Config | Program and diagnostics | Graph collection | Rust reconciliation | Node RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| lossless-json source | 17.0 → 18.0 | 104.0 → 105.0 | 8.0 → 8.0 | 244.0 → 241.5 | 2.0 → 2.0 | 7.0 → 7.0 | 198.3 → 198.9 |
| TS-Pattern source | 17.0 → 17.5 | 104.0 → 107.0 | 8.0 → 8.0 | 292.0 → 296.5 | 3.5 → 4.0 | 24.0 → 24.5 | 216.0 → 217.8 |
| Remeda source | 17.0 → 17.5 | 105.0 → 106.5 | 12.0 → 11.5 | 389.5 → 392.5 | 10.0 → 10.0 | 74.5 → 74.5 | 226.0 → 225.7 |

Rejected runs never reach Rust graph reconciliation. A separate set of eight direct Node-helper runs with phase logging measured partial work through the rejection. The table shows medians in milliseconds before → after. A dash means the phase was unentered. The program and graph figures can include only part of the phase.

| Upstream profile | Node startup | TS load | Config | Program and diagnostics | Graph collection |
| --- | ---: | ---: | ---: | ---: | ---: |
| lossless-json | 19 → 19 | 114 → 125.5 | 8 → 8 | 641.5 → 695 | 5 → 1 |
| TS-Pattern | 18 → 20.5 | 115.5 → 133 | — | — | — |
| Remeda | 20 → 19 | 131 → 118 | 13.5 → 13.5 | — | — |
| fast-check | 22.5 → 18.5 | 141 → 113 | 8 → 8 | 12 → 78 | — |

The fast-check rejection moved deeper into program construction after the directory probe succeeded. That timing measures two different failure points. The successful profiles' distributions overlap. This was a correctness fix.

Program construction and diagnostics was the largest Bridge phase in every successful profile. A separate standard compiler run with `--listFilesOnly --extendedDiagnostics` attributed 110 of 140 ms of program time to parsing in lossless-json, and 180 of 240 ms in Remeda. Binding took another 50 and 80 ms respectively. The compiler processed roughly 39,500 and 40,300 lines of standard library declarations for those profiles. Loading TypeScript is the second-largest phase. Remeda's Rust reconciliation is visible at about 75 ms. No latency optimization was warranted by this patch.

[PR #55's historical benchmark](https://github.com/necoz-oss/type-tune/blob/8a3f33f1385283a0f66ffb9ef32ac7230665a53b/docs/design/compiler-resolution-bridge.md#measured-scan-cost) measured Bridge medians of 450.9 and 501.1 ms and Native medians of 5.6 and 52.2 ms on five- and 201-source synthetic fixtures. It used a debug binary, TypeScript 6.0.3, shorter inputs, and a different dependency graph. Both experiments identify program construction as the largest phase. Their wall times do not establish an improvement or regression.

## Verification and next milestone

The local checks passed on Linux.

- `pnpm check` passed format, Clippy, workspace tests, release build, and movement fixtures.
- `mise exec rust@stable -- cargo test --test compiler_resolution_bridge -- --ignored` passed 12 tests, including the new pnpm-style peer directory regression and the guarded source read test. The new symlink fixture runs on Unix.
- `mise exec rust@stable -- cargo test --test compiler_versions -- --ignored` passed four tests.
- `mise exec rust@stable -- cargo test --test vue_tsc_apply -- --ignored` passed 13 tests.
- `node --test scripts/framework-compatibility-outcomes.test.mjs` and `pnpm docs:check` passed. Astro reported zero diagnostics.

Track final Linux and Windows CI on the draft pull request for this branch. The next milestone is compiler-backed evidence for optional declaration imports and ambient modules, including drift when an optional package is installed after plan creation. [Issue #56](https://github.com/necoz-oss/type-tune/issues/56)

Keep the current project boundary and rejection rules during that work. Re-run the upstream configurations before expanding the published contract. Profile program construction on a representative passing workspace before investing in caching. Program reuse would need to preserve the same source, config, and dependency freshness checks at apply time.
