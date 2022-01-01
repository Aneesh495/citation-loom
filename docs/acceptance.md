# Preview acceptance

| Gate | Preview evidence | Remaining work |
| --- | --- | --- |
| G01 | The bundle has 139 provider records and 134 works. Stats distinguish distinct and resolved references, missing authors, and date precision. The expanded Crossref trial indexed 304,871 distinct records across six disciplines. A combined ledger reached 307,671 source records and 2,519 independently verified licensed abstracts. | The scale and rights targets were met on the selected corpus. |
| G02 | The published LitSearch evaluation uses all 597 curated questions, including 246 author-written ACL and ICLR questions, and compares nDCG@10, recall@10 and MRR@10. Local fixtures cover year, subject, venue and duplicate separation. | Add independently adjudicated evaluation outside ML and NLP and an author-disjoint split with complete author metadata. |
| G03 | Offline golden operator checks, independently derived dated edges, repost split, late events, cursor conflict, rollback, revocation, reimport and semantic mutations. | The tested synthetic and bounded provider cases cover the preview gate. |
| G04 | Four data providers, a DOI pair across PMC and OpenAlex, two arXiv revisions, publication-versus-observation comparison, and blocked incompatible correction merges. Raw-input audits check two distinct original/correction pairs and two arXiv revisions. PMC lists one registered version of each notice. | Broader identity review and a real correction notice with multiple registered versions. |
| G05 | Warm serial query tails, checkpoint replay, abrupt-import recovery, concurrent HTTP saturation and real revocation checks. A prepared index survives restart, purges on revocation and reuses packed positions after small changes. Paired refreshes compare with clean rebuilds. | Broader mixed load and additional resource-stress cases. The catalog and citation graph still rebuild on refresh. |
| G06 | Browser coverage on search, date filters, receipt inspection, current correction, citations, local reading-list persistence and stable JSON/BibTeX exports. | The preview walk-through runs against pinned records. |

The ranking trial grades known works and topics visible in the small demo. Hybrid nDCG@10 is 0.830, BM25 is 0.812 and metadata-only is 0.827, and recall@10 is 0.790 across all three. Hybrid MRR@10 is 0.875, BM25 is 0.868 and metadata-only is 0.889. The small differences do not justify a ranking superiority claim. The corpus includes two licensed abstracts, and metadata-only ranked stronger than BM25 on this pilot.

## Performance method

`bench` constructs the immutable view and the in-memory segment once, with separate time for ledger materialization and index/graph construction. It warms every query and ranker once, then records three rank paths per query per repeat in rotating order. Samples time a single serial query with up to 20 returned results. Each sample retains the top-ID digest and hit count. Compute sample p50, p95 and p99 using nearest-rank selection per ranker. Process startup, index load and UI time are outside the warm sample. Changes to workset scope can change both query timing and counts.

The default run uses selected records, not a representative random or historical corpus. Search views are reconstructed from licensed and bibliographic inputs captured by each adapter. An as-of view shows the dated assertions admitted by the selected evidence. It cannot reconstruct knowledge from sources or versions that the ledger has never held.


The prepared-index comparison launches one CLI process per search on the same 304,871-record ledger with a warm filesystem. The harness alternates the Preview 1 rebuild path and the Preview 2 prepared path, verifies byte-identical query results and records preparation as a separate cost. Run `python3 tools/compare_prepared.py --help` for the reproduction command.


## Independent retrieval evaluation

The LitSearch run uses a title-and-citation projection from the frozen public dataset. It preserves all 597 published questions and relevant paper identifiers. The projection contains 57,418 searchable titles. Of 64,183 rows, 6,760 had blank titles and five exceeded the 4,096-byte title limit. Seven relevant paper occurrences lack indexed titles, and remain in the metric denominators. There are 155 author-written ACL questions and 91 author-written ICLR questions, with 351 additional inline-citation questions reviewed by the dataset creators. No ranking weights were fit on these labels. [LitSearch paper](https://aclanthology.org/2024.emnlp-main.840/).

Natural-language metadata ranking measured 0.388 recall@10, 0.284 nDCG@10 and 0.255 MRR@10 across all questions. On the 246 author-written questions, those figures were 0.435, 0.324 and 0.289. Hybrid natural-language recall@10 was 0.377 overall, and plain BM25 was 0.386. The structured conjunction path had zero recall on this question set. These results use title and citation metadata only and cannot be compared directly to LitSearch results that use abstracts.

## Reproduction

Use `tools/compare_refresh.py` to compare preparation after the same insertion, revision and tombstone with and without a preceding prepared index. Each pair compares packed size, ranked IDs and result digests. Test-only updates are identified as synthetic and run on scratch copies of the provider ledger.

Use `tools/pmc_corpus.py capture`, `tools/pmc_corpus.py ingest` and `tools/audit_pmc_corpus.py` for the bounded rights trial. The verifier checks each retained abstract against licensed paragraphs in its exact source response and records the source checksums. The published evidence excludes raw article text.

Use `tools/litsearch_eval.py project`, `ingest`, `run` and `verify` to reproduce the external trial. Projection uses DuckDB and the pinned Parquet files, and reads title and citation columns. Evaluation uses the regular HTTP search API. Cite Ajith, Xia, Chevalier, Goyal, Chen and Gao when reusing LitSearch under its ODC-BY terms. [Dataset](https://huggingface.co/datasets/princeton-nlp/LitSearch), [benchmark source](https://github.com/princeton-nlp/litsearch).
