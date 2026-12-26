# Vue compiler evidence boundary

Issue #51 establishes an opt-in Vue 3 build contract for Vite 7.2.2, `@vitejs/plugin-vue`
6.0.2, and Vue 3.5.45. The integration uses plugin-vue's public compiler override to observe
`compileScript` and `compileTemplate`. `compileScript({ inlineTemplate: true })` is recorded at
that public boundary; it is not reconstructed by separately compiling the template.

The adapter writes `.type-tune/vue-vite-build-evidence.json` from Vite's successful `writeBundle`
hook. The schema version is 1. Type Tune reads it without executing Node, Vite configuration,
plugins, or project scripts.

## Evidence contract

The adapter records the pinned Vite, plugin-vue, and Vue versions; the public compiler call kind;
the effective supported options; SFC and template fingerprints; compiler output fingerprints;
Vite transform fingerprints; the module IDs joining transforms to emitted chunks; project input
fingerprints; and every emitted JavaScript chunk with its module list and content fingerprint.

Type Tune independently checks:

- The schema, adapter identity, supported tool versions, required fields, and supported options.
- The adapter source fingerprint against the version pinned in Type Tune, plus the exact supported
  Vite plugin set.
- The complete current SFC inventory and each SFC's current bytes.
- `package.json`, lockfile candidates, the Vite config, and its Vite-reported config dependencies.
- Safe project-relative output paths, current emitted chunk bytes, chunk fingerprints, and module
  membership for each recorded transform.
- That every inventoried SFC has a supported inline or separate template compiler receipt and
  that compiler output fingerprints are carried by a transform receipt linked to an emitted chunk.

The adapter asserts that the recorded public compiler calls occurred during its Vite build and
that the listed output fingerprints correspond to those calls and transforms. Type Tune cannot
independently reproduce those calls without executing project build code. It treats those fields
as assertions from the pinned adapter, not as facts established by matching hashes alone. The
adapter source fingerprint is also reported by the adapter, so its authenticity remains within the
trusted adapter/process boundary. The verified semantics claim therefore depends on the explicit
trust assumption below.

## Trust and limits

The user must opt into and trust the pinned adapter and the Vite configuration that loads it for a
successful production client build. The build process, adapter code, host, and dependency
installation are trusted. A project owner able to fabricate the adapter artifact can make false
adapter assertions; hashes do not authenticate who produced an artifact. Type Tune independently
rechecks current files and output bytes to reject stale, inconsistent, incomplete, or tampered
receipts, but it does not provide a signature or defend against a malicious project owner.

Type Tune never runs the Vite config or project plugins while scanning, planning, or applying. A
missing, malformed, unsupported, stale, or incomplete build artifact stays fail closed. The older
standalone compiler profile and Type Tune-controlled replay remain diagnostic only and never set
`effectiveProjectSemantics` to `verified`.

This boundary does not analyze Vue template expressions or authorize template rewriting. SFCs can
still receive `unresolvedVueSfc` limitations under Issue #52. Nuxt, Vue 2, custom delimiters,
preprocessors, custom compiler transforms, SSR, library builds, and other compiler or build tool
versions remain unsupported.

## Use

Configure the project to use the pinned `@type-tune/vue-vite-evidence-adapter` package and export
the adapter's fixed plugin list from its Vite config:

```js
import { typeTuneVueEvidence } from '@type-tune/vue-vite-evidence-adapter'

export default {
  plugins: typeTuneVueEvidence({ projectRoot: process.cwd() }),
}
```

Run the normal production Vite build before Type Tune scan or plan. The CLI only reads the emitted
evidence and build outputs. A reviewed plan records the evidence file fingerprint; apply checks it
again with all bound inputs and outputs before writing.

## Plan freshness

Native plans include `vueEvidenceFingerprint` only when the Vite artifact passes every check.
Apply rejects a missing or changed fingerprint before mutation. Compiler Bridge plans retain their
separate existing trust boundary. TypeScript-only projects do not require Vue evidence.
