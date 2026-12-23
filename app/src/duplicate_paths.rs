//! Advisory comparison in design coordinates, before overlap or repeated passes.
//! Keep the entire quantized path so a hash collision cannot trigger a warning.

use crate::doc::Contour;
use cameo5a::job;
use std::collections::HashSet;

type Point = (i64, i64);

#[derive(Default)]
pub(super) struct Seen(HashSet<Box<[Point]>>);

impl Seen {
    /// Returns false only for a repeat of a previous non-degenerate contour.
    pub(super) fn insert(&mut self, path: &Contour) -> bool {
        let (feed, carriage) = job::Mat::M12x24.area_su();
        let mut points = Vec::with_capacity(path.len());
        for &(x, y) in path {
            let p = job::su((x, y));
            if !x.is_finite()
                || !y.is_finite()
                || !(0..=feed).contains(&p.0)
                || !(0..=carriage).contains(&p.1)
            {
                return true;
            }
            if points.last() != Some(&p) {
                points.push(p);
            }
        }
        if points.len() < 2 {
            return true;
        }
        if points.first() == points.last() {
            points.pop();
            // With adjacent duplicates removed the first two vertices are
            // distinct. Ignore collapsed loops, including back-and-forth lines.
            let (a, b) = points[0];
            let (c, d) = points[1];
            if points
                .iter()
                .all(|&(x, y)| (x - a) * (d - b) == (y - b) * (c - a))
            {
                return true;
            }
            let mut reversed: Vec<_> = points.iter().rev().copied().collect();
            rotate_to_minimum(&mut points);
            rotate_to_minimum(&mut reversed);
            points = points.min(reversed);
            // Retain closure to distinguish the open path with the same vertices.
            points.push(points[0]);
        } else if points.first() > points.last() {
            points.reverse();
        }
        self.0.insert(points.into_boxed_slice())
    }
}

/// Linear-time least rotation, including contours that revisit their minimum.
/// At a mismatch after k equal points, the losing start and its next k starts
/// all lose to the corresponding starts on the other side.
fn rotate_to_minimum(points: &mut [Point]) {
    let n = points.len();
    let (mut i, mut j, mut k) = (0, 1, 0);
    while i < n && j < n && k < n {
        let a = points[(i + k) % n];
        let b = points[(j + k) % n];
        if a == b {
            k += 1;
            continue;
        }
        if a > b {
            i += k + 1;
            if i == j {
                i += 1;
            }
        } else {
            j += k + 1;
            if i == j {
                j += 1;
            }
        }
        k = 0;
    }
    points.rotate_left(i.min(j));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_open_paths_match_at_cutter_precision_only() {
        let mut seen = Seen::default();
        assert!(seen.insert(&vec![(1., 2.), (4., 6.), (8., 9.)]));
        assert!(!seen.insert(&vec![(8., 9.), (4., 6.01), (4., 6.), (1.01, 2.)]));
        assert!(seen.insert(&vec![(8., 9.), (4., 6.03), (1., 2.)]));
        assert!(seen.insert(&vec![(1., 2.), (8., 9.)]));
        assert!(seen.insert(&vec![(4., 6.), (8., 9.), (1., 2.)]));
    }

    #[test]
    fn loops_match_at_every_start_in_either_direction_even_with_revisited_vertices() {
        let mut seen = Seen::default();
        let mut ring = vec![(1., 1.), (5., 3.), (3., 5.), (1., 1.), (2., 4.), (1., 5.)];
        assert!(seen.insert(&ring));
        for direction in 0..2 {
            for start in 0..ring.len() {
                let mut path = ring.clone();
                path.push(path[0]);
                assert_eq!(seen.insert(&path), direction == 0 && start == 0);
                ring.rotate_left(1);
            }
            ring.reverse();
        }
        ring.swap(1, 2);
        ring.push(ring[0]);
        assert!(seen.insert(&ring));
    }

    #[test]
    fn invalid_and_collapsed_paths_never_produce_warnings() {
        let mut seen = Seen::default();
        for path in [
            vec![],
            vec![(1., 2.)],
            vec![(1., 2.), (1.01, 2.)],
            vec![(1., 2.), (2., 3.), (1., 2.)],
            vec![(1., 2.), (2., 3.), (3., 4.), (1., 2.)],
            vec![(1., 2.), (f64::NAN, 3.)],
            vec![(1., 2.), (2., f64::INFINITY)],
            vec![(1., 2.), (f64::MAX, 3.)],
        ] {
            assert!(seen.insert(&path));
            assert!(seen.insert(&path));
        }
        assert!(seen.0.is_empty());
    }

    #[test]
    fn least_rotation_agrees_with_exhaustive_search_on_short_periodic_sequences() {
        for len in 1..=7 {
            for mut code in 0..3_i64.pow(len) {
                let mut points: Vec<Point> = (0..len)
                    .map(|_| {
                        let p = (code % 3, 0);
                        code /= 3;
                        p
                    })
                    .collect();
                let mut expected = points.clone();
                for _ in 0..len {
                    points.rotate_left(1);
                    expected = expected.min(points.clone());
                }
                rotate_to_minimum(&mut points);
                assert_eq!(points, expected);
            }
        }
    }
}
