# Citation Loom

Citation Loom searches research papers and shows the evidence behind each result. Browse original papers, corrections, and citation trails with a dated view of the source ledger. The Rust CLI and local TypeScript interface share one retrieval engine.

## Run

Download the macOS arm64 or Linux x86-64 bundle from [GitHub Releases](https://github.com/Aneesh495/citation-loom/releases) and unpack it. From the unpacked directory:

```sh
./citation-loom --db loom.db demo
./citation-loom --db loom.db serve
```

Open [Citation Loom](http://127.0.0.1:7342) and choose **City analogues**. Set **Record date** to **2019-10-01** to see the original paper. Return to current records to see its October 2019 correction and inspect **Citation trail** on either result. Save both papers and use **Reading list** to export BibTeX or a checksummed paper set.

From source, use Rust 1.88.0, Node 24 and Python 3.11 or newer.

```sh
make bootstrap
make demo
```

## Search and trace

```sh
target/release/citation-loom search 'title:"city analogues" year:2019'
target/release/citation-loom search 'cites:10.1371/journal.pone.0217592'
target/release/citation-loom trail doi:10.1371/journal.pone.0217592 --as-of 2019-10-01
target/release/citation-loom trail doi:10.1371/journal.pone.0217592
target/release/citation-loom show arxiv:1706.03762 --as-of 2018-01-01
target/release/citation-loom export doi:10.1371/journal.pone.0217592 --format bibtex
```

A space or explicit `AND` intersects terms. Adjacent `OR` alternatives form a group, so `title:canopy OR title:trees year:2020..2025` applies the year range to both alternatives. A leading `-` subtracts the matching set. Double quotes require adjacent words in one field. Available filters include `author`, `venue`, `subject`, `source`, `year`, `kind`, `oa`, and `retracted`. `cites` finds works citing the selected identifier. `citedby` finds the works that identifier cites. `~climate` adds a short curated expansion. Spelling suggestions are opt-in clicks.

The demo is a pinned sample from Crossref, OpenAlex, arXiv, and PubMed Central. Both included PMC abstracts have CC BY 4.0 source receipts. As-of search uses explicit repository or publication dates for selected records and observation dates for mutable API metadata. Inspect a receipt to see which date basis applies.

Use **Natural language** in the sidebar for questions that need partial term matches. The CLI equivalent is `citation-loom discover "How does tree canopy affect urban heat?"`. Add required filters with `--filters 'year:2019..2024'`.

For repeated queries on a large ledger, `citation-loom --db loom.db index prepare` stores a reusable snapshot. Refreshing it reuses postings for unchanged searchable fields. Normal CLI and browser searches use a matching prepared index. See the [operator runbook](docs/operations.md) for upgrade, size and rights behavior.

## Development

```sh
make test
make acceptance
make verify
```

The verifier checks input digests, exact result sets, dated citation changes, identity conflicts, rollback and revocation, and independently recalculated ranking scores. It rejects eight altered evidence bundles after the checksums have been recomputed.

[Architecture and decisions](docs/architecture.md) · [Data policy](docs/data-policy.md) · [Operator runbook](docs/operations.md) · [Research walkthroughs](docs/walkthroughs.md) · [Acceptance results and limits](docs/acceptance.md)
