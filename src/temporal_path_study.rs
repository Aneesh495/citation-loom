//! Exact finite chronological-path mathematics over invented integer labels.
//! No publication records, retrieval engine, or real citation data are used.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Event {
    pub tick: u8,
    pub from: u8,
    pub to: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StudyError {
    Domain,
}

/// A complete coefficient vector or a precise work bound, never partial mass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CountResult {
    Exact {
        coefficients: Vec<u128>,
        transitions: usize,
    },
    Unknown {
        required: usize,
    },
}

pub const MAX_EVENTS: usize = 96;
pub const MAX_HOPS: usize = 16;
pub const MAX_WORK: usize = MAX_EVENTS * MAX_HOPS;

fn validate(
    labels: u8,
    events: &[Event],
    source: u8,
    target: u8,
    hops: usize,
    budget: usize,
) -> Result<Vec<Event>, StudyError> {
    if !(2..=16).contains(&labels)
        || source >= labels
        || target >= labels
        || events.len() > MAX_EVENTS
        || hops > MAX_HOPS
        || budget > MAX_WORK
        || events
            .iter()
            .any(|e| e.tick > 63 || e.from >= labels || e.to >= labels || e.from == e.to)
    {
        return Err(StudyError::Domain);
    }
    let mut ordered = events.to_vec();
    ordered.sort_unstable();
    if ordered.windows(2).any(|w| w[0] == w[1]) {
        return Err(StudyError::Domain);
    }
    Ok(ordered)
}

/// Exact counts of chronological event sequences by hop count. Every used
/// event must be strictly later than the preceding one. Multiple updates at
/// the same tick read a frozen prior state, never each other's writes.
/// A sequence is an ordered subset of at most 96 distinct events, hence
/// coefficients are bounded by 2^96 and fit in u128.
pub fn chronological_counts(
    labels: u8,
    events: &[Event],
    source: u8,
    target: u8,
    hops: usize,
    budget: usize,
) -> Result<CountResult, StudyError> {
    let ordered = validate(labels, events, source, target, hops, budget)?;
    let required = ordered.len() * hops;
    if required > budget {
        return Ok(CountResult::Unknown { required });
    }
    let mut current = vec![vec![0_u128; hops + 1]; labels as usize];
    current[source as usize][0] = 1;
    let mut index = 0;
    while index < ordered.len() {
        let before = current.clone();
        let tick = ordered[index].tick;
        while index < ordered.len() && ordered[index].tick == tick {
            let e = ordered[index];
            for k in 0..hops {
                current[e.to as usize][k + 1] += before[e.from as usize][k];
            }
            index += 1;
        }
    }
    Ok(CountResult::Exact {
        coefficients: current[target as usize].clone(),
        transitions: required,
    })
}

// A suffix table at tick t contains every way to complete the remaining
// hop count from each label using only events at ticks >= t. Waiting is
// represented by copying the t+1 table once; an event reads t+1 only.
fn suffix_table(labels: u8, ordered: &[Event], target: u8, hops: usize) -> Vec<Vec<Vec<u128>>> {
    let mut table = vec![vec![vec![0_u128; hops + 1]; labels as usize]; 65];
    table[64][target as usize][0] = 1;
    for tick in (0..64).rev() {
        let (earlier, later) = table.split_at_mut(tick + 1);
        let next = &later[0];
        earlier[tick] = next.clone();
        for e in ordered.iter().filter(|e| e.tick as usize == tick) {
            for k in 1..=hops {
                earlier[tick][e.from as usize][k] += next[e.to as usize][k - 1];
            }
        }
    }
    table
}

/// Rank a complete fixed-hop chronological path in lexicographic event
/// order. A sequence not present in the exact family returns None.
pub fn rank_path(
    labels: u8,
    events: &[Event],
    source: u8,
    target: u8,
    path: &[Event],
) -> Result<Option<u128>, StudyError> {
    let ordered = validate(labels, events, source, target, path.len(), MAX_WORK)?;
    let table = suffix_table(labels, &ordered, target, path.len());
    let mut rank = 0;
    let mut label = source;
    let mut earliest = 0_u8;
    for (position, actual) in path.iter().enumerate() {
        if actual.from != label || actual.tick < earliest || ordered.binary_search(actual).is_err()
        {
            return Ok(None);
        }
        let remaining = path.len() - position - 1;
        for event in ordered.iter().take_while(|e| *e < actual) {
            if event.tick >= earliest && event.from == label {
                rank += table[event.tick as usize + 1][event.to as usize][remaining];
            }
        }
        label = actual.to;
        earliest = actual.tick + 1;
    }
    Ok((label == target).then_some(rank))
}

/// Inverse rank for fixed-hop sequences, without enumerating the family.
pub fn unrank_path(
    labels: u8,
    events: &[Event],
    source: u8,
    target: u8,
    hops: usize,
    mut rank: u128,
) -> Result<Option<Vec<Event>>, StudyError> {
    let ordered = validate(labels, events, source, target, hops, MAX_WORK)?;
    let table = suffix_table(labels, &ordered, target, hops);
    if rank >= table[0][source as usize][hops] {
        return Ok(None);
    }
    let mut result = Vec::with_capacity(hops);
    let mut label = source;
    let mut earliest = 0_u8;
    for remaining in (0..hops).rev() {
        let mut chosen = None;
        for event in ordered
            .iter()
            .filter(|e| e.tick >= earliest && e.from == label)
        {
            let mass = table[event.tick as usize + 1][event.to as usize][remaining];
            if rank < mass {
                chosen = Some(*event);
                break;
            }
            rank -= mass;
        }
        let e = chosen.ok_or(StudyError::Domain)?;
        result.push(e);
        label = e.to;
        earliest = e.tick + 1;
    }
    Ok(Some(result))
}

/// Per-event mass in the exact fixed-hop family, in canonical event order.
/// A path using an event has unique prefix/suffix split, and the two sets
/// of temporal events are disjoint. No path is double-counted for one event.
pub fn event_support(
    labels: u8,
    events: &[Event],
    source: u8,
    target: u8,
    hops: usize,
) -> Result<Vec<(Event, u128)>, StudyError> {
    let ordered = validate(labels, events, source, target, hops, MAX_WORK)?;
    let suffix = suffix_table(labels, &ordered, target, hops);
    let mut current = vec![vec![0_u128; hops + 1]; labels as usize];
    current[source as usize][0] = 1;
    let mut support = Vec::with_capacity(ordered.len());
    let mut index = 0;
    while index < ordered.len() {
        let before = current.clone();
        let tick = ordered[index].tick;
        while index < ordered.len() && ordered[index].tick == tick {
            let e = ordered[index];
            let mut mass = 0;
            for k in 0..hops {
                mass += before[e.from as usize][k]
                    * suffix[tick as usize + 1][e.to as usize][hops - 1 - k];
                current[e.to as usize][k + 1] += before[e.from as usize][k];
            }
            support.push((e, mass));
            index += 1;
        }
    }
    Ok(support)
}

/// A detached witness for a bounded synthetic fixed-hop event family.
/// Prefixes[t] counts paths using ticks < t; suffixes[t] counts completions
/// using ticks >= t. The fixed-hop support is a separate exact claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemporalCertificate {
    pub labels: u8,
    pub events: Vec<Event>,
    pub source: u8,
    pub target: u8,
    pub hops: usize,
    pub prefixes: Vec<Vec<Vec<u128>>>,
    pub suffixes: Vec<Vec<Vec<u128>>>,
    pub support: Vec<(Event, u128)>,
}

impl TemporalCertificate {
    pub fn produce(
        labels: u8,
        events: &[Event],
        source: u8,
        target: u8,
        hops: usize,
    ) -> Result<Self, StudyError> {
        let ordered = validate(labels, events, source, target, hops, MAX_WORK)?;
        let mut prefixes = vec![vec![vec![0_u128; hops + 1]; labels as usize]; 65];
        prefixes[0][source as usize][0] = 1;
        for tick in 0..64 {
            let (earlier, later) = prefixes.split_at_mut(tick + 1);
            let before = &earlier[tick];
            later[0] = before.clone();
            for e in ordered.iter().filter(|e| e.tick as usize == tick) {
                for k in 0..hops {
                    later[0][e.to as usize][k + 1] += before[e.from as usize][k];
                }
            }
        }
        let suffixes = suffix_table(labels, &ordered, target, hops);
        let support = event_support(labels, &ordered, source, target, hops)?;
        Ok(Self {
            labels,
            events: ordered,
            source,
            target,
            hops,
            prefixes,
            suffixes,
            support,
        })
    }

    /// Independently check the declared instance, canonical event ordering,
    /// both time-directed tables and every event-support claim. Never call
    /// the producer, count routine, suffix builder, or support generator.
    pub fn verify(&self) -> Result<Vec<u128>, StudyError> {
        let canonical = validate(
            self.labels,
            &self.events,
            self.source,
            self.target,
            self.hops,
            MAX_WORK,
        )?;
        let n = self.labels as usize;
        let width = self.hops + 1;
        if canonical != self.events || self.support.len() != self.events.len() {
            return Err(StudyError::Domain);
        }
        for table in [&self.prefixes, &self.suffixes] {
            if table.len() != 65
                || table
                    .iter()
                    .any(|stage| stage.len() != n || stage.iter().any(|row| row.len() != width))
            {
                return Err(StudyError::Domain);
            }
        }
        let mut begin = vec![vec![0_u128; width]; n];
        begin[self.source as usize][0] = 1;
        let mut end = vec![vec![0_u128; width]; n];
        end[self.target as usize][0] = 1;
        if self.prefixes[0] != begin || self.suffixes[64] != end {
            return Err(StudyError::Domain);
        }
        // Check all cells of one stage before considering it a predecessor.
        // Initial unit mass and verified transitions bound all arithmetic.
        for tick in 0..64 {
            for v in 0..n {
                for k in 0..width {
                    let mut expected = self.prefixes[tick][v][k];
                    if k > 0 {
                        for e in self
                            .events
                            .iter()
                            .filter(|e| e.tick as usize == tick && e.to as usize == v)
                        {
                            expected += self.prefixes[tick][e.from as usize][k - 1];
                        }
                    }
                    if self.prefixes[tick + 1][v][k] != expected {
                        return Err(StudyError::Domain);
                    }
                }
            }
        }
        for tick in (0..64).rev() {
            for v in 0..n {
                for k in 0..width {
                    let mut expected = self.suffixes[tick + 1][v][k];
                    if k > 0 {
                        for e in self
                            .events
                            .iter()
                            .filter(|e| e.tick as usize == tick && e.from as usize == v)
                        {
                            expected += self.suffixes[tick + 1][e.to as usize][k - 1];
                        }
                    }
                    if self.suffixes[tick][v][k] != expected {
                        return Err(StudyError::Domain);
                    }
                }
            }
        }
        for (event, (claimed_event, claimed_mass)) in self.events.iter().zip(&self.support) {
            let mut mass = 0;
            let tick = event.tick as usize;
            for k in 0..self.hops {
                mass += self.prefixes[tick][event.from as usize][k]
                    * self.suffixes[tick + 1][event.to as usize][self.hops - k - 1];
            }
            if event != claimed_event || mass != *claimed_mass {
                return Err(StudyError::Domain);
            }
        }
        let result = self.prefixes[64][self.target as usize].clone();
        if result != self.suffixes[0][self.source as usize]
            || self.support.iter().map(|(_, mass)| *mass).sum::<u128>()
                != result[self.hops] * self.hops as u128
        {
            return Err(StudyError::Domain);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn literal(events: &[Event], source: u8, target: u8, hops: usize) -> Vec<u128> {
        let mut ordered = events.to_vec();
        ordered.sort_unstable();
        let mut coefficients = vec![0; hops + 1];
        for mask in 0..(1_usize << ordered.len()) {
            let mut label = source;
            let mut tick = None;
            let mut length = 0;
            let mut valid = true;
            for (i, event) in ordered.iter().enumerate() {
                if mask & (1 << i) == 0 {
                    continue;
                }
                if event.from != label || tick.is_some_and(|prev| event.tick <= prev) {
                    valid = false;
                    break;
                }
                label = event.to;
                tick = Some(event.tick);
                length += 1;
            }
            if valid && label == target && length <= hops {
                coefficients[length] += 1;
            }
        }
        coefficients
    }

    #[test]
    fn every_small_temporal_graph_matches_literal_event_subsets() {
        let universe = [
            Event {
                tick: 0,
                from: 0,
                to: 1,
            },
            Event {
                tick: 0,
                from: 1,
                to: 2,
            },
            Event {
                tick: 0,
                from: 2,
                to: 0,
            },
            Event {
                tick: 1,
                from: 0,
                to: 2,
            },
            Event {
                tick: 1,
                from: 1,
                to: 0,
            },
            Event {
                tick: 2,
                from: 0,
                to: 1,
            },
            Event {
                tick: 2,
                from: 1,
                to: 2,
            },
            Event {
                tick: 2,
                from: 2,
                to: 0,
            },
        ];
        for mask in 0..256 {
            let mut events: Vec<Event> = universe
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, event)| *event)
                .collect();
            for source in 0..3 {
                for target in 0..3 {
                    let expected = literal(&events, source, target, 4);
                    assert_eq!(
                        chronological_counts(3, &events, source, target, 4, MAX_WORK).unwrap(),
                        CountResult::Exact {
                            coefficients: expected,
                            transitions: events.len() * 4
                        }
                    );
                    events.reverse();
                }
            }
        }
    }

    #[test]
    fn hard_temporal_count_and_exact_budget() {
        let mut events = Vec::new();
        for tick in 0..16 {
            for from in 0..3 {
                for to in 0..3 {
                    if from != to {
                        events.push(Event { tick, from, to });
                    }
                }
            }
        }
        let expected: Vec<u128> = (0..=16)
            .map(|k| {
                let mut choose = 1_u128;
                for i in 1..=k {
                    choose = choose * (17 - i) / i;
                }
                let walks = if k % 2 == 0 {
                    2_u128.pow(k as u32).div_ceil(3)
                } else {
                    (2_u128.pow(k as u32) - 2) / 3
                };
                choose * walks
            })
            .collect();
        assert_eq!(expected.iter().sum::<u128>(), 3_u128.pow(15));
        assert_eq!(expected[16], 21846);
        assert_eq!(
            chronological_counts(3, &events, 0, 0, 16, 1536).unwrap(),
            CountResult::Exact {
                coefficients: expected,
                transitions: 1536
            }
        );
        assert_eq!(
            chronological_counts(3, &events, 0, 0, 16, 1535).unwrap(),
            CountResult::Unknown { required: 1536 }
        );
    }

    #[test]
    fn same_tick_cannot_chain_and_invalid_domain_is_explicit() {
        let a = Event {
            tick: 0,
            from: 0,
            to: 1,
        };
        let b = Event {
            tick: 0,
            from: 1,
            to: 2,
        };
        assert_eq!(
            chronological_counts(3, &[a, b], 0, 2, 2, 4).unwrap(),
            CountResult::Exact {
                coefficients: vec![0, 0, 0],
                transitions: 4
            }
        );
        assert_eq!(
            chronological_counts(3, &[a], 0, 0, 0, 0).unwrap(),
            CountResult::Exact {
                coefficients: vec![1],
                transitions: 0
            }
        );
        assert!(chronological_counts(3, &[a, a], 0, 2, 2, 4).is_err());
        assert!(chronological_counts(3, &[Event { tick: 64, ..a }], 0, 2, 2, 4).is_err());
        assert!(chronological_counts(3, &[Event { from: 1, ..a }], 0, 2, 2, 4).is_err());
        assert!(chronological_counts(3, &[], 3, 2, 2, 4).is_err());
        assert!(chronological_counts(3, &[], 0, 2, 17, 4).is_err());
    }
    #[test]
    fn every_small_conditioned_ordinal_and_event_mass_matches_literal_subsets() {
        let universe = [
            Event {
                tick: 0,
                from: 0,
                to: 1,
            },
            Event {
                tick: 0,
                from: 1,
                to: 2,
            },
            Event {
                tick: 1,
                from: 0,
                to: 2,
            },
            Event {
                tick: 1,
                from: 1,
                to: 0,
            },
            Event {
                tick: 2,
                from: 0,
                to: 1,
            },
            Event {
                tick: 2,
                from: 2,
                to: 0,
            },
        ];
        for mask in 0..64 {
            let events: Vec<Event> = universe
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, e)| *e)
                .collect();
            for source in 0..3 {
                for target in 0..3 {
                    for hops in 0..=3 {
                        let mut paths = Vec::new();
                        for subset in 0..(1 << events.len()) {
                            let path: Vec<Event> = events
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| subset & (1 << i) != 0)
                                .map(|(_, e)| *e)
                                .collect();
                            if path.len() == hops
                                && path.first().map_or(source == target, |e| e.from == source)
                                && path.last().map_or(source == target, |e| e.to == target)
                                && path
                                    .windows(2)
                                    .all(|w| w[0].tick < w[1].tick && w[0].to == w[1].from)
                            {
                                paths.push(path);
                            }
                        }
                        paths.sort();
                        for (rank, path) in paths.iter().enumerate() {
                            assert_eq!(
                                rank_path(3, &events, source, target, path).unwrap(),
                                Some(rank as u128)
                            );
                            assert_eq!(
                                unrank_path(3, &events, source, target, hops, rank as u128)
                                    .unwrap(),
                                Some(path.clone())
                            );
                        }
                        assert_eq!(
                            unrank_path(3, &events, source, target, hops, paths.len() as u128)
                                .unwrap(),
                            None
                        );
                        let expected: Vec<_> = events
                            .iter()
                            .map(|e| (*e, paths.iter().filter(|p| p.contains(e)).count() as u128))
                            .collect();
                        assert_eq!(
                            event_support(3, &events, source, target, hops).unwrap(),
                            expected
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn hard_ordinal_and_support_conservation() {
        let mut events = Vec::new();
        for tick in 0..16 {
            for from in 0..3 {
                for to in 0..3 {
                    if from != to {
                        events.push(Event { tick, from, to });
                    }
                }
            }
        }
        let mass = 21846_u128;
        for rank in [0, 1, mass / 2, mass - 2, mass - 1] {
            let path = unrank_path(3, &events, 0, 0, 16, rank).unwrap().unwrap();
            assert_eq!(rank_path(3, &events, 0, 0, &path).unwrap(), Some(rank));
        }
        assert_eq!(unrank_path(3, &events, 0, 0, 16, mass).unwrap(), None);
        let support = event_support(3, &events, 0, 0, 16).unwrap();
        assert_eq!(
            support.iter().map(|(_, mass)| mass).sum::<u128>(),
            mass * 16
        );
        for tick in 0..16 {
            assert_eq!(
                support
                    .iter()
                    .filter(|(e, _)| e.tick == tick)
                    .map(|(_, m)| *m)
                    .sum::<u128>(),
                mass
            );
        }
        assert_eq!(
            support
                .iter()
                .find(|(e, _)| e.tick == 0 && e.from == 0 && e.to == 1)
                .unwrap()
                .1,
            10923
        );
        assert_eq!(
            support
                .iter()
                .find(|(e, _)| e.tick == 0 && e.from == 1 && e.to == 0)
                .unwrap()
                .1,
            0
        );
        let a = Event {
            tick: 0,
            from: 0,
            to: 1,
        };
        let b = Event {
            tick: 0,
            from: 1,
            to: 2,
        };
        assert_eq!(rank_path(3, &[a, b], 0, 2, &[a, b]).unwrap(), None);
    }
    #[test]
    fn detached_prefix_suffix_proof_agrees_with_literal_paths() {
        let universe = [
            Event {
                tick: 0,
                from: 0,
                to: 1,
            },
            Event {
                tick: 0,
                from: 1,
                to: 0,
            },
            Event {
                tick: 1,
                from: 1,
                to: 0,
            },
            Event {
                tick: 2,
                from: 0,
                to: 1,
            },
            Event {
                tick: 2,
                from: 1,
                to: 0,
            },
        ];
        for mask in 0..32 {
            let events: Vec<_> = universe
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, e)| *e)
                .collect();
            for source in 0..2 {
                for target in 0..2 {
                    let proof =
                        TemporalCertificate::produce(2, &events, source, target, 3).unwrap();
                    assert_eq!(proof.verify().unwrap(), literal(&events, source, target, 3));
                    // Direct enumeration of event subsets checks every time
                    // slice of both tables, not only terminal coefficients.
                    for tick in 0..=64 {
                        let before: Vec<_> =
                            events.iter().copied().filter(|e| e.tick < tick).collect();
                        let after: Vec<_> =
                            events.iter().copied().filter(|e| e.tick >= tick).collect();
                        for label in 0..2 {
                            assert_eq!(
                                proof.prefixes[tick as usize][label as usize],
                                literal(&before, source, label, 3)
                            );
                            assert_eq!(
                                proof.suffixes[tick as usize][label as usize],
                                literal(&after, label, target, 3)
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn detached_temporal_witness_rejects_inconsistent_claims() {
        let events = [
            Event {
                tick: 0,
                from: 0,
                to: 1,
            },
            Event {
                tick: 1,
                from: 1,
                to: 0,
            },
        ];
        let proof = TemporalCertificate::produce(2, &events, 0, 0, 2).unwrap();
        assert_eq!(proof.verify().unwrap(), vec![1, 0, 1]);
        let mut bad = proof.clone();
        bad.events.reverse();
        assert!(bad.verify().is_err());
        let mut bad = proof.clone();
        bad.prefixes[0][0][0] = 2;
        assert!(bad.verify().is_err());
        let mut bad = proof.clone();
        bad.prefixes[1][1][1] = u128::MAX;
        assert!(bad.verify().is_err());
        let mut bad = proof.clone();
        bad.suffixes[64][0][0] = 2;
        assert!(bad.verify().is_err());
        let mut bad = proof.clone();
        bad.suffixes[1][0][2] = u128::MAX;
        assert!(bad.verify().is_err());
        let mut bad = proof.clone();
        bad.prefixes[2].pop();
        assert!(bad.verify().is_err());
        let mut bad = proof.clone();
        bad.support[0].1 += 1;
        assert!(bad.verify().is_err());
        let mut bad = proof.clone();
        bad.support.pop();
        assert!(bad.verify().is_err());
    }
}
