# Reviewable plan format

`plan` writes JSON for apply and Markdown for human review. Reviewers edit approvals and destinations in Markdown. Keep the candidate metadata in JSON as generated.

New plans use format version 2. The top-level `resolution` object records the resolver.

| Mode | Resolution metadata |
| --- | --- |
| Native | `{"mode":"native"}` |
| Native with verified effective Vue semantics | `{"mode":"native","vueEvidenceFingerprint":"<sha256>"}` (omitted while effective build semantics remain unverified; analysis-profile or controlled-invocation verification alone is not enough) |
| Compiler bridge | `{"mode":"compiler-bridge","graphFingerprint":"<sha256>"}` |

The resolver is required on version 2 plans. Unknown modes, missing metadata, and unsupported version combinations are errors. The source fingerprint for each entry includes the recorded resolution contract. Bridge plans additionally bind the reviewed compiler version, effective module-resolution mode, input digests, membership and resolution edges. A changed graph requires a new plan and review even when the candidate and referrer lists still match. Creation timestamps still reflect the time each plan was written.

On apply, the recorded mode controls the rescan and the subsequent validation. A conflicting explicit CLI mode is an error. Apply checks the current project, current candidate metadata, source paths, freshness and the proposed destinations independently before the transaction. The hashes detect drift and inconsistent metadata. They do not authenticate a plan or confer permission to read or write a path.

Historical version 1 plans with the original unmarked format still use Native and retain their original per-entry fingerprints. Version 1 accepts no `resolution` object. The PR #38 experiment used the same unmarked format, so those artifacts contain no resolver provenance. Regenerate any plan produced by that experiment with `--resolution-mode compiler-bridge` and review it again.
