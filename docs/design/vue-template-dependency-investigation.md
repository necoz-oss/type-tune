# Vue template dependency investigation (issue #49)

Status: investigation only. Dynamic templates remain unresolved; this does not restore the four
previously verified framework moves. A compiler-backed dependency-completeness proof is still needed.

## Current boundary

`vue.rs` extracts supported inline TypeScript scripts with original offsets. Its deliberately
restricted `static_vue_template` accepts only a small static markup subset; an unknown template,
attribute or style sets an uncertainty flag. `scan::parse_project_files` converts that flag into
`unresolvedVueSfc`. Referrer analysis attaches the project limitations to candidates, and the
rewrite safety check rejects approved candidates with those limitations. Apply rescans before
checking plan metadata and freshness; it then filters rewrite inputs to approved Vue script
targets. Compiler validation and transaction rollback are later safeguards, not evidence that
unseen template dependencies were enumerated. Existing tests exercise stale template additions,
partial approval, specifier-only rewrites, compiler failure and rollback.

## Compiler options evaluated

* `@vue/compiler-sfc` extracts SFC blocks and `@vue/compiler-dom` can parse Vue 3 template nodes
  using supplied options. An exhaustive visitor would still need to handle every node, directive,
  expression, binding scope and error; unknown constructs must fail closed. Tree-sitter could
  analyze extracted TypeScript expressions, including `import()` types, but a successful parse
  alone cannot prove resolution or that all expressions were extracted.
* Vue's compiler accepts custom delimiters and transforms. Default parsing does not establish the
  project's effective configuration. External templates, preprocessors and custom directives or
  plugins add further uncertainty. [Vue's application options](https://vuejs.org/api/application.html#app-config-compileroptions-delimiters)
  document delimiter configuration; [Vue Loader](https://vue-loader.vuejs.org/options.html) also
  permits compiler replacement, directives and modules. A compiler AST is evidence only for the
  compiler and options actually used.
* `vue-tsc` emits virtual TypeScript and can represent template-only type references; the existing
  real-compiler regression demonstrates this. It also supports project-configured
  [language plugins](https://github.com/vuejs/language-tools/wiki/Vue-Compiler-Options). Running
  project-local Node packages or loading project configuration can execute project-controlled code;
  generated code and source maps would still require complete, version-specific dependency mapping.
* Vue 2.7 has different compiler behavior: its [migration guide](https://v2.vuejs.org/v2/guide/migration-vue-2-7.html)
  explicitly excludes TypeScript syntax in template expressions, and its SFC compiler differs from
  Vue 3. Nuxt 2 and Nuxt 3 add framework configuration and build transformations. Success with one
  Vue compiler version cannot establish coverage for the others.

No helper or compiler invocation is introduced. There is consequently no helper startup overhead
to report. A safe implementation needs a bounded and auditable way to establish effective compiler
semantics without executing untrusted configuration, then tests showing complete expression and
binding coverage, including custom delimiters, directives, components, aliases and barrels. It must
reject cases where that evidence is unavailable. Merely assuming default compiler options for a
fixture would not establish this contract for arbitrary projects.

## Proposed acceptance contract and unresolved configuration boundary

For a future minimal implementation, a template can be considered independent of additional
TypeScript module references only after both the effective template semantics and complete
expression coverage have been established. A parser accepting a string does not establish either.
Each accepted interpolation would need an AST consisting solely of a non-computed member chain
rooted in a value binding exposed by an analyzed TypeScript `<script setup>` block. The binding
must be resolved by scope, not a textual name match. The script's import dependencies must already
be represented in referrer analysis. Traditional Options API exposure, local template aliases,
globals and framework-provided bindings need separate proof and remain unsupported. Any type
assertion, type query, inline `import()` or other expression outside the known AST shape remains
unresolved; aliases and barrels do not make inline type imports safe to ignore.

The effective Vue version, delimiters, preprocessing, directives and transforms also need to be
known. Neither absence of a familiar config filename nor a project declaration that defaults are
used proves that a custom build pipeline or plugin cannot alter the compiler inputs. A future
configuration boundary could be a deliberately constrained build integration that supplies
verifiable compiler inputs and ties them to scan and apply freshness, but its trust model and
cross-platform distribution have not been established. An option that simply promises default
semantics would move the dependency-completeness decision to the caller and is not sufficient.

The real compiler regression `custom_delimiters_change_template_text_into_type_expression`
demonstrates the concrete problem: the same `<p>` text containing an inline type import compiles
as static text with default delimiters and as an interpolation with `[[` and `]]`. The reviewed
selection regression also verifies explicit limitations, deterministic scan output, and unchanged
snapshots for unsupported expressions, directives, external and preprocessed templates, and CSS
`v-bind()`. These are safety tests, not evidence that the requested positive subset works.

## Baseline and remaining work

On Linux with Node 26.14.0 and npm 11.21.3, the unchanged six-fixture matrix completed with all
classifications `UNSUPPORTED`: Vue 3, Nuxt 3 with `app.vue`, Nuxt 3 pages-only, Vue 2.7, and
Nuxt 2 were blocked by unresolved Vue content; Nuxt 4 was blocked by project configuration
boundaries. All baseline compiler/build steps passed. The five scannable fixtures rejected reviewed
dry-run and apply and preserved snapshots; no post-apply build was possible. PR #47 and PR #48
classifications and pinned framework versions are recorded in [the compatibility evidence](../compatibility/vue-nuxt.md).

The outcome classification test, `pnpm check`, and all 12 ignored `vue_tsc_apply` tests passed in
this investigation. Windows compiler validation passed on the prior PR commit; CI for subsequent
commits must be checked separately. The JSON report was
written to `/tmp/type-tune-framework-results.json` for this run and is not a repository artifact.
No performance measurements of a proposed analyzer or successful dynamic-template move exist yet.
