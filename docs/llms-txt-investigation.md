# llms.txt investigation

## Status

Recommendation: proceed with a small generated `llms.txt`, defer `llms-full.txt`, and add a generated sitemap or crawler discovery file only if normal documentation discovery is not already sufficient.

This is an investigation report. It does not add `llms.txt`, `llms-full.txt`, a link, or production build behavior.

## Current documentation

The documentation site is an Astro static site with 8 page entries in `docs/src/pages`:

- `/`
- `/usage`
- `/usage/getting-started`
- `/usage/why-type-tune`
- `/usage/workflow`
- `/usage/usecases`
- `/config`
- `/config/[section]`

Seven entries are static pages. `/config/[section]` is one dynamic route pattern that generates 7 configuration pages at build time, so the built site has 14 public HTML pages.

The repository already runs `pnpm docs:check` and `pnpm docs:build` in CI. There is no existing `llms.txt`, `llms-full.txt`, `robots.txt`, or sitemap integration in the repository.

The live aliases redirect from `type-tune-nine.vercel.app` to `type-tune-docs.vercel.app`. Live checks returned `404 Not Found` for `/llms.txt`, `/robots.txt`, and `/sitemap-index.xml`. The Vercel response reached the origin and did not indicate a CDN/WAF block.

## Practical value

A compact `llms.txt` can give coding agents a stable entry point with the following information:

- project purpose and support boundary;
- installation and supported Node.js range;
- the main CLI workflow;
- documentation routes;
- limitations and safety requirements;
- links to source, architecture, requirements, and release documentation.

It is also a low-cost discovery improvement: it gives agents a plain-text index instead of requiring them to infer the useful pages from HTML or the README.

It should not be presented as improved search ranking or AI citation coverage. Those outcomes cannot be established from repository evidence and are outside this issue's scope.

## Generation

The existing Astro build is the best generation boundary. A build-time script or Astro integration can derive the file from a maintained source of page metadata rather than duplicating route and description text in Markdown.

Prefer this sequence:

1. Keep page titles and short descriptions in one structured source used by documentation navigation and generation.
2. Generate `llms.txt` after the Astro build to `docs/dist/llms.txt`.
3. Fail `pnpm docs:build` if required pages or metadata are missing.
4. Optionally publish `llms-full.txt` from a separate generated Markdown source, but only after the short index proves useful.

Do not generate the file directly from every HTML page: HTML navigation, scripts, and presentation markup would add noise. Do not copy CLI help or README content into a second manual-maintained source.

A generated file is synchronized with documentation builds and releases because it is produced from the same source tree and documentation CI. It should not be committed as an independent hand-maintained artifact.

## Discovery link

If an implementation is approved, add one explicit link to `llms.txt` in the README documentation section. Do not add a documentation site footer link or other duplicate calls to action initially.

The README is already the main project entry point, so one link there is enough to start. Add a documentation site link later only if discovery evidence shows it is needed.

## llms-full.txt

Defer `llms-full.txt` initially. The short index is small enough to add meaningful navigation without recreating the documentation. The full file would duplicate route content and increase maintenance or drift risk until a generated source has a clear format and size limit.

## Evidence for actual use

There is no access-log evidence in the repository. A later implementation should use privacy-preserving aggregate Vercel analytics or access-log counts for `/llms.txt`, not store or publish agent identity or request content.

Useful evidence would be:

- requests to `/llms.txt` split by deployment and status code;
- referrers, if available and privacy-safe;
- follow-up requests to linked documentation routes;
- whether coding-agent User-Agent strings are identifiable and stable.

Do not infer that a request caused successful agent use. Access evidence only proves discovery and can help decide whether to maintain or expand the file.

## Crawler and CDN/WAF policy

The live host is served through Vercel and returned ordinary `404` responses for missing discovery files. No repository crawler block, robots policy, sitemap, custom CDN, or WAF configuration was found.

Do not add broad allow rules or weaken existing security controls. If a later implementation deploys discovery files and certain agents are blocked, verify the specific Vercel/CDN status and identity first. Keep normal bot protection for source or administrative endpoints; static documentation files should remain public only if the project intends to publish them.

## Recommendation

Proceed with a generated, compact `llms.txt` as a future implementation only if the maintainers want an explicit agent-facing documentation entry point.

Defer:

- `llms-full.txt`;
- claims about SEO or AI citation benefits;
- broad crawler allow rules;
- access-log retention beyond aggregate, privacy-preserving measurements.

A practical implementation acceptance bar should require:

- page metadata to remain the source of truth;
- generation during `pnpm docs:build`;
- build checks for required routes and missing links;
- a single README discovery link;
- no changes to the CLI or Rust runtime;
- evidence based on aggregate discovery metrics, not assumptions.
