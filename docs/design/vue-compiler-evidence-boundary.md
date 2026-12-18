# Vue compiler evidence boundary

Status: Issue #51 **partially** implemented. Type Tune can verify a pinned compiler artifact and a
controlled analysis profile. It does **not** yet independently establish effective project build
semantics. Keep Issue #51 open until a trusted build integration can prove which compiler and
options the project's real build uses.

## Three distinct claims

| Claim | Meaning | Current status |
| --- | --- | --- |
| Verified compiler artifact | Pinned `@vue/compiler-dom` 3.5.45 bytes pass the controlled probe (SHA-256 `658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6`). | Supported via `verify-vue-compiler` / establish |
| Verified Type Tune analysis profile | Artifact + default delimiters + SFC inventory + absence of executable Vite/Vue CLI/Nuxt config at the project root. | Supported as `status: "verified"` on evidence |
| Verified effective project compiler semantics | Proof of which compiler and options the project's actual build entry invokes. | **Always `unverified`** in this milestone |

Never infer the third from the first two. A Type Tune-authored JSON document, a compiler digest, and
missing configuration filenames are not independent proof of build behavior. A project may compile
templates through a direct `@vue/compiler-dom` call with custom delimiters and no `vite.config.*`.

## Missing trust anchor

> Type Tune does not control or observe the project's build entry point; a pinned compiler artifact,
> Type Tune-authored evidence JSON, and the absence of `vite.config.*` / `vue.config.*` /
> `nuxt.config.*` do not prove which compiler or options the project's actual build invokes.

Until a trusted integration can authoritatively observe or control compilation without executing
project-controlled plugins, profile verification alone must not authorize template completeness.
Scan attaches `unresolvedVueSfc` when Vue SFCs are present. `vueEvidenceFingerprint` is recorded on
plans only when effective semantics are verified (not in this milestone).

## Commands

### Isolated analysis profile

`type-tune verify-vue-compiler --compiler <path>` verifies one pinned
`@vue/compiler-dom` 3.5.45 `dist/compiler-dom.global.prod.js` artifact and runs the controlled
delimiter probe. Its JSON report always sets `effectiveProjectSemantics: "unverified"`. It does not
authorize scan, plan, or apply.

### Project evidence (analysis profile only)

`type-tune establish-vue-compiler-evidence --project <dir> --compiler <path>`:

1. Verifies the pinned compiler with the same probe as `verify-vue-compiler`.
2. Rejects projects that contain `vite.config.*`, `vue.config.*`, `nuxt.config.*`, `.nuxt`, or
   `.output` at the project root. Type Tune does not execute those files.
3. Inventories every `.vue` file under the project with symlink rejection.
4. Copies the verified artifact to `.type-tune/compiler-dom.global.prod.js` using safe staging.
5. Writes `.type-tune/vue-compiler-evidence.json` when the analysis profile is `verified`.
6. Sets `effectiveProjectSemantics: "unverified"` and records the missing trust anchor in `reasons`.

Scan revalidates that document on every Vue project. Validation requires previously established and
persisted evidence. It does not establish new evidence, does not treat a pinned compiler artifact as
sufficient by itself, and does not create or rewrite evidence documents. Missing persisted evidence
is `unverified` even when a valid pinned compiler copy exists. Validation ignores any status claim
in the file, rejects forged `effectiveProjectSemantics: "verified"`, recomputes the SFC inventory
and configuration digest, and checks the pinned artifact digest. A digest is an integrity check, not
authorization of the project's build entry.

### Establishment versus validation

- **Establishment** (`establish-vue-compiler-evidence`) may probe the supplied compiler artifact,
  pin a copy under `.type-tune/`, and write the evidence document.
- **Validation** (`validate_vue_compiler_evidence`, used by scan and apply) reads the persisted
  document and recomputes current inputs. It never runs as an implicit establish step.

## Outcomes

| Field | Values | Meaning |
| --- | --- | --- |
| `status` | `verified` / `unsupported` / `unverified` | Analysis profile outcome |
| `effectiveProjectSemantics` | always `unverified` (this milestone) | Effective build semantics; never inferred from artifact, profile, or fail-closed `status` values |

Missing, unsupported, stale, forged, or incomplete evidence on a project that contains Vue SFCs
produces an `unresolvedVueSfc` limitation. TypeScript-only projects never require Vue evidence or
Node for native scanning.

## Filesystem safety for establishment writes

Writes under `.type-tune/` reject destination symlinks (including broken symlinks), refuse to treat
a regular file as the evidence directory, and refuse paths that escape the canonical project root.
Artifacts and JSON are staged with `create_new` temporary files and installed with `rename`.
Best-effort single-file atomic replacement is supported; this is **not** a claim of complete TOCTOU
race resistance. If installation fails mid-way, subsequent validation fail-closes rather than
treating partial output as verified evidence. Previous valid evidence may be left inconsistent with
a newly replaced compiler file; that inconsistency yields `unverified`, not authorization.

Platform notes: Unix rename replaces a regular file atomically within a directory. Windows may
remove the destination before rename. Concurrent directory substitution after pre-write checks is
outside the guaranteed boundary; document rather than claim complete race freedom.

## Supported contract (analysis profile)

- Vue 3 with the pinned `@vue/compiler-dom` 3.5.45 artifact
- Integration identity `type-tune-vue-verified-profile-v1`
- Default delimiters `{{` `}}` for the controlled profile (not proven for the project build)
- No custom compiler transforms
- No SFC preprocessing
- No executable Vite, Vue CLI, or Nuxt configuration at the project root

Ordinary Vite, Vue CLI, and Nuxt apps remain unsupported for effective semantics. Dynamic template
expressions remain `unresolvedVueSfc` until Issue #52.

## Trust assumptions

Trusted: the Type Tune binary, the operating system, and Node.js on PATH during establishment.
Untrusted: project configuration, project plugins, package lifecycle scripts, user-authored evidence
JSON, and any claim that absence of config files implies default compiler options.

## Plan freshness

Native plans may record `vueEvidenceFingerprint` only when effective semantics are verified. In this
milestone that field is omitted for Vue projects. Reviewed apply revalidates evidence before
mutation. Historical native plans without the field and compiler-bridge plans keep their previous
contracts. Missing Vue evidence is never interpreted as verified.

## Reproducible profile example

```sh
# Establishes an analysis profile; effective build semantics stay unverified.
node -p "require.resolve('@vue/compiler-dom/dist/compiler-dom.global.prod.js',{paths:[require.resolve('vue/compiler-sfc')]})"
type-tune establish-vue-compiler-evidence --project . --compiler "$COMPILER"
type-tune scan --project tsconfig.json --format json
# Expect unresolvedVueSfc until a trusted build integration lands.
```

Why a package pin is insufficient: the same SFC text is static under default delimiters and an
expression under custom `[[` `]]` delimiters. A lockfile version cannot prove which options the
project build used.
