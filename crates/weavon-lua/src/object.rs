//! The Rust values behind the objects of the `pandoc` module.
//!
//! This is a port of the object model of `hslua-objectorientation` 2.5.0 and
//! of the types of `pandoc-lua-marshal` 0.3.2.1 (both MIT). A userdata value
//! holds a Rust value of the document model, the "base". The first read of a
//! property converts that one field to Lua and stores the result in the
//! caching table of the userdata value. A write of a property only stores
//! the Lua value in the caching table. When Rust reads the object back, it
//! copies the base and applies each cached property with the setter of that
//! property; a bad value gives its error at that time.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use weavon_ast::slicing::CellExt as _;

use crate::bridge::ChangedObjects;
use crate::peek::{Cx, LuaText, Peek, PeekError, depth_message, mismatch};
use crate::properties::set_property;
use crate::tree::{Field, Kind, Node};
use crate::typed::{cache_of_with_colspecs, node_type_name, with_node};
use crate::walk::check_node;

use mlua::{Lua, Table, Value};
use weavon_ast::Text;

/// Reads the key-value pairs of an `AttributeList` object.
#[inline(never)]
pub(crate) fn attribute_list_pairs(lua: &Lua, value: &Value) -> Option<Vec<(Text, Text)>> {
    with_node(lua, value, |node| node.pairs().map(<[_]>::to_vec)).flatten()
}

impl Cx<'_> {
    pub(crate) fn object(&self, type_name: &str, value: &Value) -> Peek<Node> {
        let node = self.object_value(type_name, value)?;
        crate::bridge::ensure_stack(node.stats().height as usize)?;
        Ok(node)
    }

    fn object_value(&self, type_name: &str, value: &Value) -> Peek<Node> {
        let base = || {
            with_node(self.lua, value, |node| {
                (node.type_name() == type_name).then(|| self.clone_node(node))
            })
            .flatten()
            .unwrap_or_else(|| Err(mismatch(self.lua, type_name, value)))
        };
        let is_version = type_name == "Version";
        let Some((cache, colspecs_assigned)) = cache_of_with_colspecs(self.lua, value)
            .filter(|(cache, _)| is_version || !cache.is_empty())
        else {
            return base();
        };
        if node_type_name(self.lua, value) != Some(type_name) {
            return Err(mismatch(self.lua, type_name, value));
        }
        if is_version {
            let mut parts = Vec::new();
            for index in 1.. {
                let item = crate::push::raw_get_index(&cache, index)?;
                if item.is_nil() {
                    break;
                }
                parts.push(self.integral(&item)?);
            }
            return Node::trusted(self.lua, Kind::Version, [Field::Parts(parts)]);
        }
        let address = value.to_pointer() as usize;
        let Some(active) = active_objects(self.lua) else {
            return Err(PeekError::throw(
                "internal error: no list of active objects".into(),
            ));
        };
        if active.shallow.get() {
            return self.apply_cache(&active, base()?, address, &cache, colspecs_assigned);
        }
        let (done, outermost) = {
            let converted = active.converted.read_ref();
            let done = converted
                .as_ref()
                .and_then(|list| {
                    list.binary_search_by_key(&address, |&(a, _)| a)
                        .ok()
                        .and_then(|i| list.get(i).map(|(_, result)| result))
                })
                .map(|result| match result {
                    Ok(node) => self.clone_node(node),
                    Err(error) => Err(error.clone()),
                });
            (done, converted.is_none())
        };
        if let Some(done) = done {
            return done;
        }
        let node = base()?;
        if outermost {
            let order = match crate::bridge::changed_objects(self.lua, &cache, self.max_depth)? {
                ChangedObjects::InnermostFirst(order) => order,
                ChangedObjects::UniqueAndShallow => {
                    let _shallow = ShallowConversion::enter(&active);
                    return self.apply_cache(&active, node, address, &cache, colspecs_assigned);
                }
                // A converter of Lua code can give a new value at each call, so
                // each occurrence converts again, in order.
                ChangedObjects::NoneOrConverter => {
                    return self.apply_cache(&active, node, address, &cache, colspecs_assigned);
                }
                ChangedObjects::TooDeep => {
                    return Err(PeekError::throw(depth_message(self.max_depth)));
                }
            };
            let _conversion = ConversionCache::install(&active);
            for index in 1..=order.raw_len() {
                let value = crate::push::raw_get_index(&order, index)?;
                if let Some(type_name) = node_type_name(self.lua, &value) {
                    // Errors are cached per inner object in `converted` so an outer
                    // chain deeper than MAX_ACTIVE_OBJECTS still surfaces the exact
                    // inner error without triggering the recursion bound (I-LUA-21).
                    let _ = self.object(type_name, &value);
                    self.check_budget()?;
                }
            }
            return self.apply_cache(&active, node, address, &cache, colspecs_assigned);
        }
        let result = self.apply_cache(&active, node, address, &cache, colspecs_assigned);
        active.store(address, result.clone());
        result
    }

    fn apply_cache(
        &self,
        active: &ActiveObjects,
        mut node: Node,
        address: usize,
        cache: &Table,
        colspecs_assigned: bool,
    ) -> Peek<Node> {
        let _active = ActiveObject::enter(active, address)?;
        let mut properties = Vec::new();
        for pair in cache.pairs::<Value, Value>() {
            properties.push(pair?);
        }
        for (key, value) in &properties {
            if let Value::String(key) = key {
                node = set_property(self, node, &key.text(), value, colspecs_assigned)?;
            }
        }
        check_node(self, &node)?;
        Ok(node)
    }
}

/// The largest number of objects with changed properties that one
/// conversion reads inside each other. The conversion of each such object
/// uses much stack in a debug build: this bound keeps the conversion in a
/// thread stack of 2 MB. The conversion reads the inner objects first
/// (`crate::bridge::changed_objects`), so a tree that a script builds level by
/// level stays far below the bound.
pub(crate) const MAX_ACTIVE_OBJECTS: usize = 24;

/// The addresses of the objects with changed properties that the
/// conversions read now, outermost first. It finds an object that contains
/// itself. `converted` holds the result of each inner object while the
/// outermost conversion runs. `shallow` is true while a conversion runs that
/// needs no such results (`ChangedObjects::UniqueAndShallow`).
type ConvertedEntries = Vec<(usize, Peek<Node>)>;

#[derive(Default)]
pub(crate) struct ActiveObjects {
    addresses: RefCell<Vec<usize>>,
    converted: RefCell<Option<ConvertedEntries>>,
    shallow: Cell<bool>,
}

impl ActiveObjects {
    pub(crate) fn clear(&self) {
        self.addresses.write_ref().clear();
        *self.converted.write_ref() = None;
        self.shallow.set(false);
    }

    fn store(&self, address: usize, result: Peek<Node>) {
        if let Some(list) = self.converted.write_ref().as_mut() {
            match list.binary_search_by_key(&address, |&(a, _)| a) {
                Ok(i) => {
                    if let Some(slot) = list.get_mut(i) {
                        slot.1 = result;
                    }
                }
                Err(i) => list.insert(i, (address, result)),
            }
        }
    }
}

#[inline(never)]
fn active_objects(lua: &Lua) -> Option<Rc<ActiveObjects>> {
    lua.app_data_ref::<Rc<ActiveObjects>>()
        .map(|active| Rc::clone(&active))
}

struct ActiveObject<'a>(&'a ActiveObjects);

impl<'a> ActiveObject<'a> {
    fn enter(active: &'a ActiveObjects, address: usize) -> Peek<Self> {
        let mut addresses = active.addresses.write_ref();
        if addresses.contains(&address) {
            // The text of Pandoc, whose conversion of such a value ends
            // when its stack is full.
            return Err(PeekError::throw(
                "stack overflow (retrieving a list)".into(),
            ));
        }
        if addresses.len() >= MAX_ACTIVE_OBJECTS {
            return Err(PeekError::throw(weavon_ast::join_text!(
                "more than ",
                MAX_ACTIVE_OBJECTS,
                " objects with changed properties are nested in each other"
            )));
        }
        addresses.push(address);
        Ok(ActiveObject(active))
    }
}

impl Drop for ActiveObject<'_> {
    fn drop(&mut self) {
        self.0.addresses.write_ref().pop();
    }
}

struct ConversionCache<'a>(&'a ActiveObjects);

impl<'a> ConversionCache<'a> {
    fn install(active: &'a ActiveObjects) -> Self {
        *active.converted.write_ref() = Some(Vec::new());
        Self(active)
    }
}

impl Drop for ConversionCache<'_> {
    fn drop(&mut self) {
        *self.0.converted.write_ref() = None;
    }
}

struct ShallowConversion<'a>(&'a ActiveObjects);

impl<'a> ShallowConversion<'a> {
    fn enter(active: &'a ActiveObjects) -> Self {
        active.shallow.set(true);
        Self(active)
    }
}

impl Drop for ShallowConversion<'_> {
    fn drop(&mut self) {
        self.0.shallow.set(false);
    }
}
