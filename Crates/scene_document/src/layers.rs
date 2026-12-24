//! Shared editor helpers for ordered [`SceneLayer`] rows.
//!
//! Scene documents expose their layer references in the outliner and property
//! inspector through these helpers so the 3D, 2D, and UI editors behave the
//! same way. Layer selection IDs use a reserved prefix so they cannot collide
//! with document object IDs.

use ignit_editor::{OutlinerItem, PropertyDescriptor, PropertyKind, PropertyValue};

use crate::document::{SceneLayer, validate_scene_layers};

/// Prefix used for selected-layer outliner IDs.
pub const LAYER_SELECTION_PREFIX: &str = "__scene_layer:";

/// Returns the outliner/selection ID for layer `id`.
pub fn layer_selection_id(id: &str) -> String {
    format!("{LAYER_SELECTION_PREFIX}{id}")
}

/// Extracts the layer ID from a outliner/selection ID.
pub fn parse_layer_selection_id(selection: &str) -> Option<&str> {
    selection.strip_prefix(LAYER_SELECTION_PREFIX)
}

/// Returns true when `selection` identifies one of `layers`.
pub fn is_layer_selected(layers: &[SceneLayer], selection: &str) -> bool {
    parse_layer_selection_id(selection).is_some_and(|id| layers.iter().any(|layer| layer.id == id))
}

/// Returns the selected layer, if `selection` names one.
pub fn selected_layer<'a>(layers: &'a [SceneLayer], selection: &str) -> Option<&'a SceneLayer> {
    let id = parse_layer_selection_id(selection)?;
    layers.iter().find(|layer| layer.id == id)
}

/// Builds outliner rows for every layer, in draw/declaration order.
pub fn outliner_items(layers: &[SceneLayer]) -> Vec<OutlinerItem> {
    let mut items = Vec::with_capacity(layers.len());
    for (index, layer) in layers.iter().enumerate() {
        let label = layer
            .label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(layer.path.as_str());
        let kind = layer_kind_badge(&layer.path);
        let mut item = OutlinerItem::new(
            layer_selection_id(&layer.id),
            format!("{kind} {} · {label}", layer.id),
            0,
        );
        item.is_last = index + 1 == layers.len();
        items.push(item);
    }
    items
}

/// Adjusts the existing final outliner row so appended layer rows are linked
/// correctly in the tree drawing.
pub fn link_appended_layers(rows: &mut [OutlinerItem]) {
    if let Some(last) = rows.last_mut() {
        last.is_last = false;
    }
}

/// Chooses a compact badge for a layer path.
fn layer_kind_badge(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.contains(".ui.") || lower.contains(".ui/") {
        "[ui]"
    } else if lower.contains(".scene2d.") {
        "[2d]"
    } else {
        "[layer]"
    }
}

/// Properties shown for a selected layer.
pub fn properties(layer: &SceneLayer) -> Vec<PropertyDescriptor> {
    vec![
        PropertyDescriptor::new(
            "layer.id",
            "ID",
            "Layer",
            PropertyValue::Text(layer.id.clone()),
            PropertyKind::Text,
        ),
        PropertyDescriptor::new(
            "layer.label",
            "Label",
            "Layer",
            PropertyValue::Text(layer.label.clone().unwrap_or_default()),
            PropertyKind::Text,
        ),
        PropertyDescriptor::new(
            "layer.path",
            "Path",
            "Layer",
            PropertyValue::Text(layer.path.clone()),
            PropertyKind::Text,
        ),
        PropertyDescriptor::new(
            "layer.visible",
            "Visible",
            "Layer",
            PropertyValue::Bool(layer.visible),
            PropertyKind::Bool,
        ),
    ]
}

/// Applies one layer property edit.
///
/// Returns `Ok(true)` when the property belonged to a layer. Invalid IDs,
/// duplicate IDs, and malformed paths are rejected before mutating anything.
pub fn set_property(
    layers: &mut Vec<SceneLayer>,
    selection: &str,
    property: &str,
    value: &PropertyValue,
) -> Result<bool, String> {
    let Some(id) = parse_layer_selection_id(selection) else {
        return Ok(false);
    };
    let Some(index) = layers.iter().position(|layer| layer.id == id) else {
        return Ok(false);
    };
    if !property.starts_with("layer.") {
        return Ok(false);
    }
    let mut candidate = layers.clone();
    match property {
        "layer.id" => {
            let next = value.text().unwrap_or_default().trim().to_string();
            if next.is_empty() {
                return Err("layer ID cannot be empty".to_string());
            }
            if layers
                .iter()
                .enumerate()
                .any(|(candidate, layer)| candidate != index && layer.id == next)
            {
                return Err(format!("duplicate scene layer ID '{next}'"));
            }
            candidate[index].id = next;
        }
        "layer.label" => {
            let text = value.text().unwrap_or_default().trim().to_string();
            candidate[index].label = (!text.is_empty()).then_some(text);
        }
        "layer.path" => {
            candidate[index].path = value.text().unwrap_or_default().trim().to_string();
        }
        "layer.visible" => {
            candidate[index].visible = value
                .bool()
                .ok_or_else(|| "expected a boolean".to_string())?;
        }
        _ => return Ok(false),
    }
    validate_scene_layers(&candidate, None).map_err(|error| error.to_string())?;
    *layers = candidate;
    Ok(true)
}

/// Duplicates the selected layer after itself, returning the new selection ID.
pub fn duplicate(layers: &mut Vec<SceneLayer>, selection: &str) -> Option<String> {
    let id = parse_layer_selection_id(selection)?;
    let index = layers.iter().position(|layer| layer.id == id)?;
    let base = format!("{}_copy", layers[index].id);
    let mut unique = base.clone();
    let mut suffix = 2;
    while layers.iter().any(|layer| layer.id == unique) {
        unique = format!("{base}_{suffix}");
        suffix += 1;
    }
    let mut copy = layers[index].clone();
    copy.id = unique.clone();
    layers.insert(index + 1, copy);
    Some(layer_selection_id(&unique))
}

/// Moves the selected layer by `delta` positions (negative moves earlier).
pub fn move_selected(layers: &mut [SceneLayer], selection: &str, delta: isize) -> bool {
    let Some(id) = parse_layer_selection_id(selection) else {
        return false;
    };
    let Some(index) = layers.iter().position(|layer| layer.id == id) else {
        return false;
    };
    let target = index as isize + delta;
    if target < 0 || target >= layers.len() as isize {
        return false;
    }
    layers.swap(index, target as usize);
    true
}

/// Removes the selected layer, returning true when something was removed.
pub fn remove_selected(layers: &mut Vec<SceneLayer>, selection: &str) -> bool {
    let Some(id) = parse_layer_selection_id(selection) else {
        return false;
    };
    let Some(index) = layers.iter().position(|layer| layer.id == id) else {
        return false;
    };
    layers.remove(index);
    true
}

/// Picks a unique layer ID for a newly added layer based on its asset path.
pub fn layer_id_for_path(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file
        .split('.')
        .next()
        .unwrap_or(file)
        .trim_matches(|character: char| !character.is_ascii_alphanumeric() && character != '_');
    let base: String = stem
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if base.is_empty() {
        "layer".to_string()
    } else {
        base
    }
}

/// Picks a unique layer ID from `base` within `layers`.
pub fn unique_layer_id(layers: &[SceneLayer], base: &str) -> String {
    if !layers.iter().any(|layer| layer.id == base) {
        return base.to_string();
    }
    for suffix in 2.. {
        let candidate = format!("{base}_{suffix}");
        if !layers.iter().any(|layer| layer.id == candidate) {
            return candidate;
        }
    }
    unreachable!()
}

/// Builds a visible layer for an asset path with a unique ID and label.
pub fn layer_for_path(layers: &[SceneLayer], path: &str) -> SceneLayer {
    let base = layer_id_for_path(path);
    let id = unique_layer_id(layers, &base);
    let name = path.rsplit('/').next().unwrap_or(path);
    SceneLayer::new(id, path).with_label(name)
}
