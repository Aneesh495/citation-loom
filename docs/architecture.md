# Architecture and design decisions

An import validates a whole normalized event batch before opening a SQLite write transaction. Event inserts, the generation pointer and cursor advancement commit together. Search opens a read transaction, resolves the generation and date against the rights epoch, picks at most one event per source key, resolves identity, builds compressed postings and materializes a citation graph. The browser caches one immutable engine view. The CLI builds one per command.

| Diagram | Editable source | Runtime owner |
| --- | --- | --- |
| [System](diagrams/system.svg) | [DOT](diagrams/system.dot) | CLI, HTTP, domain |
| [Provider intake](diagrams/intake.svg) | [DOT](diagrams/intake.dot) | capture scripts and Rust parsers |
| [Write transaction](diagrams/commit.svg) | [DOT](diagrams/commit.dot) | SQLite ledger |
| [Effective date](diagrams/date.svg) | [DOT](diagrams/date.dot) | view selection |
| [Identity resolution](diagrams/identity.svg) | [DOT](diagrams/identity.dot) | cluster resolver |
| [Citation direction](diagrams/citations.svg) | [DOT](diagrams/citations.dot) | graph construction |
| [Posting layout](diagrams/postings.svg) | [DOT](diagrams/postings.dot) | packed segment |
| [Query plan](diagrams/query.svg) | [DOT](diagrams/query.dot) | parser and filter bitsets |
| [Ranking](diagrams/rank.svg) | [DOT](diagrams/rank.dot) | engine |
| [Browser workflow](diagrams/browser.svg) | [DOT](diagrams/browser.dot) | TypeScript and Axum |
| [Revocation](diagrams/rights.svg) | [DOT](diagrams/rights.dot) | ledger, cache and export |
| [Verification](diagrams/verify.svg) | [DOT](diagrams/verify.dot) | verifier and GitHub Actions |

Regenerate a diagram with `dot -Tsvg docs/diagrams/system.dot -o docs/diagrams/system.svg`.

## ADR 01. Keep the ledger transactional

SQLite WAL provides a durable commit for a page and its cursor and gives a consistent read snapshot to the index builder. A JSONL ledger with a separate cursor invites partial commits after a crash. SQL stores provider state and replay history. The search core owns retrieval.

## ADR 02. Make source events immutable until rights revocation

A receipt and operation hash identify replayed bytes. Each accepted page advances the generation at most once. Older generations stay directly addressable. Rollback changes the active pointer; the operator must return to latest before writing new pages. A revocation is a permanent override that applies even to old generations.

## ADR 03. Model three time signals

Publication date describes the paper. Observation date records the capture. Effective date controls when the assertion can participate in historical queries. Current includes unresolved dates, and as-of excludes them. Developer-supplied dated reconstructions have a distinct basis. Provider ordering wins over re-import order when older data arrives late.

## ADR 04. Treat provider pointers as claims

DOIs, OpenAlex work IDs, PMCID, and arXiv version IDs are normalized conservatively. Provenance links stay attached to members. Cross-provider assertion priorities are deterministic and visible in the detail response. A DOI candidate can join a cluster only after hard checks pass for each present pair.

## ADR 05. Require evidence for ambiguous duplicates

Exact canonical identifiers can produce automatic clusters. A bounded logistic score provides probable matches for operator review using title-token overlap, first author and year. The score is heuristic and uncalibrated. A reviewed merge can join a weak pair if the cluster still satisfies hard constraints. Reviewed splits block transitive re-merging.

## ADR 06. Keep corrections and retractions independently citable

The correction or retraction is a distinct work when the source assigns it a DOI or repository record. Directed relation edges carry source record keys. Search resolves both directions without changing edge semantics. A citation and a correction can point to the same work as separate assertions.

## ADR 07. Build packed positional postings

The segment writer emits document deltas, a field mask and per-field position deltas using unsigned LEB128. Document IDs are stable for a fixed view. Per-field positions keep exact phrases local to a title variant or author. An operator can prepare a compressed index for one generation, date and rights epoch. Search validates the cache format, bounds, checksum and scope. A missing or invalid cache triggers a ledger rebuild. A small refresh maps unchanged work IDs to current ordinals, copies their packed field positions and retokenizes changed or inserted works. The result remains a single compact snapshot. SQLite rewrites its compressed value, and facets and graph are rebuilt from current records. The ledger transaction removes the prepared index on rights revocation.

## ADR 08. Combine sparse facets and temporary bitsets

Sparse facet lists keep authors and venues affordable at high cardinality. Materialize filter bitsets only for the query's active clauses. OR takes a union, negation subtracts, and the query plan intersects conjunctive groups. Incoming and outgoing graph lookups also produce bitsets.

## ADR 09. Maintain independent baselines

Plain BM25 uses combined field length and total term frequency. The metadata baseline disables the licensed-text field. Hybrid combines field-normalized lexical scores with a bounded citation bonus, a dated recency bonus and a retraction penalty. Results expose those terms separately. The preview has no fitted re-ranker.

## ADR 10. Keep text rights at intake

The record schema admits licensed text only for the PMC and synthetic adapters. Restricted content never reaches the segment. When a source is revoked, the storage cleanup and rights epoch, rather than a presentation flag, govern future exports and reads.

## ADR 11. Serve the same Rust domain core locally

Axum binds to loopback and embeds the compiled TypeScript, markup and styles. The browser requests immutable generation and rights epoch for pagination, details and exports. The browser uses text nodes for provider material, enforces same-origin export, and retains only reading-list identifiers. It needs no external runtime libraries.

## ADR 12. Recompute decisive outcomes outside the engine

Verification independently checks dated edge membership, expected aliases and work partitions, revision selection, output counts and ranking metrics. Eight negative controls update file hashes after changing semantics. The verifier has to reject them after checksum validation. Release builds rerun verification and launch the unpacked binary.
