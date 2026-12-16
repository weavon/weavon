//! The optional content of a new file (ISO 32000-1, 8.11.4).

use std::collections::BTreeMap;

use crate::doc::{CosDoc, resolved};
use crate::error::{CosError, Result};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Name, ObjRef, Object};
use crate::rewrite::{Copier, Source};

/// The entries of a configuration that hold no layer, and that the new
/// configuration takes from the first source that sets them.
const LABELS: [&str; 3] = ["Name", "Creator", "ListMode"];

/// Returns the `/OCProperties` of the new file, after the copy.
///
/// The new file lists the layers (optional content groups) of each source
/// that the copy has. Its default configuration gives each layer the state
/// that the default configuration of its source gives it, so a layer that
/// is off by default stays off. Each alternate configuration of a source
/// changes only the layers of that source. `/Order`, `/RBGroups`,
/// `/Locked` and `/AS` keep only the layers that the copy has. The result
/// is `None` when the copy has no layer.
pub(crate) fn optional_content(
    copier: &Copier<'_, '_>,
    sources: &[Source<'_, '_>],
    limits: &CosLimits,
) -> Result<Option<Object>> {
    let mut all = Vec::new();
    let mut default = Config::default();
    let mut alternates = Vec::new();
    for &source in sources {
        limits.check()?;
        let doc = source.doc;
        let catalog = doc.catalog()?;
        let Some(Object::Dict(properties)) = resolved(doc, catalog.get(b"OCProperties"))? else {
            continue;
        };
        let layers = Layers::read(copier, source, &properties)?;
        if layers.order.is_empty() {
            continue;
        }
        let read = Reader {
            doc,
            layers: &layers,
            limits,
        };
        let own_default = match resolved(doc, properties.get(b"D"))? {
            Some(Object::Dict(own_default)) => own_default,
            _ => Dict::new(),
        };
        read.add(&mut default, &own_default, Some(true))?;
        if let Some(Object::Array(configs)) = resolved(doc, properties.get(b"Configs"))? {
            for config in &configs {
                limits.check()?;
                if let Some(Object::Dict(config)) = resolved(doc, Some(config))? {
                    let mut alternate = Config::default();
                    read.add(&mut alternate, &config, None)?;
                    alternates.push(Object::Dict(alternate.into_dict(Some("Unchanged"))));
                }
            }
        }
        all.extend(layers.order.iter().map(|&(_, to)| Object::Ref(to)));
    }
    if all.is_empty() {
        return Ok(None);
    }
    let mut properties = Dict::new();
    properties.insert("OCGs", Object::Array(all));
    properties.insert("D", Object::Dict(default.into_dict(None)));
    if !alternates.is_empty() {
        properties.insert("Configs", Object::Array(alternates));
    }
    Ok(Some(Object::Dict(properties)))
}

/// The layers of one source that the copy has, in the order of its
/// `/OCGs`, with their new references.
struct Layers {
    order: Vec<(ObjRef, ObjRef)>,
    new: BTreeMap<ObjRef, ObjRef>,
}

impl Layers {
    fn read(copier: &Copier<'_, '_>, source: Source<'_, '_>, properties: &Dict) -> Result<Self> {
        let mut order = Vec::new();
        if let Some(Object::Array(layers)) = resolved(source.doc, properties.get(b"OCGs"))? {
            for layer in layers.iter().filter_map(Object::as_reference) {
                if let Some(to) = copier.copied(source, layer) {
                    order.push((layer, to));
                }
            }
        }
        let new = order.iter().copied().collect();
        Ok(Layers { order, new })
    }
}

/// A configuration of the new file (ISO 32000-1, Table 101), which the
/// configurations of the sources fill one after another.
#[derive(Default)]
struct Config {
    labels: Dict,
    intents: Vec<Name>,
    on: Vec<Object>,
    off: Vec<Object>,
    order: Vec<Object>,
    radio_groups: Vec<Object>,
    locked: Vec<Object>,
    usage: Vec<Object>,
}

impl Config {
    fn into_dict(self, base_state: Option<&str>) -> Dict {
        let mut dict = self.labels;
        if let Some(base_state) = base_state {
            dict.insert("BaseState", Object::Name(Name::from(base_state)));
        }
        match self.intents.as_slice() {
            [] => {}
            [intent] if intent.as_bytes() == b"View" => {}
            [intent] => {
                dict.insert("Intent", Object::Name(intent.clone()));
            }
            intents => {
                let intents = intents.iter().cloned().map(Object::Name).collect();
                dict.insert("Intent", Object::Array(intents));
            }
        }
        for (key, list) in [
            ("ON", self.on),
            ("OFF", self.off),
            ("Order", self.order),
            ("RBGroups", self.radio_groups),
            ("Locked", self.locked),
            ("AS", self.usage),
        ] {
            if !list.is_empty() {
                dict.insert(key, Object::Array(list));
            }
        }
        dict
    }
}

struct Reader<'r> {
    doc: &'r CosDoc<'r>,
    layers: &'r Layers,
    limits: &'r CosLimits,
}

impl Reader<'_> {
    /// Adds the configuration `own` of the source to `config`. `base` is the
    /// state of a layer when `own` has no `/BaseState`, or has `/Unchanged`.
    fn add(&self, config: &mut Config, own: &Dict, base: Option<bool>) -> Result<()> {
        for key in LABELS {
            if config.labels.get(key.as_bytes()).is_none()
                && let Some(value) = self.label(own.get(key.as_bytes()))?
            {
                config.labels.insert(key, value);
            }
        }
        let intents = match self.label(own.get(b"Intent"))? {
            Some(Object::Name(intent)) => vec![intent],
            Some(Object::Array(intents)) => intents
                .into_iter()
                .filter_map(|intent| intent.as_name().cloned())
                .collect(),
            _ => vec![Name::from("View")],
        };
        for intent in intents {
            if !config.intents.contains(&intent) {
                config.intents.push(intent);
            }
        }
        let base = match own.get_name(b"BaseState").map(Name::as_bytes) {
            Some(b"ON") => Some(true),
            Some(b"OFF") => Some(false),
            _ => base,
        };
        let on = self.refs(own.get(b"ON"))?;
        let off = self.refs(own.get(b"OFF"))?;
        for &(from, to) in &self.layers.order {
            let state = if off.contains(&from) {
                Some(false)
            } else if on.contains(&from) {
                Some(true)
            } else {
                base
            };
            match state {
                Some(true) => config.on.push(Object::Ref(to)),
                Some(false) => config.off.push(Object::Ref(to)),
                None => {}
            }
        }
        match own.get(b"Order") {
            Some(order) => {
                if let Some(Object::Array(order)) = self.order(order, 0)? {
                    config.order.extend(order);
                }
            }
            None => config
                .order
                .extend(self.layers.order.iter().map(|&(_, to)| Object::Ref(to))),
        }
        if let Some(Object::Array(groups)) = resolved(self.doc, own.get(b"RBGroups"))? {
            for group in &groups {
                let group = self.layer_list(Some(group))?;
                if !group.is_empty() {
                    config.radio_groups.push(Object::Array(group));
                }
            }
        }
        config.locked.extend(self.layer_list(own.get(b"Locked"))?);
        if let Some(Object::Array(usage)) = resolved(self.doc, own.get(b"AS"))? {
            for usage in &usage {
                if let Some(usage) = self.usage(usage)? {
                    config.usage.push(usage);
                }
            }
        }
        Ok(())
    }

    /// Returns a value that holds no reference: a string, a name, or an
    /// array of names.
    fn label(&self, value: Option<&Object>) -> Result<Option<Object>> {
        Ok(match resolved(self.doc, value)? {
            Some(label @ (Object::String(_) | Object::Name(_))) => Some(label),
            Some(Object::Array(names)) if names.iter().all(|name| name.as_name().is_some()) => {
                Some(Object::Array(names))
            }
            _ => None,
        })
    }

    fn refs(&self, value: Option<&Object>) -> Result<Vec<ObjRef>> {
        Ok(match resolved(self.doc, value)? {
            Some(Object::Array(items)) => items.iter().filter_map(Object::as_reference).collect(),
            _ => Vec::new(),
        })
    }

    /// Returns the new references of the layers of the array `value` that
    /// the copy has.
    fn layer_list(&self, value: Option<&Object>) -> Result<Vec<Object>> {
        Ok(self
            .refs(value)?
            .into_iter()
            .filter_map(|layer| Some(Object::Ref(*self.layers.new.get(&layer)?)))
            .collect())
    }

    /// Returns a usage application dictionary with the layers that the copy
    /// has, or `None` when it has none of them (ISO 32000-1, Table 103).
    fn usage(&self, usage: &Object) -> Result<Option<Object>> {
        let Some(Object::Dict(usage)) = resolved(self.doc, Some(usage))? else {
            return Ok(None);
        };
        let layers = self.layer_list(usage.get(b"OCGs"))?;
        if layers.is_empty() {
            return Ok(None);
        }
        let mut copy = Dict::new();
        if let Some(event) = self.label(usage.get(b"Event"))? {
            copy.insert("Event", event);
        }
        if let Some(category) = self.label(usage.get(b"Category"))? {
            copy.insert("Category", category);
        }
        copy.insert("OCGs", Object::Array(layers));
        Ok(Some(Object::Dict(copy)))
    }

    /// Returns an item of `/Order`: a layer that the copy has, a label, or a
    /// nested array that still has a layer (ISO 32000-1, Table 101).
    fn order(&self, item: &Object, depth: usize) -> Result<Option<Object>> {
        if let Object::Ref(layer) = item
            && let Some(&to) = self.layers.new.get(layer)
        {
            return Ok(Some(Object::Ref(to)));
        }
        Ok(match resolved(self.doc, Some(item))? {
            Some(label @ Object::String(_)) => Some(label),
            Some(Object::Array(items)) => {
                if depth >= self.limits.max_depth {
                    return Err(CosError::Limit(Limit::Depth));
                }
                let mut kept = Vec::with_capacity(items.len());
                for item in &items {
                    kept.extend(self.order(item, depth + 1)?);
                }
                let has_layer = kept
                    .iter()
                    .any(|item| matches!(item, Object::Ref(_) | Object::Array(_)));
                has_layer.then_some(Object::Array(kept))
            }
            _ => None,
        })
    }
}
