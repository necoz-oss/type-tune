# Vue compiler evidence: outstanding trust boundary

Status: partial implementation. Type Tune can verify a constrained **analysis profile** but does
not verify any project's effective build semantics. The existing `unresolvedVueSfc` restriction
remains in force, and issue #51 is only partially addressed.

## Verifying the analysis profile

Run `type-tune verify-vue-compiler --compiler <path>` with the
`@vue/compiler-dom` 3.5.45 `dist/compiler-dom.global.prod.js` artifact from the published npm
package. The verifier accepts exactly SHA-256
`658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6`;
the digest pins the compiler and its bundled compiler-core implementation. Any other version,
build or modified artifact is unsupported, even if it is functionally equivalent. The version
is associated with that pinned artifact; the verifier does not infer a version from a
project-owned package manifest.

The command requires a trusted Node.js 22 or later on PATH. It reads and hashes the supplied
artifact on each invocation, then feeds the verified bytes to one isolated Node process with an
empty temporary working directory and an environment retaining only PATH and, on Windows,
SystemRoot. A fixed probe compiles the same
template with explicitly supplied default and custom delimiters, `function` mode, and the
`typescript` expression plugin, and checks that custom delimiters turn the inline import into
an expression while default delimiters do not. It does not load project configuration, project
plugins, or the project-local Vue package by module resolution. The process has a ten-second
deadline. Node, the operating system, and the Type Tune executable are trusted; this is not a
sandbox for a hostile Node runtime. No persistent report is consumed as input and no successful
result is cached. Supplying changed bytes on a later invocation therefore forces a new rejection.

The deterministic JSON report includes the pinned identity, version, digest, profile, options,
provenance, status, reason, and `effectiveProjectSemantics: "unverified"`. The metadata names
the expected profile even on failure; only `status: "verified"` means the artifact passed the
probe. Exit status is zero only for verified results. This proves just the pinned artifact and
the particular behavior tested under Type Tune's controlled options. It does not establish a
general guarantee about compiler behavior, template dependency completeness, or any production
build. No report is used by scan, plan, or apply, and no report can authorize a move. A future
consumer must re-run the verifier, not trust a saved JSON result.

TypeScript-only workflows do not invoke this command or need Node for scanning. Issue #52 must
independently establish effective project semantics and complete expression and binding analysis
before it can safely relax dynamic-template limitations.

## Separation of responsibilities

Compiler evidence would describe the compiler and effective inputs to a particular build. It
would not parse templates or prove that their dependencies were found. `vue.rs` separately
extracts supported scripts and flags uncertain template or style content; project scanning
attaches these limitations to candidates. Reviewed apply rescans and checks candidate metadata
and declaration fingerprints before rewrite planning. The rewrite safety checks reject approved
candidates with project-wide unresolved Vue limitations. Compiler validation and transaction
rollback happen later and cannot prove that referrers were completely enumerated.

Even authenticated compiler evidence must not remove those limitations until a separate,
complete expression and binding analysis exists. In particular `{{ person.name }}` remains
unresolved. Vue script referrer counting remains independent of compiler evidence.

## What would need to be established

An evidence contract needs three outcomes: verified for a specifically supported profile;
unsupported for an authenticated but unsupported profile; and unverified for missing, malformed,
incomplete, stale, inconsistent, or unauthenticated evidence. An absent configuration file is
not evidence of defaults. A JSON file claiming defaults is also not evidence, regardless of
whether its contents and source files are hashed: the author could omit a plugin or a separate
build entirely. A package version or lockfile does not prove which compiler a build actually ran.

The missing trust anchor must be independent of the project-controlled artifact. One possible
approach is a separately provisioned trusted build integration that observes or controls every
template compilation and authenticates a complete build manifest. This is a proposed design,
not an implemented feature. A signature only proves that the holder of a trusted key signed a
statement; it does not prove that the integration observed every compilation, that its signing
key was protected from project code, or that its build is the build users actually deploy. Those
properties must be established by the integration and its operating environment. If it executes
project configuration or plugins, that is an explicit, separate trusted operation; Type Tune
must not silently execute them to obtain evidence.

Such a contract must bind at least the trusted integration and compiler identities, exact
compiler version and artifacts, all effective options including delimiters, preprocessors and
transforms, every covered SFC and external template, relevant project and build inputs, and a
stable project identity. It must reject missing or duplicate coverage, unsupported options,
unrecognized compiler versions, path escapes and symlink substitutions. Its input inventory must
cover additions and deletions as well as modifications. The supported compiler and profile cannot
be specified honestly until an integration verifies these properties end to end.

At plan creation, verified evidence and the covered input set would need a deterministic
fingerprint. Before reviewed apply writes anything, Type Tune would need to reauthenticate the
evidence and recompute the full input inventory, rejecting missing, changed or substituted
inputs with a plan-regeneration diagnostic. This adds a separate freshness check; existing
candidate fingerprints do not bind compiler configuration or all Vue source bytes. Safe
handling of concurrent changes between validation and writes also needs to be designed with the
transaction boundary. Relative paths should use normalized POSIX separators and reject ambiguous
or escaping paths on every platform.

Until such an integration exists, users must treat compiler semantics as unverified. Type Tune
continues to reject moves blocked by unresolved Vue content; no configuration flag or
self-declaration can override that restriction. TypeScript-only scanning does not require Vue
evidence or a Node runtime. Normal scan and plan do not execute Vue build configuration; apply's
existing compiler validation is a separate operation and may invoke project-local compilers.
