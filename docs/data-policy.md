# Source, date, and text policy

The MIT license covers Citation Loom code. Source metadata and licensed text retain their own rights. Each event carries a provider, source locator, SHA-256 of the captured bytes, observation day, effective day when available, and date basis. The source hash proves correspondence with the input when those bytes are available. It does not certify that a provider assertion is correct.

| Provider | Bibliographic fields | Access and indexed text | Date handling |
| --- | --- | --- | --- |
| Crossref | DOI, title, authors, ORCIDs, venue, ISSN, publication date, DOI references, and forward update relations | No abstract or full text. Only zero-delay version-of-record license links on the allowlist qualify as open access. | Capture day by default. The selected publication field keeps day precision only when all three components exist. |
| OpenAlex | Work ID, DOI and repository aliases, author and venue IDs, field, publication date, reference IDs, and retraction flag | OA landing pages are linkable when marked open. Direct PDFs require an explicit versioned license from the allowlist. Inverted abstracts are excluded. | Capture day by default. |
| arXiv | Versioned ID, title, authors, category, and declared publication relation | Repository landing page. Direct versioned PDF only when the Atom record supplies an allowlisted license. No summary extraction. | Version update date for the pinned archive example. Capture day for regular ingest unless reconstruction is explicitly requested. |
| PubMed Central | JATS work and DOI identifiers, author list, journal, publication dates, references and correction relations | JATS abstracts with CC0, CC BY 4.0, CC BY-SA 4.0 or an explicit public domain mark. Figures, tables, media, supplementary material and article body are excluded. | Pinned original and correction use the publisher-dated JATS records. This reconstructs publication availability. |

The checked-in licensed text is the abstract of *Understanding climate change from a global analysis of city analogues* by Jean-François Bastin and coauthors, PLOS ONE 14(7), DOI 10.1371/journal.pone.0217592. It is available under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The importer normalizes whitespace, and the UI may display an excerpt. [Publisher article](https://journals.plos.org/plosone/article?id=10.1371/journal.pone.0217592), [PMC record](https://pmc.ncbi.nlm.nih.gov/articles/PMC6619606/).

A DOI URL resolves an identifier. Open-access claims come from separate, explicit source assertions. URLs must use HTTPS and contain no embedded credentials. Citation Loom sends no network requests when searching an existing ledger. External links open in a new tab without a referrer.

Crossref page captures omit abstracts, OpenAlex samples exclude inverted abstracts, and the bundled corpus excludes copyrighted arXiv summaries and unlicensed JATS text. Provider payloads may change when fetched again. Pin and check exact bytes where the provider allows redistribution. The demo embeds normalized events, capture digests and source URLs. Large raw capture pages stay outside the release.

Source policy references include [Crossref REST API](https://www.crossref.org/documentation/retrieve-metadata/rest-api/), [Crossref query limits](https://community.crossref.org/t/refining-rest-api-limits-for-improved-stability-and-reliability/16137), [OpenAlex work attributes](https://help.openalex.org/data/works/attributes/), [arXiv API user manual](https://info.arxiv.org/help/api/user-manual.html), and [PMC developer services](https://pmc.ncbi.nlm.nih.gov/tools/developers/).

## Revocation and local privacy

A provider deletion is a dated tombstone. An operator revocation is a permanent deny for a specific source key. Revocation removes that source's event rows and review entries, increments a rights epoch, blocks re-ingest, invalidates cached views and applies to all generations. If a second provider holds the same work independently, that provider requires its own rights decision. References to an identifier may persist as unresolved bibliographic assertions in another source's record.

The browser UI stores up to 100 identifiers on the local origin. It sends queries to the loopback server and saves no query history. Sensitive local captures, upstream downloads, backups, released files and previously exported files have their own retention. SQLite secure deletion is enabled. This is application-level exclusion. Physical erasure from WAL, filesystem snapshots, SSD wear-leveling and backups requires separate storage controls.
