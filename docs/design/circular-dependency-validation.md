# Circular dependency validation

Rewrite validation compares the project's resolved module graph before and after the planned source
overlay. It runs after rewrite planning and before dry-run or apply writes, so both workflows report
the same cycle diagnostics. A graph parse or unresolved relative/configured-alias edge fails closed.

The comparison uses Tarjan strongly connected components. It ignores identical components, reports
new components and expansions, reports newly added edges inside an existing component, and records
cycles removed by the rewrite. It does not enumerate simple cycles. Each changed component gets one
deterministic representative path and its newly added internal edges. Module identities are
project-relative POSIX paths after relative or configured alias resolution.
The representative path begins with the lexicographically first newly introduced structural edge
in its component and follows a deterministic shortest return path inside that component.
Specifier strings and dependency classifications do not affect topology comparison.

## Dependency classification

An edge is **type-only** only when source syntax guarantees it: `import type`, inline type-only
import specifiers, inline type imports, and explicit type-only re-exports. A statement that mixes
type and value bindings is classified as ambiguous if any value binding is present. Side-effect,
dynamic, and non-type imports are also ambiguous. Native parsing cannot prove whether TypeScript
will erase a non-type import: usage and options such as `verbatimModuleSyntax` affect emitted
runtime behavior.

In this version there is no confirmed-runtime edge classification. New cycles containing ambiguous
edges therefore produce warnings, including cycles that may be runtime cycles. No cycle is blocked
by this validator yet; TypeScript validation and the existing rewrite safety checks remain active.
This avoids claiming runtime behavior from syntax alone. A later compiler-backed classification can
block cycles only when runtime edges are confirmed.

## Resolution limits

Relative and configured path aliases must resolve within the authorized rewrite source set. Package
imports outside that set do not form project-module edges here. Compiler Bridge still validates its
own program graph and remains opt-in; cycle classification uses the same conservative source-level
parser over Bridge-authorized implementation sources. Compiler Bridge's current protocol does not
expose syntax-aware runtime import evidence, so it cannot make runtime classification stronger.

The graph work is bounded by the source set and its edges. SCC construction is linear in graph size;
diagnostic paths are found by deterministic breadth-first search within each changed component.
The manual comparison fixture measured 14.9 ms for 1,000 modules and 999 before / 1,000 after
edges on the local development machine after the graph refactor. This measures graph comparison
only, not project parsing or TypeScript compiler startup.
