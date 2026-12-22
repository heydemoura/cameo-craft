//! Names and editing flags for the Objects tree. Output uses shape data alone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::doc::{Doc, Shape};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Layer {
    pub name: Option<String>,
    pub locked: bool,
    pub hidden: bool,
}

pub(crate) type Layers = BTreeMap<u64, Layer>;
pub(crate) const MAX_NAME: usize = 200;

impl Doc {
    pub(crate) fn layer_name(&self, id: u64) -> Option<&str> {
        self.layers.get(&id)?.name.as_deref()
    }

    pub(crate) fn object_name(&self, shape: &Shape) -> String {
        self.layer_name(shape.id).map_or_else(|| shape.name(), str::to_owned)
    }

    pub(crate) fn set_layer(&mut self, id: u64, details: Layer) {
        if self.layers.get(&id).cloned().unwrap_or_default() == details {
            return;
        }
        self.checkpoint();
        if details == Layer::default() {
            self.layers.remove(&id);
        } else {
            self.layers.insert(id, details);
        }
        self.reconcile_scope();
        self.complete_groups();
    }

    pub(crate) fn hidden(&self, shape: &Shape) -> bool {
        self.has_layer_flag(shape, |layer| layer.hidden)
    }

    pub(crate) fn locked(&self, shape: &Shape) -> bool {
        self.has_layer_flag(shape, |layer| layer.locked)
    }

    fn has_layer_flag(&self, shape: &Shape, flag: impl Fn(&Layer) -> bool) -> bool {
        !self.layers.is_empty() && std::iter::once(&shape.id).chain(&shape.group)
            .any(|id| self.layers.get(id).is_some_and(&flag))
    }

    /// Save only metadata whose layer exists. A deleted ID cannot be reused
    /// within the document and may still be present in its undo history.
    pub(crate) fn live_layers(&self) -> Layers {
        self.layers_for(&self.shapes)
    }

    pub(crate) fn layers_for(&self, shapes: &[Shape]) -> Layers {
        if self.layers.is_empty() {
            return Layers::new();
        }
        shapes.iter().flat_map(|shape| std::iter::once(&shape.id).chain(&shape.group))
            .filter_map(|id| self.layers.get(id).map(|layer| (*id, layer.clone()))).collect()
    }
}
