# Research walkthroughs

## 1. Follow the city analogues correction

Run `citation-loom demo` on a fresh ledger and open the browser. Search for `"city analogues"`. In the **Record date** field choose October 1, 2019. Open the original, expand the PMC receipt, and follow an outgoing cited DOI. Switch to current records. Inspect the correction and its **Corrects** edge to the original and the separate **Cites** edge supported by OpenAlex.

```sh
citation-loom trail doi:10.1371/journal.pone.0217592 --as-of 2019-10-01
citation-loom trail doi:10.1371/journal.pone.0217592
```

The historical view can show citations from the original JATS reference list. The correction's JATS `related-article` and the later OpenAlex work capture support distinct current edges. [Original paper](https://pmc.ncbi.nlm.nih.gov/articles/PMC6619606/), [correction notice](https://pmc.ncbi.nlm.nih.gov/articles/PMC6795430/), [OpenAlex correction record](https://openalex.org/W2980635925).

## 2. Read a historical preprint version

Run `citation-loom show arxiv:1706.03762 --as-of 2018-01-01` and then run the command without the date. The first has only the version 1 source record. The second has both captured versions and prefers version 7. Open the version landing pages in the source records to inspect arXiv's revision history. Separate version records can share one bibliographic work. [First version](https://arxiv.org/abs/1706.03762v1), [seventh version](https://arxiv.org/abs/1706.03762v7).

## 3. Compare citation-led and text-led discovery

Search for `citation graph retrieval` using all three ranking modes. Inspect the match explanation and compare with `cites:10.1371/journal.pone.0217592`, which asks for an actual directed outbound reference rather than lexical overlap. On the demo corpus most citation targets are outside the indexed collection and remain available as unresolved identifiers. [Co-citation retrieval paper](https://doi.org/10.1016/j.ipm.2019.05.007), [BM25 baseline reference](https://doi.org/10.1561/1500000019).

## 4. Make a sourced reading list

Search for `title:"city analogues"` and save the original and its correction. Open **Reading list**, export **BibTeX**, then export **paper set**. The JSON envelope pins the generation, as-of cutoff, rights epoch, normalized records, source receipts, and a digest of the exported object. Licensed text is represented by its receipt and text digest in this export. [Original DOI](https://doi.org/10.1371/journal.pone.0217592), [correction DOI](https://doi.org/10.1371/journal.pone.0224120).


## 5. Inspect the Houston heat exposure correction

Search for `title:houston title:"heat exposure"`. The cutoff **2016-03-01** includes the February paper. Current records also show its March correction and separate citation and correction edges. The notice corrects the assignment of figures to captions. The checked PMC version registry lists one registered version of each notice, and the source receipts retain their distinct publication and observation days. [Original](https://pmc.ncbi.nlm.nih.gov/articles/PMC4749320/), [correction notice](https://pmc.ncbi.nlm.nih.gov/articles/PMC4798785/).
