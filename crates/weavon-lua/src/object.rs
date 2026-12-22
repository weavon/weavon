//! The userdata values of the `pandoc` module.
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
use std::marker::PhantomData;
use std::rc::Rc;
use weavon_ast::slicing::CellExt as _;

use crate::bridge::ChangedObjects;
use crate::peek::{Cx, LuaText, Peek, PeekError, depth_message, mismatch};
use crate::properties::set_property;
use crate::tree::{
    SAttr, SAttributeList, SBlock, SCaption, SCell, SCitation, SInline, SPandoc, SRow, STableBody,
    STableFoot, STableHead, SVersion, Stats,
};
use crate::walk::check_node;

use mlua::{AnyUserData, Lua, Table, UserData, UserDataFields, Value};
use weavon_ast::{Block, ListAttributes, Text};

/// The Rust value behind one userdata value (reference-counted CoW).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Inline(SInline),
    Block(SBlock),
    Pandoc(SPandoc),
    Attr(SAttr),
    AttributeList(SAttributeList),
    Citation(SCitation),
    ListAttributes(ListAttributes),
    Cell(SCell),
    Row(SRow),
    TableHead(STableHead),
    TableFoot(STableFoot),
    TableBody(STableBody),
    Caption(SCaption),
    Version(SVersion),
}

impl Node {
    /// Returns the cached structural stats of this node in `O(1)`.
    pub(crate) fn stats(&self) -> Stats {
        match self {
            Node::Inline(inline) => inline.stats(),
            Node::Block(block) => block.stats(),
            Node::Pandoc(doc) => doc.stats(),
            Node::Attr(attr) => attr.stats(),
            Node::AttributeList(pairs) => pairs.stats(),
            Node::Citation(citation) => citation.stats(),
            Node::ListAttributes(_) => Stats {
                child_height: 0,
                expanded_nodes: 1,
                expanded_bytes: 0,
            },
            Node::Cell(cell) => cell.stats(),
            Node::Row(row) => row.stats(),
            Node::TableHead(head) => head.stats(),
            Node::TableFoot(foot) => foot.stats(),
            Node::TableBody(body) => body.stats(),
            Node::Caption(caption) => caption.stats(),
            Node::Version(parts) => parts.stats(),
        }
    }

    /// Returns the type name that `pandoc.utils.type` and the error
    /// messages show.
    pub(crate) fn type_name(&self) -> &'static str {
        match self {
            Node::Inline(_) => "Inline",
            Node::Block(_) => "Block",
            Node::Pandoc(_) => "Pandoc",
            Node::Attr(_) => "Attr",
            Node::AttributeList(_) => "AttributeList",
            Node::Citation(_) => "Citation",
            Node::ListAttributes(_) => "ListAttributes",
            Node::Cell(_) => "Cell",
            Node::Row(_) => "Row",
            Node::TableHead(_) => "TableHead",
            Node::TableFoot(_) => "TableFoot",
            Node::TableBody(_) => "TableBody",
            Node::Caption(_) => "Caption",
            Node::Version(_) => "Version",
        }
    }
}

/// The userdata type of the objects of one type of the `pandoc` module.
/// Each type has its own Rust type, so that it has its own metatable with
/// the type name in `__name`, as in Pandoc: Lua shows that name in its
/// messages, for example `attempt to call a Inline value`.
pub(crate) struct Object<K> {
    pub(crate) node: Node,
    kind: PhantomData<K>,
}

/// One object type: its name and the metamethods that it has besides the
/// common ones.
pub(crate) trait Kind: 'static {
    /// The type name.
    const NAME: &'static str;
    /// The metamethods of this type only.
    const EXTRA: &'static [&'static str];
}

macro_rules! kinds {
    ($($kind:ident: $name:literal [$($extra:literal),*]),* $(,)?) => {
        $(
            pub(crate) struct $kind;
            impl Kind for $kind {
                const NAME: &'static str = $name;
                const EXTRA: &'static [&'static str] = &[$($extra),*];
            }
        )*

        /// Returns the Pandoc type name of an object userdata without borrowing it.
        #[inline(never)]
        fn type_name_any(userdata: &AnyUserData) -> Option<&'static str> {
            let type_id = userdata.type_id()?;
            $(
                if type_id == std::any::TypeId::of::<Object<$kind>>() {
                    return Some($name);
                }
            )*
            None
        }

        /// Calls `f` with the base of the object in `userdata`.
        #[inline(never)]
        fn with_any_dyn(userdata: &AnyUserData, f: &mut dyn FnMut(&Node)) -> bool {
            let Some(type_id) = userdata.type_id() else {
                return false;
            };
            $(
                if type_id == std::any::TypeId::of::<Object<$kind>>() {
                    if let Ok(object) = userdata.borrow::<Object<$kind>>() {
                        f(&object.node);
                        return true;
                    }
                    return false;
                }
            )*
            false
        }

        /// Makes a userdata value for `node`, with the type of its name.
        #[inline(never)]
        pub(crate) fn new_object(lua: &Lua, node: Node) -> mlua::Result<Value> {
            match node.type_name() {
                $($name => create_object::<$kind>(lua, node),)*
                other => Err(mlua::Error::runtime(format!("no object type {}", other))),
            }
        }

        /// Returns one lightweight sample userdata per AST object kind so a
        /// pooled state can snapshot their `mlua` metatables directly.
        pub(crate) fn sample_objects(lua: &Lua) -> mlua::Result<Vec<Value>> {
            use crate::tree::{
                SAttr, SAttributeList, SBlock, SCaption, SCell, SCitation, SInline, SInlineKind,
                SPandoc, SRow, STableBody, STableFoot, STableHead, SVersion,
            };
            use weavon_ast::{
                Attr, Block, Caption, Cell, Citation, CitationMode, ListAttributes, Pandoc, Row,
                TableBody, TableFoot, TableHead,
            };

            let dummy_inline = SInline::new_lua(lua, SInlineKind::Space)?;
            let dummy_block = SBlock::from_ast(lua, &Block::HorizontalRule)?;
            let dummy_pandoc = SPandoc::from_ast(lua, &Pandoc::default())?;
            let dummy_attr = SAttr::new_lua(lua, Attr::default())?;
            let dummy_attr_list = SAttributeList::new_lua(lua, Vec::new())?;
            let dummy_citation = SCitation::from_ast(
                lua,
                &Citation {
                    id: Text::default(),
                    prefix: Vec::new(),
                    suffix: Vec::new(),
                    mode: CitationMode::NormalCitation,
                    note_num: 0,
                    hash: 0,
                },
            )?;
            let dummy_cell = SCell::from_ast(lua, &Cell::default())?;
            let dummy_row = SRow::from_ast(lua, &Row::default())?;
            let dummy_head = STableHead::from_ast(lua, &TableHead::default())?;
            let dummy_foot = STableFoot::from_ast(lua, &TableFoot::default())?;
            let dummy_body = STableBody::from_ast(lua, &TableBody::default())?;
            let dummy_caption = SCaption::from_ast(lua, &Caption::default())?;
            let dummy_version = SVersion::new_lua(lua, vec![1])?;

            let nodes = [
                Node::Inline(dummy_inline),
                Node::Block(dummy_block),
                Node::Pandoc(dummy_pandoc),
                Node::Attr(dummy_attr),
                Node::AttributeList(dummy_attr_list),
                Node::Citation(dummy_citation),
                Node::ListAttributes(ListAttributes::default()),
                Node::Cell(dummy_cell),
                Node::Row(dummy_row),
                Node::TableHead(dummy_head),
                Node::TableFoot(dummy_foot),
                Node::TableBody(dummy_body),
                Node::Caption(dummy_caption),
                Node::Version(dummy_version),
            ];
            let mut out = Vec::with_capacity(nodes.len());
            for node in nodes {
                out.push(new_object(lua, node)?);
            }
            Ok(out)
        }
    };
}

fn create_object<K: Kind>(lua: &Lua, node: Node) -> mlua::Result<Value> {
    lua.create_userdata(Object::<K> {
        node,
        kind: PhantomData,
    })
    .map(Value::UserData)
}

kinds! {
    InlineKind: "Inline" ["__eq"],
    BlockKind: "Block" ["__eq"],
    PandocKind: "Pandoc" ["__eq", "__concat"],
    AttrKind: "Attr" ["__eq"],
    AttributeListKind: "AttributeList" ["__eq", "__len"],
    CitationKind: "Citation" ["__eq"],
    ListAttributesKind: "ListAttributes" ["__eq"],
    CellKind: "Cell" ["__eq"],
    RowKind: "Row" ["__eq"],
    TableHeadKind: "TableHead" ["__eq"],
    TableFootKind: "TableFoot" ["__eq"],
    TableBodyKind: "TableBody" ["__eq"],
    CaptionKind: "Caption" ["__eq"],
    VersionKind: "Version" ["__eq", "__len", "__lt", "__le"],
}

/// The metamethods that the prelude defines for each type.
///
/// They are Lua functions or C functions, not Rust functions, because `mlua`
/// raises an error of a Rust function as a userdata value, and a script must
/// get a string.
const METAMETHODS: [&str; 4] = ["__index", "__newindex", "__tostring", "__pairs"];

#[inline(never)]
fn meta_field_value(lua: &Lua, type_name: &str, method: Option<&str>) -> mlua::Result<Value> {
    match method {
        Some(name) => {
            let metamethods: Table =
                lua.named_registry_value(&weavon_ast::join_text!("weavon.typed.", type_name))?;
            crate::push::get_value(&metamethods, name)
        }
        None => lua.create_string(type_name).map(Value::String),
    }
}

fn make_meta_getter(
    type_name: &'static str,
    method: Option<&'static str>,
) -> impl Fn(&Lua) -> mlua::Result<Value> + 'static {
    move |lua| meta_field_value(lua, type_name, method)
}

pub(crate) fn typed_fields<T: UserData, F: UserDataFields<T>>(
    fields: &mut F,
    type_name: &'static str,
    extra: &'static [&'static str],
) {
    for &name in METAMETHODS.iter().chain(extra) {
        fields.add_meta_field_with(name, make_meta_getter(type_name, Some(name)));
    }
    fields.add_meta_field_with("__name", make_meta_getter(type_name, None));
}

impl<K: Kind> UserData for Object<K> {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        typed_fields(fields, K::NAME, K::EXTRA);
    }
}

/// Returns the Pandoc type name of an object without borrowing its contents.
pub(crate) fn node_type_name(value: &Value) -> Option<&'static str> {
    match value {
        Value::UserData(userdata) => type_name_any(userdata),
        _ => None,
    }
}

/// Calls `f` with the base of an object. Returns `None` when `value` is not
/// an object of this crate.
pub(crate) fn with_node<R>(value: &Value, f: impl FnOnce(&Node) -> R) -> Option<R> {
    let Value::UserData(userdata) = value else {
        return None;
    };
    let mut f = Some(f);
    let mut out = None;
    with_any_dyn(userdata, &mut |node| {
        if let Some(f) = f.take() {
            out = Some(f(node));
        }
    });
    out
}

/// Reads the key-value pairs of an `AttributeList` object.
#[inline(never)]
pub(crate) fn attribute_list_pairs(value: &Value) -> Option<Vec<(Text, Text)>> {
    let Value::UserData(userdata) = value else {
        return None;
    };
    let object = userdata.borrow::<Object<AttributeListKind>>().ok()?;
    match &object.node {
        Node::AttributeList(pairs) => Some(pairs.get().to_vec()),
        _ => None,
    }
}

/// Replaces the key-value pairs of an `AttributeList` object.
#[inline(never)]
pub(crate) fn set_attribute_list(value: &Value, pairs: SAttributeList) -> bool {
    let Value::UserData(userdata) = value else {
        return false;
    };
    let Ok(mut object) = userdata.borrow_mut::<Object<AttributeListKind>>() else {
        return false;
    };
    object.node = Node::AttributeList(pairs);
    true
}

/// Returns the caching table of an object when it exists.
pub(crate) fn cache_of(userdata: &AnyUserData) -> Option<Table> {
    match userdata.user_value::<Value>() {
        Ok(Value::Table(table)) => Some(table),
        _ => None,
    }
}

/// Returns the caching table of an object. Makes the table when the object
/// has none.
pub(crate) fn ensure_cache(lua: &Lua, userdata: &AnyUserData) -> mlua::Result<Table> {
    if let Some(table) = cache_of(userdata) {
        return Ok(table);
    }
    let table = lua.create_table()?;
    userdata.set_user_value(table.clone())?;
    Ok(table)
}

/// Returns the constructor name of a block, which is its `tag`.
pub(crate) fn block_tag(block: &Block) -> &'static str {
    match block {
        Block::Plain(_) => "Plain",
        Block::Para(_) => "Para",
        Block::LineBlock(_) => "LineBlock",
        Block::CodeBlock(..) => "CodeBlock",
        Block::RawBlock(..) => "RawBlock",
        Block::BlockQuote(_) => "BlockQuote",
        Block::OrderedList(..) => "OrderedList",
        Block::BulletList(_) => "BulletList",
        Block::DefinitionList(_) => "DefinitionList",
        Block::Header(..) => "Header",
        Block::HorizontalRule => "HorizontalRule",
        Block::Table(_) => "Table",
        Block::Figure(..) => "Figure",
        Block::Div(..) => "Div",
    }
}

impl Cx<'_> {
    pub(crate) fn object(&self, type_name: &str, value: &Value) -> Peek<Node> {
        let node = self.object_value(type_name, value)?;
        crate::bridge::ensure_stack(node.stats().child_height as usize)?;
        Ok(node)
    }

    fn object_value(&self, type_name: &str, value: &Value) -> Peek<Node> {
        let base = || {
            with_node(value, |node| self.clone_node(node))
                .unwrap_or_else(|| Err(mismatch(type_name, value)))
        };
        if node_type_name(value) != Some(type_name) {
            return Err(mismatch(type_name, value));
        }
        let Value::UserData(userdata) = value else {
            return base();
        };
        if type_name == "Version" {
            if let Some(cache) = cache_of(userdata) {
                let mut parts = Vec::new();
                for index in 1.. {
                    let item = crate::push::raw_get_index(&cache, index)?;
                    if item.is_nil() {
                        break;
                    }
                    parts.push(self.integral(&item)?);
                }
                return Ok(Node::Version(SVersion::new_lua(self.lua, parts)?));
            }
            return base();
        }
        let Some(cache) = cache_of(userdata).filter(|cache| !cache.is_empty()) else {
            return base();
        };
        let address = userdata.to_pointer() as usize;
        let Some(active) = active_objects(self.lua) else {
            return Err(PeekError::throw(
                "internal error: no list of active objects".into(),
            ));
        };
        if active.shallow.get() {
            return self.apply_cache(&active, base()?, address, &cache);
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
                    return self.apply_cache(&active, node, address, &cache);
                }
                // A converter of Lua code can give a new value at each call, so
                // each occurrence converts again, in order.
                ChangedObjects::NoneOrConverter => {
                    return self.apply_cache(&active, node, address, &cache);
                }
                ChangedObjects::TooDeep => {
                    return Err(PeekError::throw(depth_message(self.max_depth)));
                }
            };
            let _conversion = ConversionCache::install(&active);
            for index in 1..=order.raw_len() {
                let value = crate::push::raw_get_index(&order, index)?;
                if let Some(type_name) = node_type_name(&value) {
                    // Errors are cached per inner object in `converted` so an outer
                    // chain deeper than MAX_ACTIVE_OBJECTS still surfaces the exact
                    // inner error without triggering the recursion bound (I-LUA-21).
                    let _ = self.object(type_name, &value);
                    self.check_budget()?;
                }
            }
            return self.apply_cache(&active, node, address, &cache);
        }
        let result = self.apply_cache(&active, node, address, &cache);
        active.store(address, result.clone());
        result
    }

    fn apply_cache(
        &self,
        active: &ActiveObjects,
        mut node: Node,
        address: usize,
        cache: &Table,
    ) -> Peek<Node> {
        let _active = ActiveObject::enter(active, address)?;
        let mut properties = Vec::new();
        cache.for_each(|key: Value, value: Value| {
            properties.push((key, value));
            Ok(())
        })?;
        for (key, value) in &properties {
            if let Value::String(key) = key {
                node = set_property(self, node, &key.text(), value)?;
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
