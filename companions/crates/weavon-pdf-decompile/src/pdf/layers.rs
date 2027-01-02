//! Optional content. A layer is off when the default view of the document
//! hides it.

use super::*;

/// The later variant wins when several layers apply.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Layer {
    On,
    Unknown,
    Off,
}
pub(super) struct Layers {
    states: BTreeMap<(u32, u32), Layer>,
    default: Layer,
}
impl Layers {
    pub fn read(objects: &Objects<'_>, catalog: &Value, f: &mut Fuel) -> Result<Self> {
        let mut layers = Self {
            states: BTreeMap::new(),
            default: Layer::On,
        };
        let Some(properties) = objects.get(catalog, "OCProperties")? else {
            return Ok(layers);
        };
        let Some(config) = objects.get(properties, "D")? else {
            return Ok(layers);
        };
        layers.default = match objects
            .get(config, "BaseState")?
            .map(Value::name)
            .transpose()?
        {
            None | Some("ON") => Layer::On,
            Some("OFF") => Layer::Off,
            _ => Layer::Unknown,
        };
        for (key, state) in [("ON", Layer::On), ("OFF", Layer::Off)] {
            if let Some(groups) = objects.get(config, key)? {
                layers.assign(groups, state, f)?;
            }
        }
        if let Some(rules) = objects.get(config, "AS")? {
            for rule in rules.array()? {
                let rule = objects.resolve(rule)?;
                if rule.is("Event", "View")
                    && let Some(groups) = objects.get(rule, "OCGs")?
                {
                    layers.assign(groups, Layer::Unknown, f)?;
                }
            }
        }
        Ok(layers)
    }
    fn assign(&mut self, groups: &Value, state: Layer, f: &mut Fuel) -> Result<()> {
        for group in groups.array()? {
            charge(f, 1, 64, 32)?;
            if let Value::Ref(i, g) = group {
                self.states.insert((*i, *g), state);
            }
        }
        Ok(())
    }
    fn group(&self, group: &Value) -> Layer {
        match group {
            Value::Ref(i, g) => *self.states.get(&(*i, *g)).unwrap_or(&self.default),
            _ => Layer::Unknown,
        }
    }
    /// Resolve a group or a membership dictionary.
    pub fn state(&self, objects: &Objects<'_>, value: &Value) -> Result<Layer> {
        let dict = objects.resolve(value)?;
        if !dict.is("Type", "OCMD") {
            return Ok(self.group(value));
        }
        if dict.get("VE").is_some() {
            return Ok(Layer::Unknown);
        }
        let members = match dict.get("OCGs") {
            None => return Ok(Layer::On),
            Some(listed) => match objects.resolve(listed)? {
                Value::Array(groups) => groups.as_slice(),
                _ => core::slice::from_ref(listed),
            },
        };
        let states = || members.iter().map(|g| self.group(g));
        let inverse = |s: Layer| match s {
            Layer::On => Layer::Off,
            Layer::Unknown => Layer::Unknown,
            Layer::Off => Layer::On,
        };
        let policy = dict.get("P").map(Value::name).transpose()?;
        Ok(match policy {
            None | Some("AnyOn") => states().min(),
            Some("AllOn") => states().max(),
            Some("AnyOff") => states().map(inverse).min(),
            Some("AllOff") => states().map(inverse).max(),
            _ => Some(Layer::Unknown),
        }
        .unwrap_or(Layer::On))
    }
}
