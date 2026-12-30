use crate::identity::{Candidate, Catalog, Work};
use crate::model::*;
use crate::query::{topic_terms, Atom, Query, Rank};
use crate::segment::{
    fields, tokens, BitSet, Posting, Segment, FIELD_COUNT, FIELD_NAMES, TEXT, TITLE, VARIANT,
};
use crate::store::{Head, View};
use chrono::Datelike;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

const MAX_MATCHES: usize = 100;
const WEIGHTS: [f64; FIELD_COUNT] = [3.5, 1.6, 1.0, 0.9, 0.45];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub source_records: Vec<String>,
    pub resolved: bool,
}

#[derive(Serialize, Deserialize)]
struct Graph {
    edges: Vec<Edge>,
    out: HashMap<String, Vec<usize>>,
    incoming: HashMap<String, Vec<usize>>,
    retracted: BitSet,
    incoming_citations: Vec<usize>,
}

impl Graph {
    fn build(catalog: &Catalog) -> Self {
        let mut found = BTreeMap::<(usize, String, &'static str), BTreeSet<String>>::new();
        for (doc, work) in catalog.works.iter().enumerate() {
            for member in &work.members {
                let cited = member.record.references.as_deref().unwrap_or_default();
                let relations = member.record.relations.iter().map(|r| {
                    let label = match r.kind {
                        RelationKind::Corrects => "corrects",
                        RelationKind::Retracts => "retracts",
                        RelationKind::PreprintOf => "preprint_of",
                        RelationKind::Replaces => "replaces",
                    };
                    (r.target.as_str(), label)
                });
                for (target, kind) in cited.iter().map(|r| (r.as_str(), "cites")).chain(relations) {
                    let to = catalog
                        .aliases
                        .get(target)
                        .map_or(target, |&row| catalog.works[row].id.as_str());
                    if to != work.id {
                        found
                            .entry((doc, to.to_owned(), kind))
                            .or_default()
                            .insert(member.key.clone());
                    }
                }
            }
        }
        let mut graph = Self {
            edges: Vec::with_capacity(found.len()),
            out: HashMap::new(),
            incoming: HashMap::new(),
            retracted: BitSet::empty(catalog.works.len()),
            incoming_citations: vec![0; catalog.works.len()],
        };
        for (row, work) in catalog.works.iter().enumerate() {
            if work.members.iter().any(|m| m.record.retracted) {
                graph.retracted.set(row);
            }
        }
        for ((row, to, kind), records) in found {
            let from = catalog.works[row].id.clone();
            let target = catalog.aliases.get(&to);
            let index = graph.edges.len();
            graph.out.entry(from.clone()).or_default().push(index);
            graph.incoming.entry(to.clone()).or_default().push(index);
            if let Some(&target) = target {
                if kind == "cites" {
                    graph.incoming_citations[target] += 1;
                }
                if kind == "retracts" {
                    graph.retracted.set(target);
                }
            }
            graph.edges.push(Edge {
                from,
                to,
                kind: kind.into(),
                source_records: records.into_iter().collect(),
                resolved: target.is_some(),
            });
        }
        graph
    }
}

#[derive(Serialize)]
pub struct Evidence {
    pub field: &'static str,
    pub excerpt: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Serialize)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub venue: Option<String>,
    pub subject: Option<String>,
    pub year: Option<u16>,
    pub kind: WorkKind,
    pub sources: Vec<Provider>,
    pub score: f64,
    pub lexical_score: f64,
    pub citation_bonus: f64,
    pub recency_bonus: f64,
    pub retraction_penalty: f64,
    pub evidence: Vec<Evidence>,
    pub open_access: bool,
    pub retracted: bool,
    pub versions: usize,
    pub incoming: usize,
}

#[derive(Serialize)]
pub struct SearchResult {
    pub head: Head,
    pub as_of: Option<Date>,
    pub rank: Rank,
    pub total: usize,
    pub offset: usize,
    pub hits: Vec<Hit>,
    pub suggestions: BTreeMap<String, Vec<String>>,
    pub expansions: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize)]
pub struct Stats {
    pub head: Head,
    pub as_of: Option<Date>,
    pub works: usize,
    pub records: usize,
    pub with_authors: usize,
    pub with_venue: usize,
    pub with_year: usize,
    pub with_full_date: usize,
    pub with_abstract: usize,
    pub with_full_text: usize,
    pub with_open_access: usize,
    pub references_supplied: usize,
    pub distinct_citation_edges: usize,
    pub resolved_citation_edges: usize,
    pub terms: usize,
    pub postings_bytes: usize,
    pub by_subject: BTreeMap<String, usize>,
    pub by_source: BTreeMap<String, usize>,
}

struct AtomHits {
    mask: BitSet,
    score: HashMap<usize, f64>,
    evidence: Vec<(String, Option<usize>)>,
}

#[derive(Serialize, Deserialize)]
pub struct Engine {
    pub head: Head,
    pub as_of: Option<Date>,
    pub catalog: Catalog,
    segment: Segment,
    graph: Graph,
    reference_year: u16,
}

// A matching phrase has the same offset from every term. Anchor on the
// shortest positional list within this document/field, not necessarily the
// first word. Count candidate positions for deterministic work controls.
fn phrase_matches(postings: &[&Posting], field: usize) -> (bool, usize) {
    let (anchor, lead) = postings
        .iter()
        .enumerate()
        .min_by_key(|(_, p)| p.positions[field].len())
        .expect("phrase has terms");
    let mut visits = 0;
    for &position in &lead.positions[field] {
        visits += 1;
        let Some(start) = position.checked_sub(anchor as u32) else {
            continue;
        };
        if postings.iter().enumerate().all(|(offset, p)| {
            offset == anchor
                || start
                    .checked_add(offset as u32)
                    .is_some_and(|required| p.positions[field].binary_search(&required).is_ok())
        }) {
            return (true, visits);
        }
    }
    (false, visits)
}

impl Engine {
    pub fn build(view: View) -> Self {
        Self::refresh(view, None).0
    }

    pub(crate) fn refresh(view: View, previous: Option<&Self>) -> (Self, usize) {
        let head = view.head.clone();
        let as_of = view.as_of;
        let reference_year = as_of
            .or_else(|| view.events.iter().map(|e| e.receipt.observed_at).max())
            .map(|d| d.year().clamp(1, 9999) as u16)
            .unwrap_or(1);
        let catalog = Catalog::from_view(view);
        let (segment, reused) = previous
            .filter(|old| {
                old.head.generation < head.generation
                    && old.head.revocation_epoch == head.revocation_epoch
                    && old.as_of == as_of
            })
            .and_then(|old| old.segment.refresh(&old.catalog, &catalog))
            .unwrap_or_else(|| (Segment::build(&catalog), 0));
        let graph = Graph::build(&catalog);
        (
            Self {
                head,
                as_of,
                catalog,
                segment,
                graph,
                reference_year,
            },
            reused,
        )
    }

    pub(crate) fn matches_scope(&self, head: &Head, as_of: Option<Date>) -> bool {
        let count = self.catalog.works.len();
        self.head == *head
            && self.as_of == as_of
            && self.catalog.works.iter().all(|w| !w.members.is_empty())
            && self.catalog.aliases.values().all(|&row| row < count)
            && self.graph.incoming_citations.len() == count
            && self
                .graph
                .out
                .values()
                .chain(self.graph.incoming.values())
                .all(|edges| edges.iter().all(|&i| i < self.graph.edges.len()))
            && self.segment.matches_catalog(count)
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        let canonical = canonical_id(id)?;
        self.catalog.aliases.get(&canonical).copied()
    }

    pub fn work(&self, id: &str) -> Result<&Work> {
        self.index_of(id)
            .map(|i| &self.catalog.works[i])
            .ok_or_else(|| Error::Missing(id.into()))
    }

    pub fn candidates(&self, id: &str) -> Result<Vec<Candidate>> {
        let id =
            canonical_id(id).ok_or_else(|| Error::Invalid("invalid work identifier".into()))?;
        self.catalog.candidates(&id)
    }

    pub fn trail(&self, id: &str, depth: usize) -> Result<Vec<Edge>> {
        if !(1..=3).contains(&depth) {
            return Err(Error::Invalid("citation depth must be 1 to 3".into()));
        }
        let id = self.work(id)?.id.as_str();
        let mut queue = VecDeque::from([(id, 0)]);
        let mut seen_nodes = BTreeSet::from([id]);
        let mut seen_edges = BTreeSet::new();
        let mut result = Vec::new();
        while let Some((node, distance)) = queue.pop_front() {
            if distance == depth {
                continue;
            }
            for &index in self
                .graph
                .out
                .get(node)
                .into_iter()
                .flatten()
                .chain(self.graph.incoming.get(node).into_iter().flatten())
            {
                let edge = &self.graph.edges[index];
                if seen_edges.insert(index) {
                    result.push(edge.clone());
                    if result.len() == 200 {
                        return Ok(result);
                    }
                }
                let next = if edge.from == node {
                    &edge.to
                } else {
                    &edge.from
                };
                if edge.resolved && seen_nodes.insert(next) {
                    queue.push_back((next, distance + 1));
                }
            }
        }
        Ok(result)
    }

    fn filter(&self, atom: &Atom) -> BitSet {
        let count = self.catalog.works.len();
        let mut mask = BitSet::empty(count);
        match atom {
            Atom::Facet(key) => {
                for &row in self.segment.facets.get(key).into_iter().flatten() {
                    mask.set(row);
                }
            }
            Atom::Years(a, b) => {
                for (row, w) in self.catalog.works.iter().enumerate() {
                    if w.primary()
                        .published_year
                        .is_some_and(|y| (*a..=*b).contains(&y))
                    {
                        mask.set(row);
                    }
                }
            }
            Atom::Doi(id) => {
                if let Some(row) = self.index_of(id) {
                    mask.set(row);
                }
            }
            Atom::Cites(id) | Atom::CitedBy(id) => {
                let target = self
                    .index_of(id)
                    .map_or(id.as_str(), |r| self.catalog.works[r].id.as_str());
                let out = matches!(atom, Atom::CitedBy(_));
                let map = if out {
                    &self.graph.out
                } else {
                    &self.graph.incoming
                };
                for &i in map.get(target).into_iter().flatten() {
                    let edge = &self.graph.edges[i];
                    if edge.kind == "cites" {
                        let other = if out { &edge.to } else { &edge.from };
                        if let Some(row) = self.index_of(other) {
                            mask.set(row);
                        }
                    }
                }
            }
            Atom::Retracted(value) => {
                if *value {
                    return self.graph.retracted.clone();
                }
                mask = BitSet::full(count);
                mask.subtract(&self.graph.retracted);
            }
            Atom::Text { .. } => unreachable!("text clause takes the postings path"),
        }
        mask
    }

    fn term(&self, term: &str, enabled: &[bool; FIELD_COUNT]) -> Vec<Posting> {
        self.segment
            .postings(term)
            .filter(|p| {
                p.positions
                    .iter()
                    .enumerate()
                    .any(|(i, pos)| enabled[i] && !pos.is_empty())
            })
            .collect()
    }

    fn lexical(
        &self,
        posting: &Posting,
        enabled: &[bool; FIELD_COUNT],
        idf: f64,
        rank: Rank,
    ) -> f64 {
        let mut tf = 0.0;
        let mut len = 0.0;
        let mut avg = 0.0;
        for (i, pos) in posting
            .positions
            .iter()
            .enumerate()
            .filter(|(i, _)| enabled[*i])
        {
            let field_tf = pos.len() as f64;
            let field_len = f64::from(self.segment.lengths[posting.doc][i]);
            let average = self.segment.averages[i];
            if rank == Rank::Hybrid {
                tf += WEIGHTS[i] * field_tf / (0.25 + 0.75 * field_len / average);
            } else {
                tf += field_tf;
                len += field_len;
                avg += average;
            }
        }
        let norm = if rank == Rank::Hybrid {
            1.0
        } else {
            0.25 + 0.75 * len / avg.max(1.0)
        };
        idf * (2.2 * tf) / (tf + 1.2 * norm)
    }

    fn text_matches(
        &self,
        terms: &[String],
        field: Option<usize>,
        phrase: bool,
        rank: Rank,
    ) -> AtomHits {
        let size = self.catalog.works.len();
        let enabled = std::array::from_fn(|i| {
            (rank != Rank::Metadata || i != TEXT)
                && field.is_none_or(|f| i == f || f == TITLE && i == VARIANT)
        });
        let lists: Vec<_> = terms.iter().map(|t| self.term(t, &enabled)).collect();
        let freqs: Vec<_> = lists
            .iter()
            .map(|l| {
                let df = l.len() as f64;
                (1.0 + (size as f64 - df + 0.5) / (df + 0.5)).ln()
            })
            .collect();
        let mut result = AtomHits {
            mask: BitSet::empty(size),
            score: HashMap::new(),
            evidence: terms
                .iter()
                .cloned()
                .map(|t| (t, field.or((rank == Rank::Metadata).then_some(FIELD_COUNT))))
                .collect(),
        };
        let lead = (0..lists.len())
            .min_by_key(|&i| lists[i].len())
            .expect("text clause has terms");
        let mut cursors = vec![0; lists.len()];
        let mut postings = Vec::with_capacity(lists.len());
        for first in &lists[lead] {
            postings.clear();
            for (i, list) in lists.iter().enumerate() {
                let cursor = &mut cursors[i];
                *cursor += list[*cursor..].partition_point(|p| p.doc < first.doc);
                match list.get(*cursor) {
                    Some(p) if p.doc == first.doc => postings.push(p),
                    _ => break,
                }
            }
            if postings.len() != lists.len() {
                continue;
            }
            if phrase
                && terms.len() > 1
                && !(0..FIELD_COUNT).any(|i| enabled[i] && phrase_matches(&postings, i).0)
            {
                continue;
            }
            let score: f64 = postings
                .iter()
                .zip(&freqs)
                .map(|(p, &idf)| self.lexical(p, &enabled, idf, rank))
                .sum();
            result.mask.set(first.doc);
            result.score.insert(
                first.doc,
                score
                    * if phrase && terms.len() > 1 && rank == Rank::Hybrid {
                        1.22
                    } else {
                        1.0
                    },
            );
        }
        result
    }

    pub fn search(
        &self,
        input: &str,
        rank: Rank,
        limit: usize,
        offset: usize,
    ) -> Result<SearchResult> {
        self.execute(Query::parse(input)?, usize::MAX, rank, limit, offset)
    }

    pub fn natural_search(
        &self,
        input: &str,
        required: &str,
        rank: Rank,
        limit: usize,
        offset: usize,
    ) -> Result<SearchResult> {
        let (query, required_count) = Query::natural(input, required)?;
        self.execute(query, required_count, rank, limit, offset)
    }

    fn execute(
        &self,
        query: Query,
        required_count: usize,
        rank: Rank,
        limit: usize,
        offset: usize,
    ) -> Result<SearchResult> {
        if !(1..=MAX_MATCHES).contains(&limit) || offset > 10_000 {
            return Err(Error::Invalid(
                "limit must be 1..100 and offset at most 10,000".into(),
            ));
        }
        let size = self.catalog.works.len();
        let mut candidates = BitSet::full(size);
        let mut natural = (required_count < query.clauses.len()).then(|| BitSet::empty(size));
        let mut scores = vec![0.0; size];
        let mut suggestions = BTreeMap::new();
        let mut expansions = BTreeMap::new();
        let mut evidence_by_clause = Vec::<Vec<(BitSet, Vec<(String, Option<usize>)>)>>::new();
        let has_text = query.clauses.iter().any(|c| {
            !c.negative
                && c.alternatives
                    .iter()
                    .any(|a| matches!(a, Atom::Text { .. }))
        });
        for (clause_index, clause) in query.clauses.iter().enumerate() {
            let mut passing = BitSet::empty(size);
            let mut best = HashMap::<usize, f64>::new();
            let mut explanations = Vec::new();
            for atom in &clause.alternatives {
                if let Atom::Text {
                    terms,
                    field,
                    expand,
                    phrase,
                } = atom
                {
                    let mut found = self.text_matches(terms, *field, *phrase, rank);
                    if !clause.negative
                        && !*phrase
                        && field.is_none()
                        && terms.len() == 1
                        && !self.segment.contains(&terms[0])
                    {
                        let alternatives = self.segment.nearby(&terms[0]);
                        if !alternatives.is_empty() {
                            suggestions.insert(terms[0].clone(), alternatives);
                        }
                    }
                    if *expand {
                        let related: Vec<_> = topic_terms(&terms[0])
                            .iter()
                            .map(|s| (*s).to_owned())
                            .collect();
                        if !related.is_empty() {
                            expansions.insert(terms[0].clone(), related.clone());
                        }
                        for term in related {
                            let extra = self.text_matches(&[term], None, false, rank);
                            found.mask.or(&extra.mask);
                            for (row, score) in extra.score {
                                found
                                    .score
                                    .entry(row)
                                    .and_modify(|prev| *prev = prev.max(score * 0.45))
                                    .or_insert(score * 0.45);
                            }
                            found.evidence.extend(extra.evidence);
                        }
                    }
                    passing.or(&found.mask);
                    if !clause.negative {
                        explanations.push((found.mask, found.evidence));
                        for (row, score) in found.score {
                            best.entry(row)
                                .and_modify(|previous| *previous = previous.max(score))
                                .or_insert(score);
                        }
                    }
                } else {
                    passing.or(&self.filter(atom));
                }
            }
            if clause.negative {
                candidates.subtract(&passing);
            } else {
                if let Some(alternatives) =
                    natural.as_mut().filter(|_| clause_index >= required_count)
                {
                    alternatives.or(&passing);
                } else {
                    candidates.and(&passing);
                }
                for (row, score) in best {
                    scores[row] += score;
                }
                evidence_by_clause.push(explanations);
            }
        }

        if let Some(alternatives) = natural {
            candidates.and(&alternatives);
        }
        let mut order: Vec<_> = candidates
            .rows()
            .map(|row| {
                let paper = self.catalog.works[row].primary();
                let use_signals = rank == Rank::Hybrid && has_text;
                let citations = if use_signals {
                    (self.graph.incoming_citations[row] as f64).ln_1p().min(3.0) * 0.11
                } else {
                    0.0
                };
                let recency = if use_signals {
                    paper.published_year.map_or(0.0, |y| {
                        0.12 / (1.0 + f64::from(self.reference_year.saturating_sub(y)) * 0.20)
                    })
                } else {
                    0.0
                };
                let penalty = if use_signals && self.graph.retracted.contains(row) {
                    scores[row] * 0.25
                } else {
                    0.0
                };
                (
                    row,
                    scores[row] + citations + recency - penalty,
                    citations,
                    recency,
                    penalty,
                )
            })
            .collect();
        let cmp = |a: &(usize, f64, f64, f64, f64), b: &(usize, f64, f64, f64, f64)| {
            b.1.total_cmp(&a.1)
                .then_with(|| {
                    if has_text {
                        std::cmp::Ordering::Equal
                    } else {
                        self.catalog.works[b.0]
                            .primary()
                            .published_year
                            .cmp(&self.catalog.works[a.0].primary().published_year)
                    }
                })
                .then_with(|| a.0.cmp(&b.0))
        };
        let total = order.len();
        let end = (offset + limit).min(total);
        if end > 0 && end < total {
            order.select_nth_unstable_by(end, cmp);
        }
        order.truncate(end);
        order.sort_unstable_by(cmp);
        let hits = order
            .into_iter()
            .skip(offset)
            .map(
                |(row, score, citation_bonus, recency_bonus, retraction_penalty)| {
                    let work = &self.catalog.works[row];
                    let p = work.primary();
                    let terms = evidence_by_clause
                        .iter()
                        .flatten()
                        .filter(|(bits, _)| bits.contains(row))
                        .flat_map(|(_, evidence)| evidence.iter())
                        .cloned()
                        .collect::<BTreeSet<_>>();
                    Hit {
                        id: work.id.clone(),
                        title: p.title.clone(),
                        authors: p.authors.iter().take(12).map(|a| a.name.clone()).collect(),
                        venue: p.venue.clone(),
                        subject: p.subject.clone(),
                        year: p.published_year,
                        kind: p.kind,
                        sources: work
                            .members
                            .iter()
                            .map(|m| m.receipt.provider)
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect(),
                        score,
                        lexical_score: scores[row],
                        citation_bonus,
                        recency_bonus,
                        retraction_penalty,
                        evidence: excerpts(work, &terms),
                        open_access: work.access().is_some(),
                        retracted: self.graph.retracted.contains(row),
                        versions: work.members.len(),
                        incoming: self.graph.incoming_citations[row],
                    }
                },
            )
            .collect();
        Ok(SearchResult {
            head: self.head.clone(),
            as_of: self.as_of,
            rank,
            total,
            offset,
            hits,
            suggestions,
            expansions,
        })
    }

    pub fn stats(&self) -> Stats {
        let (terms, postings_bytes) = self.segment.footprint();
        let mut result = Stats {
            head: self.head.clone(),
            as_of: self.as_of,
            works: self.catalog.works.len(),
            records: 0,
            with_authors: 0,
            with_venue: 0,
            with_year: 0,
            with_full_date: 0,
            with_abstract: 0,
            with_full_text: 0,
            with_open_access: 0,
            references_supplied: 0,
            distinct_citation_edges: 0,
            resolved_citation_edges: 0,
            terms,
            postings_bytes,
            by_subject: BTreeMap::new(),
            by_source: BTreeMap::new(),
        };
        for w in &self.catalog.works {
            let p = w.primary();
            result.records += w.members.len();
            result.with_authors += usize::from(!p.authors.is_empty());
            result.with_venue += usize::from(p.venue.is_some());
            result.with_year += usize::from(p.published_year.is_some());
            result.with_full_date += usize::from(p.published.is_some());
            result.with_abstract += usize::from(w.members.iter().any(|m| {
                m.record
                    .text
                    .as_ref()
                    .is_some_and(|t| t.kind == TextKind::Abstract)
            }));
            result.with_full_text += usize::from(w.members.iter().any(|m| {
                m.record
                    .text
                    .as_ref()
                    .is_some_and(|t| t.kind == TextKind::FullText)
            }));
            result.with_open_access += usize::from(w.access().is_some());
            result.references_supplied +=
                usize::from(w.members.iter().any(|m| m.record.references.is_some()));
            *result
                .by_subject
                .entry(p.subject.as_deref().unwrap_or("unknown").into())
                .or_default() += 1;
            for m in &w.members {
                *result
                    .by_source
                    .entry(m.receipt.provider.name().into())
                    .or_default() += 1;
            }
        }
        for e in self.graph.edges.iter().filter(|e| e.kind == "cites") {
            result.distinct_citation_edges += 1;
            result.resolved_citation_edges += usize::from(e.resolved);
        }
        result
    }
}

fn excerpts(work: &Work, terms: &BTreeSet<(String, Option<usize>)>) -> Vec<Evidence> {
    let mut result = Vec::new();
    if terms.is_empty() {
        return result;
    }
    for (field, values) in fields(work).into_iter().enumerate() {
        for value in values {
            if let Some(t) = tokens(value).into_iter().find(|t| {
                terms.iter().any(|(word, limit)| {
                    *word == t.term
                        && limit.is_none_or(|i| {
                            i == field
                                || i == TITLE && field == VARIANT
                                || i == FIELD_COUNT && field != TEXT
                        })
                })
            }) {
                let mut a = t.start.saturating_sub(70);
                let mut b = (t.end + 125).min(value.len());
                while !value.is_char_boundary(a) {
                    a += 1;
                }
                while !value.is_char_boundary(b) {
                    b -= 1;
                }
                result.push(Evidence {
                    field: FIELD_NAMES[field],
                    excerpt: value[a..b].to_owned(),
                    start: t.start - a,
                    end: t.end - a,
                });
                break;
            }
        }
    }
    result
}

pub fn bibtex(works: impl IntoIterator<Item = impl std::borrow::Borrow<Work>>) -> String {
    fn latex(input: &str) -> String {
        let mut result = String::new();
        for ch in input.chars() {
            match ch {
                '\\' => result.push_str(r"\textbackslash{}"),
                '{' => result.push_str(r"\{"),
                '}' => result.push_str(r"\}"),
                '~' => result.push_str(r"\textasciitilde{}"),
                '^' => result.push_str(r"\textasciicircum{}"),
                '&' | '%' | '$' | '#' | '_' => {
                    result.push('\\');
                    result.push(ch);
                }
                ch if ch.is_control() => result.push(' '),
                ch => result.push(ch),
            }
        }
        result
    }
    let mut items = BTreeMap::new();
    for value in works {
        let w = value.borrow();
        let p = w.primary();
        let mut fields = vec![("title", latex(&p.title))];
        if !p.authors.is_empty() {
            fields.push((
                "author",
                p.authors
                    .iter()
                    .map(|a| format!("{{{}}}", latex(&a.name)))
                    .collect::<Vec<_>>()
                    .join(" and "),
            ));
        }
        if let Some(y) = p.published_year {
            fields.push(("year", y.to_string()));
        }
        if let Some(v) = &p.venue {
            fields.push(("journal", latex(v)));
        }
        if let Some(id) = w.id.strip_prefix("doi:") {
            fields.push(("doi", latex(id)));
        }
        if let Some(url) = identity_url(&w.id) {
            fields.push(("url", latex(&url)));
        }
        let key = format!("loom{}", &sha256(w.id.as_bytes())[..16]);
        let kind = if p.venue.is_some() && p.kind != WorkKind::Preprint {
            "article"
        } else {
            "misc"
        };
        let body = fields
            .into_iter()
            .map(|(k, v)| format!("  {k} = {{{v}}}"))
            .collect::<Vec<_>>()
            .join(",\n");
        items.insert(
            w.id.as_str().to_owned(),
            format!("@{kind}{{{key},\n{body}\n}}\n"),
        );
    }
    items.into_values().collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod phrase_work_tests {
    use super::*;

    fn posting(values: Vec<u32>) -> Posting {
        let mut positions = std::array::from_fn(|_| Vec::new());
        positions[TITLE] = values;
        Posting { doc: 0, positions }
    }

    fn literal(postings: &[&Posting], field: usize) -> (bool, usize) {
        let mut visits = 0;
        for &start in &postings[0].positions[field] {
            visits += 1;
            if postings.iter().enumerate().skip(1).all(|(offset, p)| {
                start
                    .checked_add(offset as u32)
                    .is_some_and(|at| p.positions[field].binary_search(&at).is_ok())
            }) {
                return (true, visits);
            }
        }
        (false, visits)
    }

    #[test]
    fn rare_position_anchor_matches_literal_phrase_masks() {
        let inputs: Vec<_> = (0..16u32)
            .map(|mask| posting((0..4u32).filter(|&i| mask & (1 << i) != 0).collect()))
            .collect();
        let mut checked = 0;
        for a in &inputs {
            for b in &inputs {
                for c in &inputs {
                    let ps = [a, b, c];
                    assert_eq!(phrase_matches(&ps, TITLE).0, literal(&ps, TITLE).0);
                    assert!(!phrase_matches(&ps, TEXT).0);
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 4096);

        // Offset arithmetic must not wrap when the anchor occurs too early.
        let a = posting(vec![0, u32::MAX - 1, u32::MAX]);
        let b = posting(vec![0, u32::MAX]);
        let c = posting(vec![0]);
        assert!(!phrase_matches(&[&a, &b, &c], TITLE).0);
        assert!(phrase_matches(&[&a, &b], TITLE).0);
    }

    #[test]
    fn rare_late_word_reduces_candidate_position_visits() {
        let a = posting((0..4096).collect());
        let b = posting((1..4097).collect());
        let absent = posting(vec![10000, 20000]);
        let ps = [&a, &b, &absent];
        assert_eq!(literal(&ps, TITLE), (false, 4096));
        assert_eq!(phrase_matches(&ps, TITLE), (false, 2));

        let present = posting(vec![4097]);
        let ps = [&a, &b, &present];
        assert_eq!(literal(&ps, TITLE), (true, 4096));
        assert_eq!(phrase_matches(&ps, TITLE), (true, 1));
        println!("phrase starts: absent 4096 -> 2; late match 4096 -> 1");
    }
}
