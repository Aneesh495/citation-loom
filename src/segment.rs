use crate::identity::{normalized, Catalog, Work};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub const FIELD_COUNT: usize = 5;
pub const TITLE: usize = 0;
pub const VARIANT: usize = 1;
pub const TEXT: usize = 2;
pub const AUTHOR: usize = 3;
pub const VENUE: usize = 4;
pub const FIELD_NAMES: [&str; FIELD_COUNT] = ["title", "variant", "text", "author", "venue"];

pub struct Token {
    pub term: String,
    pub start: usize,
    pub end: usize,
    pub position: u32,
}

pub fn tokens(text: &str) -> Vec<Token> {
    tokenize(text).0
}

/// Queries must not silently omit an oversized source or normalized token.
/// Indexing retains its existing position-preserving skip behavior.
pub(crate) fn query_tokens(text: &str) -> Option<Vec<Token>> {
    let (tokens, oversized) = tokenize(text);
    (!oversized).then_some(tokens)
}

fn tokenize(text: &str) -> (Vec<Token>, bool) {
    let mut result = Vec::new();
    let mut oversized = false;
    let mut start = None;
    let mut position = 0;
    let mut finish = |i, start: &mut Option<usize>| {
        if let Some(begin) = start.take() {
            let term = normalized(&text[begin..i]);
            oversized |= i - begin > 96 || term.len() > 96;
            if !term.is_empty() && term.len() <= 96 {
                result.push(Token {
                    term,
                    start: begin,
                    end: i,
                    position,
                });
            }
            position += 1;
        }
    };
    for (i, ch) in text.char_indices() {
        if ch.is_alphanumeric()
            || (start.is_some() && unicode_normalization::char::is_combining_mark(ch))
        {
            start.get_or_insert(i);
        } else {
            finish(i, &mut start);
        }
    }
    finish(text.len(), &mut start);
    (result, oversized)
}

pub fn fields(work: &Work) -> [Vec<&str>; FIELD_COUNT] {
    let record = work.primary();
    let mut variants: Vec<_> = record.variants.iter().map(String::as_str).collect();
    for member in &work.members[1..] {
        if member.record.title != record.title && !variants.contains(&member.record.title.as_str())
        {
            variants.push(&member.record.title);
        }
    }
    [
        vec![&record.title],
        variants,
        work.licensed_text()
            .map(|text| vec![text.text.as_str()])
            .unwrap_or_default(),
        record.authors.iter().map(|a| a.name.as_str()).collect(),
        record.venue.iter().map(String::as_str).collect(),
    ]
}

fn put(bytes: &mut Vec<u8>, mut value: u32) {
    while value >= 128 {
        bytes.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
}

fn take(bytes: &mut &[u8]) -> Option<u32> {
    let mut value = 0;
    for shift in (0..=28).step_by(7) {
        let (&next, rest) = bytes.split_first()?;
        *bytes = rest;
        if shift == 28 && next > 15 {
            return None;
        }
        value |= (u32::from(next) & 0x7f) << shift;
        if next < 128 {
            return Some(value);
        }
    }
    None
}

#[derive(Debug)]
pub struct Posting {
    pub doc: usize,
    pub positions: [Vec<u32>; FIELD_COUNT],
}

struct Encoder {
    bytes: Vec<u8>,
    last: usize,
}

impl Encoder {
    fn append(&mut self, doc: usize, positions: &[Vec<u32>; FIELD_COUNT]) {
        put(&mut self.bytes, (doc - self.last) as u32);
        self.last = doc;
        let mask = positions
            .iter()
            .enumerate()
            .fold(0u8, |mask, (i, p)| mask | (u8::from(!p.is_empty()) << i));
        self.bytes.push(mask);
        for field in positions.iter().filter(|p| !p.is_empty()) {
            put(&mut self.bytes, field.len() as u32);
            let mut last = 0;
            for &position in field {
                put(&mut self.bytes, position - last);
                last = position;
            }
        }
    }
}

pub struct Postings<'a> {
    bytes: &'a [u8],
    doc: usize,
}

impl Iterator for Postings<'_> {
    type Item = Posting;

    fn next(&mut self) -> Option<Posting> {
        if self.bytes.is_empty() {
            return None;
        }
        self.doc += take(&mut self.bytes).expect("internal postings doc delta") as usize;
        let mask = self.bytes[0];
        self.bytes = &self.bytes[1..];
        let positions = std::array::from_fn(|i| {
            if mask & (1 << i) == 0 {
                return Vec::new();
            }
            let count = take(&mut self.bytes).expect("internal field count");
            let mut last = 0;
            (0..count)
                .map(|_| {
                    last += take(&mut self.bytes).expect("internal position delta");
                    last
                })
                .collect()
        });
        Some(Posting {
            doc: self.doc,
            positions,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct BitSet(Vec<u64>);

impl BitSet {
    pub fn full(count: usize) -> Self {
        let mut bits = vec![u64::MAX; count.div_ceil(64)];
        if count % 64 != 0 {
            *bits.last_mut().expect("partial word exists") = (1 << (count % 64)) - 1;
        }
        Self(bits)
    }

    pub fn empty(count: usize) -> Self {
        Self(vec![0; count.div_ceil(64)])
    }

    pub fn set(&mut self, row: usize) {
        self.0[row / 64] |= 1 << (row % 64);
    }

    pub fn contains(&self, row: usize) -> bool {
        self.0[row / 64] & (1 << (row % 64)) != 0
    }

    pub fn and(&mut self, rhs: &Self) {
        for (a, b) in self.0.iter_mut().zip(&rhs.0) {
            *a &= b;
        }
    }

    pub fn or(&mut self, rhs: &Self) {
        for (a, b) in self.0.iter_mut().zip(&rhs.0) {
            *a |= b;
        }
    }

    pub fn subtract(&mut self, rhs: &Self) {
        for (a, b) in self.0.iter_mut().zip(&rhs.0) {
            *a &= !b;
        }
    }

    pub fn rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(word, &value)| {
            let mut remaining = value;
            std::iter::from_fn(move || {
                if remaining == 0 {
                    None
                } else {
                    let next = remaining.trailing_zeros();
                    remaining &= remaining - 1;
                    Some(word * 64 + next as usize)
                }
            })
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct Segment {
    lexicon: BTreeMap<String, (usize, usize)>,
    bytes: Vec<u8>,
    pub lengths: Vec<[u32; FIELD_COUNT]>,
    pub averages: [f64; FIELD_COUNT],
    // Author and venue cardinality can approach corpus cardinality. Store sparse rows,
    // materializing only the bitsets used by the current request.
    pub facets: HashMap<String, Vec<usize>>,
}

fn index_work(
    work: &Work,
    doc: usize,
    encoders: &mut BTreeMap<String, Encoder>,
) -> [u32; FIELD_COUNT] {
    let mut terms: HashMap<String, [Vec<u32>; FIELD_COUNT]> = HashMap::new();
    let mut counts = [0; FIELD_COUNT];
    for (field, values) in fields(work).into_iter().enumerate() {
        let mut position = 0;
        for value in values {
            let mut next = position;
            for token in tokens(value) {
                let offset = position + token.position;
                terms.entry(token.term).or_default()[field].push(offset);
                next = offset + 1;
                counts[field] += 1;
            }
            // Separate authors and title variants so phrases cannot cross that boundary.
            position = next + 1;
        }
    }
    for (term, positions) in terms {
        encoders
            .entry(term)
            .or_insert_with(|| Encoder {
                bytes: Vec::new(),
                last: 0,
            })
            .append(doc, &positions);
    }
    counts
}

fn current_facets(catalog: &Catalog) -> HashMap<String, Vec<usize>> {
    let mut facets = HashMap::<String, Vec<usize>>::new();
    for (doc, work) in catalog.works.iter().enumerate() {
        let paper = work.primary();
        let mut add = |key: String| {
            let rows = facets.entry(key).or_default();
            if rows.last() != Some(&doc) {
                rows.push(doc);
            }
        };
        for member in &work.members {
            add(format!("source:{}", member.receipt.provider.name()));
            for author in &member.record.authors {
                add(format!("author:{}", normalized(&author.name)));
                if let Some(id) = &author.id {
                    add(format!("author:{}", normalized(id)));
                }
            }
            if let Some(venue) = &member.record.venue {
                add(format!("venue:{}", normalized(venue)));
            }
            if let Some(id) = &member.record.venue_id {
                add(format!("venue:{}", normalized(id)));
            }
            if let Some(subject) = &member.record.subject {
                add(format!("subject:{}", normalized(subject)));
            }
        }
        if work.access().is_some() {
            add("oa:true".into());
        } else {
            add("oa:false".into());
        }
        add(format!(
            "kind:{}",
            format!("{:?}", paper.kind).to_ascii_lowercase()
        ));
    }
    facets
}

struct PackedList<'a> {
    remaining: &'a [u8],
    last: usize,
}

struct PackedPosting<'a> {
    row: usize,
    fields: &'a [u8],
}

struct InvalidPosting;

impl<'a> PackedList<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            remaining: bytes,
            last: 0,
        }
    }

    fn read(&mut self) -> Result<Option<PackedPosting<'a>>, InvalidPosting> {
        if self.remaining.is_empty() {
            return Ok(None);
        }
        let delta = take(&mut self.remaining).ok_or(InvalidPosting)? as usize;
        self.last = self.last.checked_add(delta).ok_or(InvalidPosting)?;
        let frame = self.remaining;
        let (&mask, rest) = frame.split_first().ok_or(InvalidPosting)?;
        if mask == 0 || (mask >> FIELD_COUNT) != 0 {
            return Err(InvalidPosting);
        }
        self.remaining = rest;
        for _ in 0..mask.count_ones() {
            let count = take(&mut self.remaining).ok_or(InvalidPosting)? as usize;
            if count == 0 || count > self.remaining.len() {
                return Err(InvalidPosting);
            }
            for _ in 0..count {
                take(&mut self.remaining).ok_or(InvalidPosting)?;
            }
        }
        Ok(Some(PackedPosting {
            row: self.last,
            fields: &frame[..frame.len() - self.remaining.len()],
        }))
    }

    fn retained(
        &mut self,
        old_to_new: &[Option<usize>],
    ) -> Result<Option<PackedPosting<'a>>, InvalidPosting> {
        while let Some(posting) = self.read()? {
            if let Some(row) = *old_to_new.get(posting.row).ok_or(InvalidPosting)? {
                return Ok(Some(PackedPosting { row, ..posting }));
            }
        }
        Ok(None)
    }
}

fn merge_term(
    previous: &[u8],
    changed: &[u8],
    old_to_new: &[Option<usize>],
    bytes: &mut Vec<u8>,
) -> Result<(), InvalidPosting> {
    let mut previous = PackedList::new(previous);
    let mut changed = PackedList::new(changed);
    let mut old = previous.retained(old_to_new)?;
    let mut new = changed.read()?;
    let mut last = None;
    loop {
        let take_old = match (&old, &new) {
            (Some(a), Some(b)) => a.row < b.row,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => return Ok(()),
        };
        let next = if take_old {
            let item = old.take().ok_or(InvalidPosting)?;
            old = previous.retained(old_to_new)?;
            item
        } else {
            let item = new.take().ok_or(InvalidPosting)?;
            new = changed.read()?;
            item
        };
        if last.is_some_and(|row| row >= next.row) {
            return Err(InvalidPosting);
        }
        put(
            bytes,
            u32::try_from(next.row - last.unwrap_or(0)).map_err(|_| InvalidPosting)?,
        );
        bytes.extend_from_slice(next.fields);
        last = Some(next.row);
    }
}

impl Segment {
    pub fn build(catalog: &Catalog) -> Self {
        let mut encoders = BTreeMap::new();
        let lengths = catalog
            .works
            .iter()
            .enumerate()
            .map(|(row, work)| index_work(work, row, &mut encoders))
            .collect();
        let mut bytes = Vec::new();
        let mut lexicon = BTreeMap::new();
        for (term, encoder) in encoders {
            let start = bytes.len();
            bytes.extend(encoder.bytes);
            lexicon.insert(term, (start, bytes.len()));
        }
        Self::assemble(catalog, lexicon, bytes, lengths)
    }

    fn assemble(
        catalog: &Catalog,
        lexicon: BTreeMap<String, (usize, usize)>,
        bytes: Vec<u8>,
        lengths: Vec<[u32; FIELD_COUNT]>,
    ) -> Self {
        let mut totals = [0u64; FIELD_COUNT];
        for length in &lengths {
            for (total, count) in totals.iter_mut().zip(length) {
                *total += u64::from(*count);
            }
        }
        let averages = totals.map(|total| (total as f64 / lengths.len().max(1) as f64).max(1.0));
        Self {
            lexicon,
            bytes,
            lengths,
            averages,
            facets: current_facets(catalog),
        }
    }

    /// Reuse packed field frames for works whose searchable projection survived unchanged.
    /// The merged index uses the current catalog's ordered ordinals and normal query format.
    pub(crate) fn refresh(
        &self,
        old_catalog: &Catalog,
        catalog: &Catalog,
    ) -> Option<(Self, usize)> {
        let mut old_to_new = vec![None; old_catalog.works.len()];
        let mut lengths = vec![None; catalog.works.len()];
        let mut old = old_catalog.works.iter().enumerate().peekable();
        let mut reused = 0;
        for (row, work) in catalog.works.iter().enumerate() {
            while old.peek().is_some_and(|(_, item)| item.id < work.id) {
                old.next();
            }
            if let Some(&(old_row, old_work)) = old.peek() {
                if old_work.id == work.id && fields(old_work) == fields(work) {
                    old_to_new[old_row] = Some(row);
                    lengths[row] = Some(self.lengths[old_row]);
                    reused += 1;
                }
            }
        }
        if reused == 0
            || reused < catalog.works.len().div_ceil(2)
            || reused < old_catalog.works.len().div_ceil(2)
        {
            return None;
        }
        let identity_rows = old_to_new
            .iter()
            .enumerate()
            .all(|(row, mapped)| *mapped == Some(row));
        let mut changed = BTreeMap::new();
        let lengths = lengths
            .into_iter()
            .zip(&catalog.works)
            .enumerate()
            .map(|(row, (known, work))| {
                known.unwrap_or_else(|| index_work(work, row, &mut changed))
            })
            .collect();
        let terms: std::collections::BTreeSet<_> =
            self.lexicon.keys().chain(changed.keys()).collect();
        let mut bytes = Vec::with_capacity(self.bytes.len());
        let mut lexicon = BTreeMap::new();
        for term in terms {
            let previous = self
                .lexicon
                .get(term)
                .map_or(&[][..], |&(start, end)| &self.bytes[start..end]);
            let delta = changed
                .get(term)
                .map_or(&[][..], |entry| entry.bytes.as_slice());
            let start = bytes.len();
            if identity_rows && delta.is_empty() {
                bytes.extend_from_slice(previous);
            } else {
                merge_term(previous, delta, &old_to_new, &mut bytes).ok()?;
            }
            if bytes.len() != start {
                lexicon.insert(term.clone(), (start, bytes.len()));
            }
        }
        Some((Self::assemble(catalog, lexicon, bytes, lengths), reused))
    }

    pub fn postings(&self, term: &str) -> Postings<'_> {
        let bytes = self
            .lexicon
            .get(term)
            .map_or(&[][..], |&(start, end)| &self.bytes[start..end]);
        Postings { bytes, doc: 0 }
    }

    pub fn contains(&self, term: &str) -> bool {
        self.lexicon.contains_key(term)
    }

    pub fn nearby(&self, term: &str) -> Vec<String> {
        let Some(first) = term.chars().next() else {
            return Vec::new();
        };
        if !(4..=32).contains(&term.chars().count()) {
            return Vec::new();
        }
        self.lexicon
            .range(first.to_string()..)
            .take_while(|(key, _)| key.starts_with(first))
            .take(12_000)
            .filter_map(|(key, _)| edit_one(term, key).then_some(key.clone()))
            .take(5)
            .collect()
    }

    pub(crate) fn matches_catalog(&self, count: usize) -> bool {
        self.lengths.len() == count
            && self
                .lexicon
                .values()
                .all(|&(start, end)| start < end && end <= self.bytes.len())
            && self
                .facets
                .values()
                .all(|documents| documents.last().is_some_and(|&row| row < count))
    }

    pub fn footprint(&self) -> (usize, usize) {
        (self.lexicon.len(), self.bytes.len())
    }
}

fn edit_one(a: &str, b: &str) -> bool {
    if a == b {
        return false;
    }
    let a: Vec<_> = a.chars().collect();
    let b: Vec<_> = b.chars().collect();
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let at = a
        .iter()
        .zip(&b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => a[at..] == b[at + 1..],
        std::cmp::Ordering::Greater => a[at + 1..] == b[at..],
        std::cmp::Ordering::Equal => {
            a[at + 1..] == b[at + 1..]
                || at + 1 < a.len()
                    && a[at] == b[at + 1]
                    && a[at + 1] == b[at]
                    && a[at + 2..] == b[at + 2..]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_positions_round_trip_across_varint_boundaries() {
        let mut encoder = Encoder {
            bytes: Vec::new(),
            last: 0,
        };
        let positions = [vec![0, 137, 799], vec![], vec![3], vec![], vec![]];
        encoder.append(0, &positions);
        encoder.append(30_001, &positions);
        let decoded: Vec<_> = (Postings {
            bytes: &encoder.bytes,
            doc: 0,
        })
        .collect();
        assert_eq!(
            decoded.iter().map(|p| p.doc).collect::<Vec<_>>(),
            [0, 30_001]
        );
        assert_eq!(decoded[1].positions, positions);
    }
}
