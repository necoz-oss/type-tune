# Vue compiler evidence boundary

Status: Issue #51 implemented for a narrowly supported Vue 3 integration. Pinning
`@vue/compiler-dom` alone does **not** prove effective project semantics. Type Tune requires a
Type Tune-authored evidence document that binds the pinned compiler, default delimiters, SFC
inventory, and the absence of executable Vite, Vue CLI, or Nuxt configuration.

## Commands

### Isolated analysis profile

`type-tune verify-vue-compiler --compiler <path>` still verifies one pinned
`@vue/compiler-dom` 3.5.45 `dist/compiler-dom.global.prod.js` artifact by SHA-256
`658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6` and runs the controlled delimiter
probe. Its JSON report always sets `effectiveProjectSemantics: "unverified"`. It does not authorize
scan, plan, or apply.

### Effective project evidence

`type-tune establish-vue-compiler-evidence --project <dir> --compiler <path>`:

1. Verifies the pinned compiler with the same probe as `verify-vue-compiler`.
2. Rejects projects that contain `vite.config.*`, `vue.config.*`, `nuxt.config.*`, `.nuxt`, or
   `.output` at the project root. Type Tune does not execute those files.
3. Inventories every `.vue` file under the project with symlink rejection.
4. Copies the verified artifact to `.type-tune/compiler-dom.global.prod.js`.
5. Writes `.type-tune/vue-compiler-evidence.json` only when status is `verified`.

Scan revalidates that document on every Vue project. Validation ignores any status claim in the
file, recomputes the SFC inventory and configuration digest, and checks the pinned artifact digest.
The behavioral Node probe runs during establishment; later checks treat unchanged bytes as keeping
the probed semantics. A digest is an integrity check, not an authorization mechanism.

## Outcomes

| Status | Meaning |
| --- | --- |
| `verified` | Effective semantics match the supported Type Tune profile for this project. |
| `unsupported` | Authenticated inputs fall outside the contract (wrong artifact, executable framework config, unsupported options). |
| `unverified` | Evidence is missing, malformed, stale, incomplete, or inconsistent. |

Missing evidence on a project that contains Vue SFCs produces an `unresolvedVueSfc` limitation.
TypeScript-only projects never require Vue evidence or Node for native scanning.

## Supported contract

- Vue 3 with the pinned `@vue/compiler-dom` 3.5.45 artifact
- Integration identity `type-tune-vue-verified-profile-v1`
- Default delimiters `{{` `}}`
- No custom compiler transforms
- No SFC preprocessing
- No executable Vite, Vue CLI, or Nuxt configuration at the project root
- Operator attestation via the Type Tune establish command, not a user-authored JSON claim

Ordinary Vite, Vue CLI, and Nuxt apps remain `unsupported` or `unverified` until a future trusted
build integration can observe their effective compiler options without executing project-controlled
code. Absence of a config file is never treated as proof of defaults by itself; the establish
command records a configuration digest that changes when forbidden config appears later.

## Trust assumptions

Trusted: the Type Tune binary, the operating system, and Node.js on PATH during establishment.
Untrusted: project configuration, project plugins, package lifecycle scripts, and any
self-declared evidence JSON. The pinned artifact under `.type-tune/` is Type Tune-controlled after
establishment; replacing its bytes fails digest checks.

## Plan freshness

Native plans may record `vueEvidenceFingerprint` alongside `mode: "native"`. Reviewed apply
revalidates evidence before mutation. If the fingerprint no longer matches, apply rejects with a
plan-regeneration diagnostic and writes nothing. Historical native plans without the field and
compiler-bridge plans keep their previous contracts.

## Analysis pipeline

Verified evidence exposes the supported profile to scan and planning. Existing static-template and
style rules remain. Dynamic template expressions stay `unresolvedVueSfc` until Issue #52. Evidence
does not relax those limitations.

## Reproducible verified example

```sh
# Project must contain .vue files and must not contain vite.config.*, vue.config.*, or nuxt.config.*
node -p "require.resolve('@vue/compiler-dom/dist/compiler-dom.global.prod.js',{paths:[require.resolve('vue/compiler-sfc')]})"
type-tune establish-vue-compiler-evidence --project . --compiler "$COMPILER"
type-tune scan --project tsconfig.json --format json
type-tune plan --project tsconfig.json --out plan.json --markdown plan.md
```

Why a package pin is insufficient: the same SFC text is static under default delimiters and an
expression under custom `[[` `]]` delimiters. A lockfile version cannot prove which options the
project build used. Type Tune therefore requires the establish integration above, or an explicit
unsupported/unverified outcome.
