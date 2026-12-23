//! Persist the ordered operations, never a port, connection, review or machine command.
//! v7 uses positional postcard records. Keep fields and enum variants in order.

use std::collections::{HashMap, HashSet};

use cameo_laser::{ImageMode, Mode};
use serde::{Deserialize, Serialize};

use crate::doc::{Kind, Shape};

// Bound expansion before materializing replicated jobs, including disabled rows.
const MAX_ASSIGNMENTS: usize = 500_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct LaserSetup {
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Op {
    pub id: u64,
    pub shapes: Vec<u64>,
    pub enabled: bool,
    pub mode: Mode,
    /// Millimetres per minute.
    pub speed: f64,
    /// Percentage of the verified controller range.
    pub power: f64,
    pub passes: u8,
    pub air: bool,
    /// Scan row interval in millimetres.
    pub interval: f64,
    pub image: ImageMode,
    pub threshold: u8,
}

impl LaserSetup {
    /// Operation IDs are local to this list, independent of artwork and groups.
    pub fn next_id(&self) -> u64 {
        let max = self.ops.iter().map(|op| op.id).max().unwrap_or_default();
        if max < i64::MAX as u64 {
            return max + 1;
        }
        let used: HashSet<_> = self.ops.iter().map(|op| op.id).collect();
        (1..).find(|id| !used.contains(id)).unwrap()
    }

    fn count(&self) -> usize {
        self.ops.iter().map(|op| op.shapes.len()).sum()
    }

    pub fn can_paste(&self, other: &Self) -> bool {
        self.count() + other.count() <= MAX_ASSIGNMENTS
    }

    pub fn can_duplicate(&self, selection: &[u64], copies: usize) -> bool {
        if self.ops.is_empty() || copies == 0 {
            return true;
        }
        let ids: HashSet<_> = selection.iter().copied().collect();
        let added = self.ops.iter().flat_map(|op| &op.shapes).filter(|id| ids.contains(id)).count();
        added <= MAX_ASSIGNMENTS.saturating_sub(self.count()) / copies
    }

    pub fn validate(&self, shapes: &[Shape]) -> Result<(), String> {
        self.validate_sources(shapes.iter().map(|s| (s.id, matches!(s.kind, Kind::Picture(_)))))
    }

    /// Check the references in a manifest before allocating any image buffers.
    /// A shape may be engraved and cut by distinct operations, once per row.
    pub fn validate_sources(&self, sources: impl Iterator<Item = (u64, bool)>) -> Result<(), String> {
        if self.ops.is_empty() {
            return Ok(());
        }
        if self.count() > MAX_ASSIGNMENTS {
            return Err("Too many laser assignments. Split this project.".into());
        }
        let pictures: HashMap<_, _> = sources.collect();
        let mut operations = HashSet::new();
        for op in &self.ops {
            if !(1..=i64::MAX as u64).contains(&op.id) || !operations.insert(op.id) {
                return Err("Invalid or repeated laser operation ID.".into());
            }
            if !(1.0..=12000.0).contains(&op.speed)
                || !(0.1..=100.0).contains(&op.power)
                || !(1..=20).contains(&op.passes)
                || !(0.05..=2.0).contains(&op.interval)
            {
                return Err(format!("Invalid settings for laser operation {}.", op.id));
            }
            if op.shapes.is_empty() {
                return Err(format!("Laser operation {} has no artwork.", op.id));
            }
            let mut seen = HashSet::new();
            for id in &op.shapes {
                let Some(&picture) = pictures.get(id) else {
                    return Err(format!("Laser operation {} refers to missing artwork.", op.id));
                };
                if !seen.insert(id) || picture != (op.mode == Mode::Image) {
                    return Err(format!("Repeated or incompatible artwork in laser operation {}.", op.id));
                }
            }
        }
        Ok(())
    }

    /// Removing or replacing geometry never assigns its settings to a new path.
    pub fn detach(&mut self, removed: &[u64]) {
        if self.ops.is_empty() {
            return;
        }
        let removed: HashSet<_> = removed.iter().collect();
        self.ops.retain_mut(|op| {
            op.shapes.retain(|id| !removed.contains(id));
            !op.shapes.is_empty()
        });
    }

    /// A clipboard can outlive its source project. Keep only the copied
    /// references, preserving the order of operations and their artwork.
    pub fn for_shapes(&self, shapes: &[Shape]) -> Self {
        if self.ops.is_empty() {
            return Self::default();
        }
        let selected: HashSet<_> = shapes.iter().map(|s| s.id).collect();
        let mut setup = self.clone();
        setup.ops.retain_mut(|op| {
            op.shapes.retain(|id| selected.contains(id));
            !op.shapes.is_empty()
        });
        setup
    }

    pub fn paste(&mut self, source: &Self, ids: &HashMap<u64, u64>) {
        let mut used: HashSet<_> = self.ops.iter().map(|op| op.id).collect();
        let mut next = self.next_id();
        for mut op in source.ops.iter().cloned() {
            op.shapes = op.shapes.iter().filter_map(|id| ids.get(id).copied()).collect();
            if !op.shapes.is_empty() {
                while next > i64::MAX as u64 || used.contains(&next) {
                    next = if next > i64::MAX as u64 { 1 } else { next + 1 };
                }
                used.insert(next);
                op.id = next;
                self.ops.push(op);
                next += 1;
            }
        }
    }

    /// Duplicating inside a document extends each existing operation, so
    /// e.g. no extra cut operation precedes the next engraving operation.
    pub fn duplicate(&mut self, originals: &[Shape], copies: &[Shape]) {
        if self.ops.is_empty() || originals.is_empty() {
            return;
        }
        // Every grid cell has the original drawing order. Resolve the row's
        // assignment order once, rather than scanning a growing row per cell.
        let indices: HashMap<_, _> = originals.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
        for op in &mut self.ops {
            let slots: Vec<_> = op.shapes.iter().filter_map(|id| indices.get(id).copied()).collect();
            if !slots.is_empty() {
                for cell in copies.chunks_exact(originals.len()) {
                    op.shapes.extend(slots.iter().map(|&index| cell[index].id));
                }
            }
        }
    }
}

#[cfg(test)]
pub fn example(id: u64, mode: Mode, shapes: Vec<u64>) -> Op {
    Op {
        id,
        shapes,
        enabled: true,
        mode,
        speed: 2000.,
        power: 10.,
        passes: 2,
        air: true,
        interval: 0.15,
        image: ImageMode::Dither,
        threshold: 101,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Doc, Kind, Shape};

    #[test]
    fn laser_operations_check_ranges_and_references_even_when_disabled() {
        let shapes = [Shape::drawn(1, Kind::Rect, 0., 0., 10., 10.)];
        let base = example(4, Mode::Score, vec![1]);
        let valid = |ops| LaserSetup { ops }.validate(&shapes).is_ok();
        let mut second = base.clone();
        second.id = 5;
        assert!(valid(vec![base.clone(), second]));
        assert!(!valid(vec![base.clone(), base.clone()]));
        for invalid in [
            Op { id: 0, ..base.clone() },
            Op { id: u64::MAX, ..base.clone() },
            Op { speed: f64::INFINITY, ..base.clone() },
            Op { speed: 0., ..base.clone() },
            Op { power: f64::NAN, ..base.clone() },
            Op { power: 101., ..base.clone() },
            Op { passes: 0, ..base.clone() },
            Op { passes: 21, ..base.clone() },
            Op { interval: 0., ..base.clone() },
            Op { interval: 2.1, ..base.clone() },
            Op { mode: Mode::Image, ..base.clone() },
            Op { shapes: vec![], ..base.clone() },
            Op { shapes: vec![1, 1], ..base.clone() },
            Op { shapes: vec![42], enabled: false, ..base },
        ] {
            assert!(!valid(vec![invalid]));
        }
    }

    #[test]
    fn laser_grid_keeps_row_order_and_limits_growth() {
        let mut doc = Doc::from_shapes(vec![
            Shape::drawn(1, Kind::Rect, 10., 10., 20., 20.),
            Shape::drawn(2, Kind::Rect, 40., 15., 20., 20.),
        ]);
        doc.laser.ops = vec![example(8, Mode::Fill, vec![2, 1]), example(9, Mode::Cut, vec![1])];
        doc.select_all();
        assert!(!doc.laser.can_duplicate(&doc.selected, usize::MAX));
        assert_eq!(doc.replicate_grid(2, 2, (2., 2.)), 6);
        assert_eq!(doc.laser.ops[0].shapes, [2, 1, 4, 3, 6, 5, 8, 7]);
        assert_eq!(doc.laser.ops[1].shapes, [1, 3, 5, 7]);
        doc.undo();
        assert_eq!(doc.laser.ops[0].shapes, [2, 1]);
    }

    #[test]
    fn laser_operations_follow_duplicates_without_retargeting_replaced_shapes() {
        let mut doc = Doc::from_shapes(vec![
            Shape::drawn(1, Kind::Rect, 10., 10., 20., 20.),
            Shape::drawn(2, Kind::Rect, 15., 15., 20., 20.),
        ]);
        doc.laser.ops = vec![example(8, Mode::Fill, vec![2, 1]), example(13, Mode::Cut, vec![1])];
        let before = doc.laser.clone();
        doc.selected = vec![1];
        doc.duplicate_selected();
        assert_eq!(doc.laser.ops[0].shapes, [2, 1, 3]);
        assert_eq!(doc.laser.ops[1].shapes, [1, 3]);
        doc.delete_selected();
        assert_eq!(doc.laser, before);
        doc.undo();
        assert_eq!(doc.laser.ops[0].shapes, [2, 1, 3]);
        doc.undo();
        assert_eq!(doc.laser, before);

        doc.select_all();
        let mut scratch = doc.scratch();
        assert_eq!(scratch.laser, before);
        crate::ops::combine(&mut scratch, crate::ops::Combine::Weld).unwrap();
        assert!(scratch.laser.ops.is_empty());
        assert_eq!(doc.laser, before);
        doc.accept_preview(scratch);
        assert!(doc.laser.ops.is_empty());
        doc.undo();
        assert_eq!(doc.laser, before);
        doc.redo();
        assert!(doc.laser.ops.is_empty());
    }
}
