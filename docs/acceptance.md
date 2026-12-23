# Preview acceptance

| Gate | Preview evidence | Remaining work |
| --- | --- | --- |
| G01 | The bundle has 137 provider records and 133 works. Stats distinguish distinct and resolved references, missing authors, and date precision. A separate Crossref cursor corpus exercises larger indexing. | Establish the 300,000-record floor with thousands of eligible text segments. The demo has one licensed abstract and no full text. |
| G02 | A frozen 24-intent local judgment set compares hybrid, BM25 and metadata-only baselines with nDCG@10, recall@10 and MRR@10. Year and subject filters, authorship, venues, and duplicate collapse have explicit cases. | 180 adjudicated intents, independent adjudication, and a held-out author and venue mix. The local set was authored and graded against this small corpus. |
| G03 | Offline golden operator checks, independently derived dated edges, repost split, late events, cursor conflict, rollback, revocation, reimport and semantic mutations. | The tested synthetic and bounded provider cases cover the preview gate. |
| G04 | Four data providers, a DOI pair across PMC and OpenAlex, two arXiv revisions, publication-versus-observation comparison, and blocked incompatible correction merges. A raw-input audit checks both named source groups. | Broader identity review and a second version history of a correction notice. |
| G05 | Warm serial query tails and graph/result stability, restart and checkpoint tests, closed-batch recovery, revocation and clean export tests, loopback privacy checks, and timed build stages. | Persistent incremental segments, concurrent load saturation, broader resource stress and crash injection campaign. |
| G06 | Browser coverage on search, date filters, receipt inspection, current correction, citations, local reading-list persistence and stable JSON/BibTeX exports. | The preview walk-through runs against pinned records. |

The ranking trial grades known works and topics visible in the small demo. Hybrid nDCG@10 is 0.830, BM25 and metadata-only are 0.827, and recall@10 is 0.790 across all three. Hybrid MRR@10 is 0.875 versus 0.889 for both baselines. The small differences do not justify a ranking superiority claim. The metadata-only ranker can match the plain baseline on this sample because it has only one abstract.

## Performance method

`bench` constructs the immutable view and the in-memory segment once, with separate time for ledger materialization and index/graph construction. It warms every query and ranker once, then records three rank paths per query per repeat in rotating order. Samples time a single serial query with up to 20 returned results. Each sample retains the top-ID digest and hit count. Compute sample p50, p95 and p99 using nearest-rank selection per ranker. Process startup, index load and UI time are outside the warm sample. Changes to workset scope can change both query timing and counts.

The default run uses selected records, not a representative random or historical corpus. Search views are reconstructed from licensed and bibliographic inputs captured by each adapter. An as-of view shows the dated assertions admitted by the selected evidence. It cannot reconstruct knowledge from sources or versions that the ledger has never held.
