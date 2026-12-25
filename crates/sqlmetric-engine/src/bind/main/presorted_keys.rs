//! `presorted_keys`: the keys PostgreSQL 17 sorts an aggregation's input rows by before its aggregates with `DISTINCT` or `ORDER BY` read them.

use crate::bind::_helpers::relations::presort::{aggregate_keys, presortable, stable};
use crate::bind::models::{Aggregate, Bound, SortKey};

/// The keys PostgreSQL 17 sorts an aggregation's input rows by, as `adjust_group_pathkeys_for_groupagg` picks them: the first aggregate's with `DISTINCT` or `ORDER BY`, replaced by a later one's that extend them and kept for each later one they extend, a key matching another by its expression, direction and NULLs' place, then the same over the aggregates left, the set that suits the most aggregates kept; an aggregate with a volatile key sorts its own rows. Every aggregate then reads its rows in that order, as PostgreSQL never hashes such an aggregation; the executor sorts them when the aggregation runs, so an aggregate an outer query does not read, which PostgreSQL drops before it plans, sorts nothing.
pub(crate) fn presorted_keys(aggregates: &[Aggregate]) -> Vec<(Bound, SortKey)> {
    let same = |(left, left_key): &(Bound, SortKey), (right, right_key): &(Bound, SortKey)| {
        left == right
            && left_key.descending == right_key.descending
            && left_key.nulls_first == right_key.nulls_first
            && left_key.comparison.less == right_key.comparison.less
    };
    let extends = |longer: &[(Bound, SortKey)], shorter: &[(Bound, SortKey)]| {
        longer.len() >= shorter.len()
            && longer
                .iter()
                .zip(shorter)
                .all(|(long, short)| same(long, short))
    };
    let mut left: Vec<Vec<(Bound, SortKey)>> = aggregates
        .iter()
        .filter(|aggregate| presortable(aggregate))
        .map(aggregate_keys)
        .filter(|keys| stable(keys))
        .collect();
    let (mut best, mut most): (Vec<(Bound, SortKey)>, usize) = (Vec::new(), 0);
    while left.len() > most {
        let mut current: Vec<(Bound, SortKey)> = left[0].clone();
        let mut suited: Vec<bool> = vec![false; left.len()];
        for (index, keys) in left.iter().enumerate() {
            if extends(keys, &current) {
                current = keys.clone();
                suited[index] = true;
            } else if extends(&current, keys) {
                suited[index] = true;
            }
        }
        let count: usize = suited.iter().filter(|each| **each).count();
        let mut place = 0;
        left.retain(|_| {
            place += 1;
            !suited[place - 1]
        });
        if count > most {
            (best, most) = (current, count);
        }
    }
    best
}
