# Vue compiler evidence boundary

Status: Issue #51 implements two executable paths. Type Tune can verify a pinned compiler artifact
and a controlled analysis profile. Effective project compiler semantics are verified only when the
Type Tune-controlled compiler integration actually compiles the project's inventoried Vue SFC
templates. Profile verification alone still does not authorize those semantics.

This document does **not** claim general Vue, Nuxt, or Vite compatibility.

## Three distinct claims

| Claim | Meaning | Current status |
| --- | --- | --- |
| Verified compiler artifact | Pinned `@vue/compiler-dom` 3.5.45 bytes pass the controlled probe (SHA-256 `658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6`). | Supported via `verify-vue-compiler` / establish |
| Verified Type Tune analysis profile | Artifact + default delimiters + SFC inventory + absence of executable Vite/Vue CLI/Nuxt config. | Supported as `status: "verified"` on evidence |
| Verified effective project compiler semantics | Type Tune compiled every inventoried SFC template with recorded options through the controlled compiler integration, and later revalidated that invocation against current inputs. | Supported only for `type-tune-vue-controlled-compiler-v1` |

Never infer the third from the first two. A Type Tune-authored JSON document, a compiler digest,
lockfile version, or missing configuration filenames are not independent proof of build behavior.

Verified compiler semantics are also not proof of template dependency completeness. Dynamic
expressions, directives, and other unsupported template syntax remain `unresolvedVueSfc` until
Issue #52 establishes a safe analysis subset.

## Trust boundary

Independently verified for the controlled integration:

- Compiler identity, version, and artifact digest
- Type Tune-owned driver identity and digest
- Options actually passed to the compiler invocation (`{{` `}}`, `function` mode, TypeScript
  expression plugin, no custom transforms, no preprocessing)
- Compilation receipts bound to each inventoried SFC path and current template bytes
- Absence of known alternative compiler paths that Type Tune refuses to execute
- Revalidation of those inputs before reviewed apply

Not independently verified, and therefore rejected rather than assumed:

- Arbitrary Vue projects that do not use this integration
- Vite, Vue CLI, and Nuxt applications, including their executable configuration
- Custom delimiters, transforms, directives, or SFC preprocessors
- Vue 2 and other unsupported compiler versions
- A project-authored claim that effective semantics are verified

Remaining assumption: covered Vue SFCs are compiled only through the Type Tune-controlled compiler
integration. Type Tune rejects known alternative compiler paths (executable framework config,
unsupported package dependencies, direct compiler-package references, preprocessors). It cannot
observe an unrecorded ad-hoc compiler call. That assumption is part of the supported contract; it
is not a user flag.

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
6. Sets `effectiveProjectSemantics: "unverified"`.

This path remains useful as a diagnostic profile. It does not authorize Vue template completeness
or `vueEvidenceFingerprint`.

### Controlled compiler integration

`type-tune establish-vue-compiler-integration --project <dir> --compiler <path>`:

1. Performs the same artifact and inventory checks as analysis-profile establishment.
2. Rejects unsupported package dependencies, direct Vue compiler-package references, SFC
   preprocessors, external SFC sources, and custom blocks.
3. Pins the verified compiler and the Type Tune-owned driver under `.type-tune/`.
4. Compiles every inventoried SFC template with the recorded options.
5. Writes evidence with `integration: "type-tune-vue-controlled-compiler-v1"`, invocation options,
   compile receipts, and `effectiveProjectSemantics: "verified"` only when that invocation succeeds.

Validation never trusts the stored claim. Scan and apply reload the persisted document, recompute
inventory and configuration inputs, check compiler and driver digests, replay the Type Tune-owned
compiler invocation, and require the receipts and fingerprint to match.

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
| `effectiveProjectSemantics` | `verified` only after a successful controlled compiler invocation and revalidation; otherwise `unverified` | Effective compiler semantics for the supported integration; never inferred from artifact, profile, JSON, or fail-closed `status` values |

Missing, unsupported, stale, forged, incomplete, or profile-only evidence on a project that contains
Vue SFCs produces an `unresolvedVueSfc` limitation. Even verified effective semantics leave
unsupported templates unresolved. TypeScript-only projects never require Vue evidence or Node for
native scanning.

## Filesystem safety for establishment writes

Writes under `.type-tune/` reject destination symlinks (including broken symlinks), refuse to treat
a regular file as the evidence directory, and refuse paths that escape the canonical project root.
Artifacts, the driver, and JSON are staged with `create_new` temporary files and installed with
`rename`. Best-effort single-file atomic replacement is supported; this is **not** a claim of
complete TOCTOU race resistance. If installation fails mid-way, subsequent validation fail-closes
rather than treating partial output as verified evidence.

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
- No `vite`, `@vitejs/plugin-vue`, `nuxt`, `@vue/cli-service`, `vue-loader`, `@vue/compiler-sfc`,
  or `vue-template-compiler` dependency entries
- No project source references to Vue compiler packages

Ordinary Vite, Vue CLI, and Nuxt apps remain unsupported. Dynamic template expressions remain
`unresolvedVueSfc` until Issue #52.

## Evidence lifecycle and invalidation

Evidence is invalidated when any bound input changes: SFC bytes or inventory, compiler artifact,
driver bytes, configuration digest, invocation receipts, schema, or integration identity. Reviewed
apply revalidates evidence and rejects stale fingerprints before source mutation. Missing Vue
evidence is never interpreted as verified.

## Trust assumptions

Trusted: the Type Tune binary, the operating system, and Node.js on PATH during establishment and
during validation of the controlled integration.
Untrusted: project configuration, project plugins, package lifecycle scripts, user-authored evidence
JSON, and any claim that absence of config files implies default compiler options.

## Plan freshness

Native plans record `vueEvidenceFingerprint` only when effective semantics are verified. Reviewed
apply revalidates evidence before mutation. Historical native plans without the field and
compiler-bridge plans keep their previous contracts.

## Reproducible examples

```sh
# Analysis profile only; effective build semantics stay unverified.
COMPILER=$(node -p "require.resolve('@vue/compiler-dom/dist/compiler-dom.global.prod.js',{paths:[require.resolve('vue/compiler-sfc')]})")
type-tune establish-vue-compiler-evidence --project . --compiler "$COMPILER"
type-tune scan --project tsconfig.json --format json
# Expect unresolvedVueSfc because effective semantics remain unverified.

# Controlled integration; effective compiler semantics can be verified.
type-tune establish-vue-compiler-integration --project . --compiler "$COMPILER"
type-tune scan --project tsconfig.json --format json
# Expect effectiveProjectSemantics verified for this integration. Unsupported templates still
# produce unresolvedVueSfc; verified compiler semantics are not template completeness.
```

Why a package pin is insufficient: the same SFC text is static under default delimiters and an
expression under custom `[[` `]]` delimiters. A lockfile version cannot prove which options the
project build used. The controlled integration proves which options Type Tune passed when it
compiled the current SFC templates.
