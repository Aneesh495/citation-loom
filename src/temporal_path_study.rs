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
}
