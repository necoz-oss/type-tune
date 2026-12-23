# Structural duplicate type candidates

See [duplicate function candidates](duplicate-function-detection.md) for the separate runtime
implementation comparison added by Issue #60.

Structural duplicate detection is read-only and runs only with the explicit Compiler Bridge mode:

```sh
type-tune scan --project tsconfig.json --resolution-mode compiler-bridge --format json
```

Native scan remains the default and does not start Node or TypeScript. Compiler Bridge loads the
project's supported TypeScript compiler (4.9, 5.5, 5.8, or 6.0) and configured program, then
compares exported type aliases and interfaces that resolve to finite object shapes. Matching
declarations are reported under `duplicateGroups`; no declaration is selected, merged, rewritten,
moved, or removed.

Duplicate candidates are drawn from the same authorized implementation source set already used by
Compiler Bridge scan, so TypeScript include/exclude behavior, imported in-project implementation
sources, and `--include-generated` selection follow existing Bridge semantics.
Package labels walk only within the canonical project root using path-relative containment. A
symlinked package manifest whose canonical target escapes that root is ignored for labeling.

## Comparison

The TypeScript checker resolves each declared type, including imported and aliased type references.
The implementation builds a deterministic property signature and buckets by its SHA-256 digest.
Each property contributes its name, optional flag, readonly flag, and recursively resolved type.
Property and union-member order is normalized. Primitive and literal types, unions, and nested
finite object shapes are supported. The compiler program applies one consistent set of project
compiler options to the whole comparison.

When `exactOptionalPropertyTypes` is enabled, declarations with optional properties are excluded:
the public checker API does not expose enough information to distinguish an explicitly declared
`undefined` union from undefined added by optional-property read semantics.

This is exact equality within that bounded representation, not bidirectional assignability. It
does not infer equivalence for constructs the fingerprint does not represent. Generic declarations
and generic instantiations, recursive shapes, intersections, index signatures, call/construct
signatures, mapped types, private/protected class members, and unique-symbol brands are excluded. Other
unsupported property types exclude the whole declaration from grouping. A textual brand property
remains part of the shape, including its literal value.

Groups are built by fingerprint buckets rather than comparing every pair. Fingerprints and
declaration ordering use deterministic code point ordering. The nearest package name is shown when
a source is under a package with a named `package.json`.

## Example

```json
{
  "duplicateGroups": [
    {
      "fingerprint": "…",
      "matchingEvidence": "exact compiler-resolved object property shape; names and declaration order ignored",
      "propertyCount": 2,
      "declarations": [
        { "name": "User", "kind": "typeAlias", "sourcePath": "src/user.ts", "line": 1, "column": 1 },
        { "name": "Customer", "kind": "interface", "sourcePath": "src/customer.ts", "line": 1, "column": 1 }
      ]
    }
  ]
}
```

A structural match is only a review candidate. Identical fields do not establish that the
declarations represent the same domain concept or should be merged.

## Limits

The compiler bridge remains opt-in and retains its existing input boundary and TypeScript version
support. TypeScript declaration files are not duplicate candidates. Only exported, non-default,
non-generic type aliases and interfaces in implementation sources are considered. Vue evidence
infrastructure and its fail-closed behavior are unchanged.
