# Operator runbook

## Bootstrap and test

```sh
make bootstrap
make test
make acceptance verify
npx playwright install chromium
make browser
```

`make acceptance` writes a source-bound capture and ordinary checksum under `.local/evidence`. `make verify` checks the capture with an independent Python oracle and eight semantic negative controls. The hosted workflow also runs the browser tests on Linux. `make release` assembles a platform tarball, replays the unpacked executable in a temporary directory and checks both tarball digests. Publication is staged through GitHub Releases.

## Feed replay

Use a fixed provider filter and page size to resume the same feed. The feed identity includes provider, filter, page size, subject and schema. Terminate and resume the command with the same arguments to continue from the last committed page.

```sh
python3 tools/sync_feed.py crossref --db .local/crossref.db --pages 3 \
  --filter 'from-index-date:2026-11-01,until-index-date:2026-11-02,type:journal-article'
python3 tools/sync_feed.py openalex --db .local/openalex.db --pages 1 \
  --filter 'from_publication_date:2025-01-01,to_publication_date:2025-01-31,has_doi:true'
```

OpenAlex requires `OPENALEX_API_KEY` for sustained cursor pagination. The program reads it from the environment, keeps it out of receipts and supports unauthenticated basic requests. Access tier and quota govern which incremental filters a provider accepts. Provider polling cannot infer deletions from missing pages. Import dated `delete` events when a provider supplies a deletion event or an operator independently verifies one.

To parse exact captured bytes, pass `provider PROVIDER FILE --source HTTPS_URL --observed YYYY-MM-DD --dry-run`. Remove `--dry-run` to commit. To bind a page to a CAS checkpoint, add `--feed NAME`, `--expected CURSOR` if the feed exists, and `--next CURSOR` if the provider omits one. Use one polling process per feed, especially when a provider reuses an opaque cursor token. A stale or expired cursor stops that run. Start a fresh bounded policy window using a new feed identity after recording the incomplete window.

## Larger capture

```sh
python3 tools/fetch_corpus.py .local/crossref-captures
target/release/citation-loom --db .local/corpus.db bulk .local/crossref-captures
target/release/citation-loom --db .local/corpus.db stats
target/release/citation-loom --db .local/corpus.db bench fixtures/benchmark.txt --repeats 15
```

The crawler bounds request count, response size, retries and capture storage. It saves Crossref cursor pages by discipline and resumes from persisted files. The importer checks the SHA-256 of its checkpoint page on restart. Venue-based discipline labels describe selection criteria rather than article-level classifications. Bulk captures skip raw citations and abstracts to keep the workload bounded. Index-level counts report that missing coverage.

## Snapshot recovery and duplicate review

```sh
citation-loom --db .local/toy.db demo --corpus toy
citation-loom --db .local/toy.db candidates toy:alpha
citation-loom --db .local/toy.db checkout 1
citation-loom --db .local/toy.db checkout
citation-loom --db .local/toy.db review toy:alpha toy:repost split \
  --observed 2024-01-01 --reason 'Independent source review'
```

`checkout 1` activates an old generation without changing later events. An unqualified `checkout` restores latest. All writes stop while an old generation is active. SQLite timeouts and validation errors exit nonzero with text. API failures carry a status and error message. The local server accepts four concurrent query slots, then returns a busy response.

A hard rights removal requires the canonical provider key. Review affected aliases and independent sources before choosing keys. A revoked key is permanently denied in that ledger. Export and backup handling follow the [data policy](data-policy.md).

Use `citation-loom history WORK_ID --as-of YYYY-MM-DD` to inspect time-scoped receipt summaries for each visible member. The preview returns up to 16 events per member. Details use the same bounds and suppress history when the pinned rights epoch changes.


## Prepare an index for repeated CLI and browser startup

```sh
citation-loom --db loom.db index prepare
citation-loom --db loom.db index status
citation-loom --db loom.db search 'title:"city analogues"'
citation-loom --db loom.db index clear
```

Preparation stores one compressed index inside the ledger. Pass the same `--as-of` and optional `--generation` to prepare and search a historical view. A missing or invalid prepared index falls back to normal search. After ingest, run preparation for the latest generation. If the older prepared snapshot shares the cutoff date and rights epoch, unchanged lexical fields can reuse their positions. A large change, a missing base or a corrupt base triggers a clean build. Older prepared generations remain explicit query targets until the slot is replaced or revoked. Limits are 512 MiB encoded before compression and 128 MiB compressed. The preparation output reports the base generation, reused work count and tokenized work count. SQLite may retain free pages for reuse after clearing the slot.

The first use of Preview 2 and later upgrade a schema 1 ledger to database schema 2. The normalized event schema stays at 1. Preview 3 can read Preview 2 prepared snapshots. Keep a copy of a schema 1 ledger before upgrade if you need to open it with Preview 1.

## Index licensed PMC prose

Use the official PMC OAI-PMH endpoint to obtain JATS. The normal importer indexes eligible abstracts. To index a bounded plain-text body instead, add `--licensed-body` to `provider pmc FILE --source PAGE_URL --observed YYYY-MM-DD`. When no eligible body fits the size limit, the importer falls back to an eligible abstract. [PMC OAI-PMH policy](https://pmc.ncbi.nlm.nih.gov/tools/oai/).


## Corpus and ranking evidence

The publisher-date demo is small and ships in the executable. The larger evidence workloads run separately. The PMC batch tool stores auditable response pages privately and ingests them through the normal provider command. The LitSearch tool imports metadata only and applies no text licenses to that projection.

```sh
python3 tools/pmc_corpus.py capture .local/pmc-captures --limit 2800
python3 tools/pmc_corpus.py ingest .local/pmc-captures target/release/citation-loom .local/corpus.db
python3 tools/litsearch_eval.py --help
```
