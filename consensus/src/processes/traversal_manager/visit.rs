//! Classify a BFS vertex without changing the traversal budget or parent order.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Visit {
    Stop,
    Expand,
    EmitAndExpand,
}

#[inline]
pub(super) fn classify<T: Copy + Eq>(point: T, current: T, anticone_only: bool, ancestor: impl Fn(T, T) -> bool) -> Visit {
    // Reachability is reflexive. A strict descendant cannot also be in the past
    // of the point. During cold IBD most visits are descendants, so query the
    // fixed point first and avoid a future-cover lookup per visited block.
    if current == point {
        Visit::Stop
    } else if anticone_only && ancestor(point, current) {
        Visit::Expand
    } else if ancestor(current, point) {
        Visit::Stop
    } else {
        Visit::EmitAndExpand
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn cold_pruning_walk_matches_both_directions_on_every_five_vertex_dag() {
        // Every DAG admits a topological numbering. Enumerate all ten forward edges.
        for mask in 0..1024 {
            let mut past = [0u32; 5];
            let mut edge = 1;
            for i in 0..5 {
                past[i] = 1 << i;
                for j in 0..i {
                    if mask & edge != 0 {
                        past[i] |= past[j];
                    }
                    edge <<= 1;
                }
            }
            let before = |a: usize, b: usize| past[b] & (1 << a) != 0;
            for point in 0..5 {
                for current in 0..5 {
                    for only in [true, false] {
                        let expected = if before(current, point) {
                            Visit::Stop
                        } else if only && before(point, current) {
                            Visit::Expand
                        } else {
                            Visit::EmitAndExpand
                        };
                        let calls = Cell::new(0);
                        let actual = classify(point, current, only, |a, b| {
                            calls.set(calls.get() + 1);
                            before(a, b)
                        });
                        assert_eq!(actual, expected);
                        if expected == Visit::Expand {
                            assert_eq!(calls.get(), 1);
                        }
                    }
                }
            }
        }
    }
}
