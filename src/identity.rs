use crate::model::*;
use crate::store::{Decision, View};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

pub fn normalized(s: &str) -> String {
    let mut result = String::new();
    let mut gap = false;
    for ch in s
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
    {
        if ch.is_alphanumeric() {
            if gap && !result.is_empty() {
                result.push(' ');
            }
            result.push(ch);
            gap = false;
        } else {
            gap = true;
        }
    }
    result
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub left: String,
    pub right: String,
    pub confidence: f64,
    pub signals: Vec<String>,
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Member {
    pub key: String,
    pub record: Record,
    pub receipt: Receipt,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Work {
    pub id: String,
    pub members: Vec<Member>,
}

impl Work {
    pub fn primary(&self) -> &Record {
        &self.members[0].record
    }

    pub fn access(&self) -> Option<&Access> {
        self.members.iter().find_map(|m| m.record.access.as_ref())
    }

    pub fn licensed_text(&self) -> Option<&LicensedText> {
        self.members.iter().find_map(|m| m.record.text.as_ref())
    }
}

fn aliases(member: &Member) -> impl Iterator<Item = &str> {
    std::iter::once(member.key.as_str()).chain(member.record.aliases.iter().map(String::as_str))
}

fn bins(member: &Member) -> impl Iterator<Item = String> + '_ {
    aliases(member).map(|id| {
        if id.starts_with("arxiv:") && member.record.kind == WorkKind::Preprint {
            arxiv_group(id).to_owned()
        } else {
            id.to_owned()
        }
    })
}

fn blocked(left: &Member, right: &Member) -> Option<&'static str> {
    use WorkKind::*;
    match (left.record.kind, right.record.kind) {
        (Correction, Correction) | (Retraction, Retraction) | (Preprint, Preprint) => {}
        (Correction | Retraction | Preprint, _) | (_, Correction | Retraction | Preprint) => {
            return Some("incompatible work kinds");
        }
        _ => {}
    }
    let mut dois = aliases(left)
        .chain(aliases(right))
        .filter(|id| id.starts_with("doi:"));
    if let Some(first) = dois.next() {
        if dois.any(|doi| first != doi) {
            return Some("distinct DOI assertions");
        }
    }
    None
}

fn pair(left: &Member, right: &Member, strong: bool) -> Candidate {
    let ltitle = normalized(&left.record.title);
    let rtitle = normalized(&right.record.title);
    let lwords = ltitle.split_whitespace().collect::<BTreeSet<_>>();
    let rwords = rtitle.split_whitespace().collect::<BTreeSet<_>>();
    let similarity =
        lwords.intersection(&rwords).count() as f64 / lwords.union(&rwords).count().max(1) as f64;
    let mut log_odds = -4.0 + 4.0 * similarity;
    let mut signals = Vec::new();
    if strong {
        log_odds += 8.0;
        signals.push("shared persistent identifier".into());
    }
    if similarity >= 0.8 {
        signals.push("high title token overlap".into());
    }
    let same_author = left
        .record
        .authors
        .first()
        .zip(right.record.authors.first())
        .is_some_and(|(a, b)| {
            let left_id = a.id.as_deref().map(str::trim).filter(|id| !id.is_empty());
            let right_id = b.id.as_deref().map(str::trim).filter(|id| !id.is_empty());
            match (left_id, right_id) {
                (Some(left), Some(right)) => left == right,
                _ => {
                    let left = normalized(&a.name);
                    !left.is_empty() && left == normalized(&b.name)
                }
            }
        });
    if same_author {
        log_odds += 1.8;
        signals.push("matching first author".into());
    }
    if left
        .record
        .published_year
        .zip(right.record.published_year)
        .is_some_and(|(a, b)| a.abs_diff(b) <= 1)
    {
        log_odds += 0.8;
        signals.push("publication years within one year".into());
    }
    let blocked = blocked(left, right);
    Candidate {
        left: left.key.clone(),
        right: right.key.clone(),
        confidence: if blocked.is_some() {
            0.0
        } else {
            1.0 / (1.0 + (-log_odds).exp())
        },
        signals,
        blocked: blocked.map(str::to_owned),
    }
}

fn preferred(member: &Member) -> (u8, u32, Option<Date>) {
    let provider = match member.receipt.provider {
        Provider::Synthetic | Provider::Crossref | Provider::Arxiv => 4,
        Provider::Pmc => 3,
        Provider::Litsearch => 1,
        Provider::Openalex => 2,
    };
    let version = if member.key.starts_with("arxiv:") {
        member
            .key
            .strip_prefix(arxiv_group(&member.key))
            .and_then(|v| v.strip_prefix('v'))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    } else {
        0
    };
    (provider, version, member.receipt.effective_at)
}

struct Clusters {
    parent: Vec<usize>,
    groups: Vec<Vec<usize>>,
}

impl Clusters {
    fn new(count: usize) -> Self {
        Self {
            parent: (0..count).collect(),
            groups: (0..count).map(|i| vec![i]).collect(),
        }
    }

    fn root(&self, mut i: usize) -> usize {
        while self.parent[i] != i {
            i = self.parent[i];
        }
        i
    }

    fn merge(
        &mut self,
        left: usize,
        right: usize,
        members: &[Member],
        split: &BTreeSet<(usize, usize)>,
    ) -> std::result::Result<(), &'static str> {
        let (a, b) = (self.root(left), self.root(right));
        if a == b {
            return Ok(());
        }
        if self.groups[a].len() + self.groups[b].len() > 64 {
            return Err("cluster exceeds 64 source records");
        }
        for &x in &self.groups[a] {
            for &y in &self.groups[b] {
                if split.contains(&(x.min(y), x.max(y))) {
                    return Err("reviewed split");
                }
                if let Some(reason) = blocked(&members[x], &members[y]) {
                    return Err(reason);
                }
            }
        }
        let (keep, drop) = if self.groups[a].len() >= self.groups[b].len() {
            (a, b)
        } else {
            (b, a)
        };
        self.parent[drop] = keep;
        let absorbed = std::mem::take(&mut self.groups[drop]);
        self.groups[keep].extend(absorbed);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Catalog {
    pub works: Vec<Work>,
    pub aliases: HashMap<String, usize>,
    pub conflicts: Vec<Candidate>,
}

impl Catalog {
    pub fn from_view(view: View) -> Self {
        let members: Vec<_> = view
            .events
            .into_iter()
            .filter_map(|event| {
                let Operation::Upsert(record) = event.operation else {
                    return None;
                };
                Some(Member {
                    key: event.key,
                    record: *record,
                    receipt: event.receipt,
                })
            })
            .collect();
        let keys: HashMap<_, _> = members
            .iter()
            .enumerate()
            .map(|(i, m)| (m.key.as_str(), i))
            .collect();
        let mut clusters = Clusters::new(members.len());
        let mut conflicts = Vec::new();
        let mut split = BTreeSet::new();
        let mut merges = Vec::new();
        for review in view.reviews {
            if let Some((&a, &b)) = keys
                .get(review.left.as_str())
                .zip(keys.get(review.right.as_str()))
            {
                match review.decision {
                    Decision::Split => {
                        split.insert((a.min(b), a.max(b)));
                    }
                    Decision::Merge => merges.push((a, b)),
                }
            }
        }
        for (a, b) in merges {
            if let Err(reason) = clusters.merge(a, b, &members, &split) {
                if conflicts.len() < 1_000 {
                    let mut conflict = pair(&members[a], &members[b], false);
                    conflict.blocked = Some(reason.into());
                    conflict.confidence = 0.0;
                    conflicts.push(conflict);
                }
            }
        }
        drop(keys);
        // Singleton identifiers need no bucket allocation.
        let mut first = BTreeMap::new();
        let mut collisions = BTreeMap::<String, Vec<usize>>::new();
        for (row, member) in members.iter().enumerate() {
            for id in bins(member).collect::<BTreeSet<_>>() {
                if let Some(&a) = first.get(&id) {
                    let rows = collisions.entry(id).or_insert_with(|| vec![a]);
                    if rows.len() < 128 {
                        rows.push(row);
                    }
                } else {
                    first.insert(id, row);
                }
            }
        }
        drop(first);
        for rows in collisions.values() {
            for (i, &a) in rows.iter().enumerate() {
                for &b in rows.iter().skip(i + 1) {
                    if clusters.root(a) == clusters.root(b) {
                        continue;
                    }
                    if let Err(reason) = clusters.merge(a, b, &members, &split) {
                        if conflicts.len() < 1_000 {
                            let mut conflict = pair(&members[a], &members[b], true);
                            conflict.blocked = Some(reason.into());
                            conflict.confidence = 0.0;
                            conflicts.push(conflict);
                        }
                    }
                }
            }
        }
        let mut owned: Vec<_> = members.into_iter().map(Some).collect();
        let mut works: Vec<_> = clusters
            .groups
            .into_iter()
            .filter(|ids| !ids.is_empty())
            .map(|ids| {
                let mut members: Vec<_> = ids
                    .into_iter()
                    .map(|i| owned[i].take().expect("disjoint groups"))
                    .collect();
                members.sort_by(|a, b| {
                    preferred(b)
                        .cmp(&preferred(a))
                        .then_with(|| a.key.cmp(&b.key))
                });
                let id = members
                    .iter()
                    .flat_map(bins)
                    .min_by(|a, b| {
                        let priority = |id: &str| {
                            if id.starts_with("doi:") {
                                0
                            } else if id.starts_with("arxiv:") {
                                1
                            } else {
                                2
                            }
                        };
                        priority(a).cmp(&priority(b)).then_with(|| a.cmp(b))
                    })
                    .expect("source key is always present");
                Work { id, members }
            })
            .collect();
        // If a split left multiple claims to one alias, give ambiguous groups distinct source identities.
        let mut counts = HashMap::new();
        for work in &works {
            *counts.entry(work.id.clone()).or_insert(0usize) += 1;
        }
        for work in &mut works {
            if counts[&work.id] > 1 {
                work.id = work.members[0].key.clone();
            }
        }
        works.sort_by(|a, b| a.id.cmp(&b.id));
        let mut candidates = HashMap::new();
        for (i, work) in works.iter().enumerate() {
            for id in work
                .members
                .iter()
                .flat_map(|m| aliases(m).map(str::to_owned).chain(bins(m)))
            {
                candidates
                    .entry(id)
                    .and_modify(|row| {
                        if *row != Some(i) {
                            *row = None;
                        }
                    })
                    .or_insert(Some(i));
            }
        }
        let mut aliases: HashMap<_, _> = candidates
            .into_iter()
            .filter_map(|(id, row)| Some((id, row?)))
            .collect();
        for (i, work) in works.iter().enumerate() {
            aliases.insert(work.id.clone(), i);
        }
        for (i, work) in works.iter().enumerate() {
            for m in &work.members {
                aliases.insert(m.key.clone(), i);
            }
        }
        Self {
            works,
            aliases,
            conflicts,
        }
    }

    pub fn candidates(&self, id: &str) -> Result<Vec<Candidate>> {
        let ix = self
            .aliases
            .get(id)
            .ok_or_else(|| Error::Missing(id.into()))?;
        let left = self.works[*ix]
            .members
            .iter()
            .find(|m| m.key == id)
            .unwrap_or(&self.works[*ix].members[0]);
        let strong: BTreeSet<_> = bins(left).collect();
        let mut results: Vec<_> = self
            .works
            .iter()
            .flat_map(|w| &w.members)
            .filter(|right| right.key != left.key)
            .map(|right| {
                let shared = bins(right).any(|id| strong.contains(&id));
                pair(left, right, shared)
            })
            .filter(|item| item.confidence >= 0.35 || !item.signals.is_empty())
            .collect();
        results.sort_by(|a, b| {
            b.confidence
                .total_cmp(&a.confidence)
                .then_with(|| a.right.cmp(&b.right))
        });
        results.truncate(30);
        Ok(results)
    }

    pub fn validate_merge(&self, left: &str, right: &str) -> Result<()> {
        let a = self
            .aliases
            .get(left)
            .ok_or_else(|| Error::Missing(left.into()))?;
        let b = self
            .aliases
            .get(right)
            .ok_or_else(|| Error::Missing(right.into()))?;
        if a != b {
            for x in &self.works[*a].members {
                for y in &self.works[*b].members {
                    if let Some(reason) = blocked(x, y) {
                        return Err(Error::Conflict(reason.into()));
                    }
                }
            }
        }
        Ok(())
    }
}
