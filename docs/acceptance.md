# Preview acceptance

| Gate | Preview evidence | Remaining work |
| --- | --- | --- |
| G01 | The bundle has 139 provider records and 134 works. Stats distinguish distinct and resolved references, missing authors, and date precision. The expanded Crossref trial indexed 304,871 distinct records across six disciplines. The separate PMC pilot verified 21 eligible abstracts. | Scale to thousands of eligible text segments. The demo includes two licensed abstracts and the opt-in PMC body path is verified separately. |
| G02 | A frozen 24-intent local judgment set compares hybrid, BM25 and metadata-only baselines with nDCG@10, recall@10 and MRR@10. Year and subject filters, authorship, venues, and duplicate collapse have explicit cases. | 180 adjudicated intents, independent adjudication, and a held-out author and venue mix. The local set was authored and graded against this small corpus. |
| G03 | Offline golden operator checks, independently derived dated edges, repost split, late events, cursor conflict, rollback, revocation, reimport and semantic mutations. | The tested synthetic and bounded provider cases cover the preview gate. |
| G04 | Four data providers, a DOI pair across PMC and OpenAlex, two arXiv revisions, publication-versus-observation comparison, and blocked incompatible correction merges. Raw-input audits check two distinct original/correction pairs and two arXiv revisions. PMC lists one registered version of each notice. | Broader identity review and a real correction notice with multiple registered versions. |
| G05 | Warm serial query tails, checkpoint replay, abrupt-import recovery, concurrent HTTP saturation and real revocation checks. A prepared index survives restart and purges on revocation. | Incremental segment updates, broader mixed load and additional resource-stress cases. |
| G06 | Browser coverage on search, date filters, receipt inspection, current correction, citations, local reading-list persistence and stable JSON/BibTeX exports. | The preview walk-through runs against pinned records. |

The ranking trial grades known works and topics visible in the small demo. Hybrid nDCG@10 is 0.830, BM25 is 0.812 and metadata-only is 0.827, and recall@10 is 0.790 across all three. Hybrid MRR@10 is 0.875, BM25 is 0.868 and metadata-only is 0.889. The small differences do not justify a ranking superiority claim. The corpus includes two licensed abstracts, and metadata-only ranked stronger than BM25 on this pilot.

## Performance method

`bench` constructs the immutable view and the in-memory segment once, with separate time for ledger materialization and index/graph construction. It warms every query and ranker once, then records three rank paths per query per repeat in rotating order. Samples time a single serial query with up to 20 returned results. Each sample retains the top-ID digest and hit count. Compute sample p50, p95 and p99 using nearest-rank selection per ranker. Process startup, index load and UI time are outside the warm sample. Changes to workset scope can change both query timing and counts.

The default run uses selected records, not a representative random or historical corpus. Search views are reconstructed from licensed and bibliographic inputs captured by each adapter. An as-of view shows the dated assertions admitted by the selected evidence. It cannot reconstruct knowledge from sources or versions that the ledger has never held.


The prepared-index comparison launches one CLI process per search on the same 304,871-record ledger with a warm filesystem. The harness alternates the Preview 1 rebuild path and the Preview 2 prepared path, verifies byte-identical query results and records preparation as a separate cost. Run `python3 tools/compare_prepared.py --help` for the reproduction command.
