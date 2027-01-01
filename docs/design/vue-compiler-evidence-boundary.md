# Vue compiler evidence boundary

Issue #51 establishes opt-in Vue 3 build contracts for two exact configurations: Vite 7.2.2 with
`@vitejs/plugin-vue` 6.0.2 and Vue 3.5.45; and Vite 6.4.6 with `@vitejs/plugin-vue` 5.2.4 and
Vue 3.5.45. Each configuration uses plugin-vue's public compiler override to observe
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
- The current bytes of `package.json`, one supported lockfile, the Vite config, each adapter-listed
  Vite config dependency, and each adapter-listed compiler file-system read. Every required input
  has a non-null fingerprint; optional absent lockfile candidates may have null fingerprints.
- Safe project-relative output paths, current emitted chunk bytes, chunk fingerprints, and module
  membership for each recorded transform.
- That every inventoried SFC has a supported inline or separate template compiler receipt and
  that compiler output fingerprints are carried by a transform receipt linked to an emitted chunk.

Each exact version tuple requires its corresponding ordered built-in plugin-name list. The adapter resolves and loads plugin-vue and compiler-sfc from the project dependency tree and rejects injected instances. Both profiles use Vue 3.5.45's
public `compiler-sfc` API, while Vite/plugin-vue versions, plugin inventory, and version receipt
remain profile-specific. No version ranges are accepted. The Vite 6.4.6 fixture build records
inline and separate compiler calls and their Vite transform and bundle links. Rust rejects that
fixture's artifact because the SFC inventory includes `reproductions/Hidden.vue`, which the build
does not compile. Independently, the fixture's `src/App.vue` contains unsupported component tags.
The fixture is not classified as supported.

## SFC inventory boundary

Build evidence currently uses a conservative filesystem inventory rooted at Type Tune's inferred
project root. It includes regular `.vue` files below non-hidden directories, except dependency,
VCS, and evidence trees; relevant symlinks are rejected. This inventory is not the selected
tsconfig's source list. Type Tune's source discovery uses the selected config's `files`, `include`,
and `exclude` settings and expands some statically resolvable imports. Vite's production graph is
a third set, determined by its entry points and imports. Neither tsconfig exclusion nor absence from
the bundle alone proves that an SFC cannot refer to a type being moved.

For a verified build artifact, every inventoried SFC must have a current compiler receipt and an
observed Vite transform linked to a current emitted chunk. An unbundled SFC inside the inventory
therefore invalidates build evidence, even when it lies outside the tsconfig include patterns.
Files outside the project root are outside this filesystem inventory; existing project-boundary
checks still reject supported imports that cross the boundary. Adding an inventoried SFC after a
build invalidates the artifact, and a reviewed plan must be regenerated after relevant evidence or
project input changes.

The root-only evidence validation API does not receive the selected tsconfig or a complete Vue-aware
compiler membership and dependency graph. Native discovery cannot prove every template and framework
edge, and a Vite bundle cannot establish membership for unbundled sources. Consequently, the current
implementation cannot safely narrow its inventory to a tsconfig source list or certify an unbundled
SFC with the build receipt contract. It retains the unsupported result until such coverage can be
established; it does not infer exclusion from directory names.

In the original Vue 3 fixture, the selected tsconfig includes `src/**/*.vue`. The verifier also
inventories `reproductions/Hidden.vue` because it is below the project root. The fixture's Vite
entry and the evidence build include the four SFCs under `src`, but not that reproduction. The
reproduction demonstrates an inline template type import: the matrix copies it into `src` and
checks that vue-tsc sees it while Type Tune reports it unresolved. The original copy is outside the
configured include patterns, but remains inside the conservative evidence inventory. Its absence
from the build evidence is an inventory mismatch; no move is authorized by that artifact.

The adapter asserts that Vite's `configFileDependencies` inventory is complete, that public
compiler calls occurred during its Vite build, and that each compiler result was consumed by the
specific script or template transform recorded beside it. The adapter associates outputs with
those transform boundaries by the SFC module identity and call kind. Type Tune independently
checks one-to-one call receipts, call-kind/module consistency, transformed module identity, current
chunk membership, and current bytes. Matching hashes alone do not prove compiler output consumption.
Type Tune cannot independently discover a configuration import omitted from both Vite's dependency
inventory and the artifact, or prove that a project-created artifact really came from Vite, without
executing arbitrary configuration/plugins or authenticating the build. Such completeness and
origin are trusted adapter assertions, not independently verified facts. Adapter source identity
is likewise checked against a pinned digest but is not a signature over the artifact.

## Trust and limits

The user must opt into and trust the pinned adapter and the Vite configuration that loads it for a
successful production client build. The build process, adapter code, host, dependency installation,
and Vite-reported config dependency inventory are trusted. Supported evidence is limited to the
fixed pinned plugin set and build shape; custom compiler filesystems, transforms, delimiters,
preprocessors, and external compiler inputs are rejected. A project owner able to fabricate the
artifact can make false adapter assertions; hashes do not authenticate who produced it. Type Tune
rechecks listed current files and output bytes to reject stale, inconsistent, incomplete, or
tampered receipts, but it does not prove inventory completeness or defend against a malicious
project owner.

Type Tune never runs the Vite config or project plugins while scanning, planning, or applying. A
missing, malformed, unsupported, stale, or incomplete build artifact stays fail closed. The older
standalone compiler profile and Type Tune-controlled replay remain diagnostic only and never set
`effectiveProjectSemantics` to `verified`.

Template dependency analysis uses interpolation expression ranges from the compiler AST recorded by
the adapter. The artifact binds each range to the current SFC with a template byte offset, byte
length, and digest; Type Tune checks the mapping and the exact expression bytes before using it.
Offsets are UTF-8 byte offsets, including when Unicode text precedes an interpolation. Template
expressions are then parsed as TypeScript and resolved through the script setup scope. The verified
subset is an ordinary interpolation containing a simple noncomputed member expression such as
`person.name`, where `person` is a top-level script setup binding with an explicit type annotation
that resolves to one direct type-only import. The imported symbol must resolve to an exported type
declaration in the project.

Computed access, calls, bare identifiers, directives, components, local or inline type imports,
shadowed or untyped bindings, ambiguous type resolution, custom delimiters, and other expressions
remain unresolved. Unsupported markup or an incomplete compiler AST also remains unresolved. Both exact profiles have successful type-move fixtures using the supported syntax subset.
The original Vite 6 Vue application fixture remains unsupported because its component tags exceed
the analyzed syntax subset and its barrel import cannot be rewritten. Nuxt, Vue 2, preprocessors, custom compiler transforms, SSR, library
builds, and other compiler or build tool versions remain unsupported.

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
again with all bound inputs and outputs before writing. When a `.vue` import changes, apply and
dry-run run both `tsc --noEmit --project <tsconfig>` and `vue-tsc --noEmit --project <tsconfig>`;
failed validation rolls back the changed files.

After any successful source change, regenerate build evidence with the supported Vite adapter
before scanning for another Vue move. The previous evidence is tied to exact source and compiler
inputs and therefore cannot authorize further Vue analysis after the move. Type Tune does not
start Vite, load the user's Vite configuration, or refresh evidence automatically.

## Template expression receipts

For inline compilation, `@vitejs/plugin-vue` calls the public `compileScript` API, which compiles
the inline template internally from the parsed SFC descriptor and its effective template options.
The adapter then makes a second public `compileTemplate` call over the same raw template source to
obtain compiler AST locations for expression receipts. This replay is used only for source mapping;
its generated code is not treated as proof of the earlier `compileScript` code generation. The
replay is constrained to the pinned adapter configuration: no template preprocessors, custom
delimiters, custom node/directive transforms, or external template source. With those parser
inputs fixed, it enumerates the same source expressions; inline/codegen binding metadata and
scoped-style options do not expand the receipt's authority. Separate template compilation uses
the AST returned by the actual public `compileTemplate` invocation.

`complete` means the pinned compiler AST walk visited every node in the supported structural
template subset. The separate `expressionCount` must equal the ordered, non-overlapping expression
receipts; Rust checks the count and every UTF-8 byte mapping against the exact SFC template before
using them. The AST adapter fails completeness for unsupported element/directive structures. Even
with complete AST coverage, Rust resolves only simple `binding.property` expressions whose root is
a unique top-level script-setup binding with a direct named type annotation and one unambiguous
type-only import. Computed access, calls, bare identifiers, nested or shadowed bindings, conflicting
declarations, unresolved imports, and unsupported template syntax remain unresolved. This is a
restricted syntactic dependency analysis, not TypeScript checker symbol resolution.

## Plan freshness

Native plans include `vueEvidenceFingerprint` only when the Vite artifact passes every check.
Apply rejects a missing or changed fingerprint before mutation. Compiler Bridge plans retain their
separate existing trust boundary. TypeScript-only projects do not require Vue evidence.
