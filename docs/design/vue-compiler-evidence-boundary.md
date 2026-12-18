# Vue compiler evidence boundary

Status: Issue #51 implements executable evidence paths. Type Tune can verify a pinned compiler
artifact, a controlled analysis profile, and a Type Tune-owned compiler invocation. Effective
project build semantics remain unverified because Type Tune does not observe or control the
project's build entry, and compilation receipts are not consumed by a supported project build.

This document does **not** claim general Vue, Nuxt, or Vite compatibility.

## Distinct claims

| Claim | Meaning | Current status |
| --- | --- | --- |
| Verified compiler artifact | Pinned `@vue/compiler-dom` 3.5.45 bytes pass the controlled probe (SHA-256 `658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6`). | Supported via `verify-vue-compiler` / establish |
| Verified Type Tune analysis profile | Artifact + default delimiters + SFC inventory + absence of executable Vite/Vue CLI/Nuxt config. | Supported as `status: "verified"` on evidence |
| Verified controlled compiler invocation | Type Tune compiled every inventoried SFC template with recorded options through a Type Tune-owned driver, then replayed that invocation against current inputs. | Supported as `controlledCompilerInvocation: "verified"` for `type-tune-vue-controlled-compiler-v1` |
| Verified effective project compiler semantics | Proof that the project's actual build consumes those compilation results. | **Unverified**. A controlled invocation is not build-output consumption. |
| Verified template dependency completeness | Proof that templates introduce no untracked type dependencies. | Out of scope until Issue #52 |

Never infer a later claim from an earlier one. A Type Tune-authored JSON document, a compiler digest,
lockfile version, missing configuration filenames, or replayed compilation receipts are not
independent proof of build behavior.

Verified compiler invocation is also not proof of template dependency completeness. Dynamic
expressions, directives, and other unsupported template syntax remain `unresolvedVueSfc` until
Issue #52 establishes a safe analysis subset.

## Why build-output consumption is not established

A positive effective-semantics claim would require a supported project build path that actually
consumes Type Tune's controlled compilation output. That connection is not available here:

- Observing Vite, Vue CLI, or Nuxt would require executing project-controlled configuration,
  plugins, or build scripts, which this boundary forbids.
- Emitting and replaying receipts proves that Type Tune compiled the inventoried templates. It does
  not prove that any project build used those results.
- Checking `package.json` scripts or lockfile versions would trust project-declared configuration.
- A substring search for compiler package names is a rejection heuristic, not a complete inventory
  of possible compiler invocations.

Until a narrowly scoped build integration can demonstrate consumption of controlled output by a
defined build path, `effectiveProjectSemantics` stays `unverified` and `vueEvidenceFingerprint` is
not recorded.

## Trust boundary

Independently verified:

- Compiler identity, version, and artifact digest
- Type Tune analysis profile inputs
- For the controlled integration: Type Tune-owned driver identity and digest, options actually
  passed to the compiler invocation (`{{` `}}`, `function` mode, TypeScript expression plugin, no
  custom transforms, no preprocessing), and compilation receipts bound to the inventoried SFC
  snapshot
- Revalidation of those inputs before reviewed apply

Not independently verified, and therefore left unverified rather than assumed:

- Which compiler and options the project's actual build invokes
- Whether any project build consumed Type Tune's compilation receipts
- Arbitrary Vue projects, including Vite, Vue CLI, and Nuxt applications
- Custom delimiters, transforms, directives, or SFC preprocessors
- Vue 2 and other unsupported compiler versions
- A project-authored claim that effective semantics are verified

## Authoritative checks and rejection heuristics

Authoritative for their own claims:

- Artifact digest and delimiter probe
- Persisted evidence schema, integration identity, and fingerprint match after recomputation
- Controlled driver digest and replayed compiler invocation
- SFC inventory digests and receipt binding to the same snapshot

Conservative rejection heuristics only:

- Presence of `vite.config.*`, `vue.config.*`, `nuxt.config.*`, `.nuxt`, or `.output`
- Package manifest names such as `vite`, `nuxt`, `@vue/cli-service`, or `@vue/compiler-sfc`
- Substring references to Vue compiler packages in scanned source extensions

These heuristics can reject an unsupported project. They cannot prove that alternative compiler
invocations are absent. Dynamically constructed specifiers, wrapper modules, unscanned extensions,
hidden directories, package aliases, transitive dependencies, and external build entry points remain
outside that search. Type Tune does not treat a clean heuristic result as verified effective
semantics, and it does not try to close this gap by expanding the blacklist.

Type Tune does not execute `vite.config.*`, `vue.config.*`, `nuxt.config.*`, project plugins, or
package lifecycle scripts.

## Commands

### Isolated analysis profile

`type-tune verify-vue-compiler --compiler <path>` verifies one pinned
`@vue/compiler-dom` 3.5.45 `dist/compiler-dom.global.prod.js` artifact and runs the controlled
delimiter probe. Its JSON report always sets `effectiveProjectSemantics: "unverified"`. It does not
authorize scan, plan, or apply.

### Analysis profile evidence

`type-tune establish-vue-compiler-evidence --project <dir> --compiler <path>`:

1. Verifies the pinned compiler with the same probe as `verify-vue-compiler`.
2. Rejects projects that contain `vite.config.*`, `vue.config.*`, `nuxt.config.*`, `.nuxt`, or
   `.output`. Type Tune does not execute those files.
3. Inventories every `.vue` file under the project with symlink rejection.
4. Copies the verified artifact to `.type-tune/compiler-dom.global.prod.js` using safe staging.
5. Writes `.type-tune/vue-compiler-evidence.json` when the analysis profile is `verified`.
6. Sets `controlledCompilerInvocation: "unverified"` and `effectiveProjectSemantics: "unverified"`.

This path remains useful as a diagnostic profile. It does not authorize Vue template completeness
or `vueEvidenceFingerprint`.

### Controlled compiler integration

`type-tune establish-vue-compiler-integration --project <dir> --compiler <path>`:

1. Performs the same artifact and inventory checks as analysis-profile establishment.
2. Applies conservative rejection heuristics for unsupported package dependencies, direct Vue
   compiler-package references, SFC preprocessors, external SFC sources, and custom blocks.
   Inspection errors, unreadable files, and invalid UTF-8 fail closed.
3. Pins the verified compiler and the Type Tune-owned driver under `.type-tune/`.
4. Compiles every inventoried SFC template with the recorded options, binding receipts to the
   inventoried SFC snapshot.
5. Writes evidence with `integration: "type-tune-vue-controlled-compiler-v1"`, invocation options,
   compile receipts, and `controlledCompilerInvocation: "verified"` only when that invocation
   succeeds.
6. Leaves `effectiveProjectSemantics: "unverified"`.

Validation never trusts the stored claim. Scan and apply reload the persisted document, recompute
inventory and configuration inputs, check compiler and driver digests, replay the Type Tune-owned
compiler invocation, and require the receipts and fingerprint to match. A stored
`effectiveProjectSemantics: "verified"` claim is rejected.

### Establishment versus validation

- **Establishment** may probe the supplied compiler artifact, pin copies under `.type-tune/`, invoke
  the controlled compiler, and write the evidence document.
- **Validation** (`validate_vue_compiler_evidence`, used by scan and apply) reads the persisted
  document and recomputes current inputs. It never runs as an implicit establish step and never
  rewrites evidence.

## Outcomes

| Field | Values | Meaning |
| --- | --- | --- |
| `status` | `verified` / `unsupported` / `unverified` | Analysis profile or integration outcome |
| `controlledCompilerInvocation` | `verified` only after a successful controlled compiler invocation and revalidation; otherwise `unverified` | Type Tune compiled inventoried templates with recorded options. This is not effective build semantics. |
| `effectiveProjectSemantics` | Always `unverified` in the current implementation | Never inferred from artifact, profile, JSON, receipts, heuristics, or fail-closed `status` values |

Missing, unsupported, stale, forged, incomplete, profile-only, or invocation-only evidence on a
project that contains Vue SFCs produces an `unresolvedVueSfc` limitation. Even a verified controlled
invocation leaves unsupported templates unresolved. TypeScript-only projects never require Vue
evidence or Node for native scanning.

Schema version is `3`. Older schema documents fail closed and are not migrated into a stronger
claim.

## Filesystem safety for establishment writes

Writes under `.type-tune/` reject destination symlinks (including broken symlinks), refuse to treat
a regular file as the evidence directory, and refuse paths that escape the canonical project root.
Artifacts, the driver, and JSON are staged with `create_new` temporary files and installed with
`rename`. Best-effort single-file atomic replacement is supported; this is **not** a claim of
complete TOCTOU race resistance. If installation fails mid-way, subsequent validation fail-closes
rather than treating partial output as verified evidence.

Inspection failures also fail closed. Unreadable relevant source files, invalid UTF-8, directory
traversal errors, and malformed or structurally unsupported `package.json` inputs cannot be treated
as the absence of unsupported compiler paths.

Platform notes: Unix rename replaces a regular file atomically within a directory. Windows may
remove the destination before rename. Concurrent directory substitution after pre-write checks is
outside the guaranteed boundary.

## Supported contract

- Vue 3 with the pinned `@vue/compiler-dom` 3.5.45 artifact
- Analysis profile identity `type-tune-vue-verified-profile-v1`
- Controlled integration identity `type-tune-vue-controlled-compiler-v1`
- Default delimiters `{{` `}}` passed by the controlled invocation
- No custom compiler transforms
- No SFC preprocessing
- Inline templates only
- No executable Vite, Vue CLI, or Nuxt configuration
- Heuristic rejection of `vite`, `@vitejs/plugin-vue`, `nuxt`, `@vue/cli-service`, `vue-loader`,
  `@vue/compiler-sfc`, or `vue-template-compiler` dependency entries
- Heuristic rejection of project source references to Vue compiler packages

Ordinary Vite, Vue CLI, and Nuxt apps remain unsupported. Dynamic template expressions remain
`unresolvedVueSfc` until Issue #52.

## Evidence lifecycle and invalidation

Evidence is invalidated when any bound input changes: SFC bytes or inventory, compiler artifact,
driver bytes, configuration digest, invocation receipts, schema, or integration identity. Reviewed
apply revalidates evidence and rejects stale fingerprints before source mutation. Missing Vue
evidence is never interpreted as verified. Schema `2` documents that claimed verified effective
semantics are rejected.

## Trust assumptions

Trusted: the Type Tune binary, the operating system, and Node.js on PATH during establishment and
during validation of the controlled integration.
Untrusted: project configuration, project plugins, package lifecycle scripts, user-authored evidence
JSON, and any claim that absence of config files or compiler-reference strings implies default
compiler options or exclusive use of Type Tune's compiler.

## Plan freshness

Native plans record `vueEvidenceFingerprint` only when effective semantics are verified. Because
effective semantics remain unverified, current Vue plans omit that field and stay fail-closed.
Historical native plans without the field and compiler-bridge plans keep their previous contracts.

## Reproducible examples

```sh
# Analysis profile only; effective build semantics stay unverified.
COMPILER=$(node -p "require.resolve('@vue/compiler-dom/dist/compiler-dom.global.prod.js',{paths:[require.resolve('vue/compiler-sfc')]})")
type-tune establish-vue-compiler-evidence --project . --compiler "$COMPILER"
type-tune scan --project tsconfig.json --format json
# Expect unresolvedVueSfc because effective semantics remain unverified.

# Controlled invocation; receipts can be verified, effective build semantics stay unverified.
type-tune establish-vue-compiler-integration --project . --compiler "$COMPILER"
type-tune scan --project tsconfig.json --format json
# Expect controlledCompilerInvocation verified and effectiveProjectSemantics unverified.
# unresolvedVueSfc remains because the project's build consumption is not established.
```

Why a package pin is insufficient: the same SFC text is static under default delimiters and an
expression under custom `[[` `]]` delimiters. A lockfile version cannot prove which options the
project build used. A controlled invocation proves which options Type Tune passed when it compiled
the current SFC templates. It does not prove that the project's build consumed that compilation.
