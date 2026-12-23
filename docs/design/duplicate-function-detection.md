# Duplicate function candidates

Function duplicate detection is read-only and runs only with the explicit Compiler Bridge scan:

```sh
type-tune scan --project tsconfig.json --resolution-mode compiler-bridge --format json
```

Native scan remains the default. The scan reports a separate `duplicateFunctionGroups` field next to
the existing `duplicateGroups` type results. It does not choose, move, merge, rewrite, or remove a
function. A group is evidence for review, not proof of general behavioral equivalence.

## Supported subset

The initial subset contains exported, non-default, non-generic top-level function declarations and
exported `const` declarations initialized by arrow functions. Functions must have bodies, explicit
types on every parameter, and no default, optional, or rest parameters. Return types are represented
by the checker, including inferred return types when they are concrete. Overloads, async functions,
generators, and declarations with unresolved or `any`/`unknown`/type-parameter signature types are
omitted.

Bodies are limited to blocks, `return`, initialized `const` declarations, `if` statements, expression
statements, literals, identifiers bound to the function's parameters or locals, parentheses,
selected unary and binary operators, and conditional expressions. Calls, property or element access,
assignments, mutation, `this`, `arguments`, closures, external references, and all unrecognized AST
nodes are omitted. The node traversal is limited to 400 nodes and 32 levels; normalized keys are
limited to 12,000 characters.

Expected unsupported syntax is represented by a dedicated rejection path and omitted. Unexpected
checker or implementation errors propagate to the existing Compiler Bridge failure handling instead
of being silently swallowed.

## Normalization and limits

The TypeScript checker supplies symbol identities for parameters and local declarations. Those
bindings are renamed by parameter position and local declaration order, while AST node kinds preserve
operator choice, operand order, statement order, and control flow. Signature types are not compared
by display text: primitive and literal types use bounded flag identities, unions use sorted member
identities, and named types use their authorized declaration source and position plus bounded type
arguments. Types without a stable authorized declaration, cyclic type-argument identities, and
ambiguous signatures are excluded.
This prevents unrelated same-named interfaces in different modules from sharing a fingerprint.
Numeric, string, boolean, null, and no-substitution template literal values are retained. Formatting
and comments do not enter the key.

The regression fixture uses two module-scoped `Payload` interfaces with different properties.
The former `typeToString()` key rendered both signature types as `Payload` and reported
`echoLeft` and `echoRight` together; the declaration-identity key excludes that pair.

Function declaration and arrow function kinds have separate fingerprints because their call and
lexical `this` behavior differs. TypeScript compiler options are applied through the same existing
program. Fingerprint buckets use SHA-256; candidates and declarations are sorted deterministically.
Only the existing authorized Compiler Bridge implementation sources are considered. Generated-file
selection, root containment, and package labels follow the same rules as structural type detection.

Exact matching applies only to this representation and compiler configuration. A match does not
prove that arbitrary JavaScript values cannot trigger coercion effects, nor that moving a function
across a package boundary is architecturally appropriate. Unsupported or unresolved constructs are
omitted rather than guessed.

## Example

Text output includes a review-only section:

```text
Duplicate function candidates (review only):
  - fingerprint 9f…
      double (packages/math/src/double.ts:1:1)
      scale (packages/ui/src/scale.ts:1:1)
```

JSON output adds:

```json
{
  "duplicateFunctionGroups": [
    {
      "fingerprint": "…",
      "matchingEvidence": "exact normalized AST and checker-resolved parameter/local bindings, with signature types; supported expression subset only",
      "declarations": [
        { "name": "double", "kind": "functionDeclaration", "sourcePath": "packages/math/src/double.ts", "line": 1, "column": 1, "packageName": "@example/math" },
        { "name": "scale", "kind": "functionDeclaration", "sourcePath": "packages/ui/src/scale.ts", "line": 1, "column": 1, "packageName": "@example/ui" }
      ]
    }
  ]
}
```

When `TYPE_TUNE_BRIDGE_TIMINGS` is set, bridge diagnostics include `duplicateFunctionAnalysis`
milliseconds and `duplicateFunctionHeapDeltaBytes`. The latter is the retained Node heap delta
around the pass, not a peak-memory measurement; process peak RSS is reported separately for context.

## Measurement

On the local Linux fixture with 500 exported functions (250 exact pairs), TypeScript 6.0.3 reported
47 ms for function grouping and a 9,954,992 byte retained heap delta. The whole Node process peak
RSS was 229,604 KiB and included the TypeScript program, graph scan, and structural type analysis.
These are one-run measurements, not a performance guarantee; the fingerprint pass uses a bounded
single traversal and hash buckets rather than pairwise comparisons.
