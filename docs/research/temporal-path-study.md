# Finite chronological-path study

A standalone Rust mathematical model of artificial integer labels and
directed integer-timed events. It contains no articles, citation graph
records, retrieval queries, or actual publication histories. It does not
change the existing retrieval or citation-trail engine.

A chronological path is an ordered event subset in which each event starts
at the current label and its tick is strictly greater than the preceding
event's tick. Labels may recur at later times. A path can wait at any label,
and the empty event sequence is counted exactly once when source equals
target. We count event sequences, not just vertex sequences.

The bounded model has 2–16 labels, unique event triples, ticks 0–63, at most
96 events and at most 16 hops. Every count is bounded by 2^96, hence exact
u128. Sort events canonically by (tick,from,to). The coefficient for label
v and hop count k is a dynamic table: at every tick read a frozen prior
table and accumulate each edge to its target at k+1. Waiting requires no
extra multiplicity. A same-tick chain is intentionally impossible.

Work is the number of event-hop cells (events times maximum hops), even
when an input coefficient is zero. A too-small work budget returns the
exact required work and no partial coefficient vector. Tests compare
every one of 256 small event families across all nine source/target pairs
with literal enumeration of event subsets. A complete directed
three-label graph at each of 16 ticks yields an independent closed-form
coefficient: choose(16,k) times (2^k+2(-1)^k)/3 when source equals target.
Total mass is 3^15 and the maximum work is 1,536 cells.

## Ordinals and exact event support

For the fixed-hop family, construct a suffix count table indexed by earliest
permitted tick, current label, and remaining hops. Waiting copies the next
tick exactly once; taking an event reads the next tick's destination cell.
Lexicographic rank sums suffix masses of earlier eligible next events.
Unranking subtracts entire branch masses and never enumerates the family.
An invalid path or first rank outside the exact count returns no value.

For each event, multiply the prefix mass reaching its source before the
tick by the corresponding suffix mass from its destination after the tick,
summing over all hop splits. The sum of all event support counts equals
hop count times total path mass. Every temporal split uses disjoint event
sets, so the exact u128 bound remains valid.

The literal small-case suite enumerates all 64 subgraphs of a six-event
universe across nine source/target choices and four conditioned lengths.
It verifies every accepted ordinal, the first nonexistent ordinal, and
each event's incidence count. The hard 96-event family checks first,
middle and final ranks and the exact support conservation law.

## Detached bidirectional witness

The witness records the canonical declared integer events, every prefix
and suffix table at all 65 tick boundaries, and each event's fixed-length
support. The verifier separately checks every recurrence by gathering
incoming or outgoing edges for each cell, not replaying the producer's
write loops. Only completely checked layers become recurrence premises,
with the unit empty-path boundary establishing the exact integer bound.
The verifier also requires forward/backward terminal agreement and
fixed-hop support conservation. Altered event order, missing rows, false
mass at either boundary/intermediate stage, and altered support are
independently rejected by the permanent synthetic test.

Every individual prefix and suffix coefficient is compared to independent
literal event-subset enumeration on the bounded control family.


## Standalone exact offline interface

The native Rust entry point imports only the isolated mathematical module.
It neither reads a citation database nor invokes retrieval or a network.

```sh
rustc --edition=2021 study/temporal-path/main.rs -o temporal-study
./temporal-study count 2 0 0 2 4 0:0:1,1:1:0
./temporal-study unrank 2 0 0 2 0 0:0:1,1:1:0
./temporal-study certify 2 0 0 2 0:0:1,1:1:0 > witness.txt
./temporal-study verify < witness.txt
```

The event list is a comma-separated sequence of `tick:from:to` triples,
or `-` for an empty list. Counts report either exact transition work and
the polynomial, or the required work with no partial mass. Rank and unrank
return `none` outside the fixed-hop family. Support reports each canonical
event and its exact incidence mass.

The detached single-instance text witness records the canonical event list,
both 65-stage coefficient tables and every event support row. Verification
checks finite byte and dimension limits, exact canonical encoding and all
native recurrences before returning a polynomial.

```sh
python3 study/temporal-path/package.py temporal-path-study.zip
python3 study/temporal-path/acceptance.py
```

The source ZIP uses an explicit file list, fixed timestamps and permissions,
and deterministic order. Two builds under the same compressor must match.
Acceptance verifies the archive contents, compiles and executes the native
study in source and extracted directories, and compares 128 literal
populations, 39 ordinal inverses and all event-support rows per environment.
Malformed and modified receipts, duplicates, and insufficient budgets are
negative controls. This is an isolated source acceptance gate, not a claim
about real citation records or a published release.

The hard CLI acceptance also checks the 96-event family against a closed
three-symbol adjacency formula, all 96 event support values, and five
large-family ordinal inverses in both source and relocated environments.
