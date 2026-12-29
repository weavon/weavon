use mlua::{Table, Value};
use weavon_ast::{ColSpec, ColWidth, Format, Meta, MetaValue, Pandoc, Text};
use weavon_core::shared::IntoText;

use super::{
    Cx, Peek, PeekError, all_choices, could_not_read, depth_message, haskell_type_name,
    is_none_or_nil, metatable_name, mismatch, optional, or_else, retrieving,
};
use crate::tree::{Constructor, Field, Kind, Map, Node, value_stats};

impl Cx<'_> {
    /// Reads a value as the field type with this letter in the table of
    /// `tree/kind.rs`.
    pub(crate) fn field(&self, letter: u8, value: &Value) -> Peek<Field> {
        Ok(match letter {
            b'a' => self.attr(value)?.into_attr_field(),
            b'b' => Field::Nodes(self.stable_bodies(value)?),
            b'c' => Field::Nodes(self.list(value, |item| self.object("Citation", item))?),
            b'e' => Field::Meta(self.smeta(value)?),
            b'f' => Field::Node(self.object("TableFoot", value)?),
            b'h' => Field::Node(self.object("TableHead", value)?),
            b'k' => Field::Node(self.scaption_fuzzy(value)?),
            b'l' => Field::Node(self.list_attributes(value)?),
            b'n' => Field::Int(self.integral(value)?),
            b'p' => Field::Pairs(self.attribute_list(value)?),
            b'r' => Field::Format(Format(self.text(value)?)),
            b's' => Field::ColSpecs(self.list(value, |item| self.col_spec(item))?),
            b't' => Field::Text(self.text(value)?),
            b'x' => Field::Texts(self.list(value, |item| self.text(item))?),
            b'B' => Field::Blocks(self.sblocks_fuzzy(value)?),
            b'C' => Field::Nodes(self.list(value, |item| self.scell_fuzzy(item))?),
            b'D' => Field::Definitions(self.definitions(value)?),
            b'I' | b'S' => Field::Inlines(self.sinlines_fuzzy(value)?),
            b'L' => Field::Lines(self.list(value, |line| self.sinlines_fuzzy(line))?),
            b'M' => Field::Items(self.sitems_fuzzy(value)?),
            b'R' => Field::Nodes(self.list(value, |item| self.srow_fuzzy(item))?),
            letter => Field::Constructor(self.constructor(letter, value)?),
        })
    }

    /// Reads a constructor name of a type with no fields.
    pub(crate) fn constructor(&self, letter: u8, value: &Value) -> Peek<Constructor> {
        let text = self.text(value)?;
        Constructor::read(letter, text.trim()).ok_or_else(|| could_not_read(&text))
    }

    /// Reads a table that has the fields of a type. `order` gives the order in
    /// which Pandoc reads them.
    fn table_node(&self, kind: Kind, value: &Value, order: &[usize]) -> Peek<Node> {
        let mut fields = vec![Field::Nil; order.len()];
        for &index in order {
            if let Some(spec) = kind.fields().nth(index)
                && let Some(field) = fields.get_mut(index)
            {
                *field = self.table_field(value, spec.name, |v| self.field(spec.letter, v))?;
            }
        }
        Node::from_fields(self, kind, fields)
    }

    pub(crate) fn attribute_list(&self, value: &Value) -> Peek<Vec<(Text, Text)>> {
        match value {
            Value::UserData(_) => (self.object("AttributeList", value))
                .map(|node| node.pairs().unwrap_or_default().to_vec()),
            Value::Table(table) if table.raw_len() == 0 => {
                self.key_value_pairs(value, |k| self.text(k), |v| self.text(v))
            }
            Value::Table(_) => self.list(value, |item| {
                self.pair(item, |k| self.text(k), |v| self.text(v))
            }),
            _ => Err(PeekError::failure("unsupported type")),
        }
    }

    fn attr_node(&self, id: Text, classes: Vec<Text>, attributes: Vec<(Text, Text)>) -> Peek<Node> {
        let fields = [
            Field::Text(id),
            Field::Texts(classes),
            Field::Pairs(attributes),
        ];
        Node::new(self, Kind::Attr, fields)
    }

    fn attr_table(&self, value: &Value, table: &Table) -> Peek<Node> {
        if table.raw_len() > 0 {
            let id = self.index(table, 1, |item| self.text(item))?;
            let classes =
                optional(self.index(table, 2, |item| self.list(item, |class| self.text(class))))?;
            let attributes = optional(self.index(table, 3, |item| self.attribute_list(item)))?;
            return self.attr_node(
                id,
                classes.unwrap_or_default(),
                attributes.unwrap_or_default(),
            );
        }
        let pairs = retrieving(
            "HTML-like attributes",
            self.key_value_pairs(value, |k| self.text(k), |v| self.text(v)),
        )?;
        let find = |name: &str| pairs.iter().find(|(key, _)| key == name);
        let id = find("id").map(|(_, id)| id.clone()).unwrap_or_default();
        let mut classes = Vec::new();
        if let Some((_, class)) = find("class") {
            for class in class.split_whitespace() {
                self.charge(1, class.len())?;
                classes.push(class.into_text());
            }
        }
        let attributes = (pairs.into_iter())
            .filter(|(key, _)| key != "id" && key != "class")
            .collect();
        self.attr_node(id, classes, attributes)
    }

    /// Reads an attribute set: an `Attr` object, a string (the identifier)
    /// or a table.
    pub(crate) fn attr(&self, value: &Value) -> Peek<Node> {
        let read = || match value {
            Value::String(text) => self.attr_node(self.lua_text(text)?, Vec::new(), Vec::new()),
            Value::UserData(_) => self.object("Attr", value),
            Value::Table(table) => self.attr_table(value, table),
            other => Err(PeekError::failure(weavon_ast::join_text!(
                "Cannot get Attr from ",
                haskell_type_name(other)
            ))),
        };
        retrieving("Attr", read())
    }

    /// Reads the argument of the constructor `pandoc.Attr`.
    pub(crate) fn attr_arguments(&self, id: &Value, classes: &Value, pairs: &Value) -> Peek<Node> {
        match id {
            Value::String(text) => self.attr_node(
                self.lua_text(text)?,
                optional(self.list(classes, |class| self.text(class)))?.unwrap_or_default(),
                optional(self.attribute_list(pairs))?.unwrap_or_default(),
            ),
            Value::Table(table) => self.attr_table(id, table).map_err(PeekError::thrown),
            Value::UserData(_) => or_else(self.object("Attr", id), || {
                self.attr_node(Text::default(), Vec::new(), self.attribute_list(id)?)
            })
            .map_err(PeekError::thrown),
            other if is_none_or_nil(other) => {
                self.attr_node(Text::default(), Vec::new(), Vec::new())
            }
            other => Err(PeekError::throw(weavon_ast::join_text!(
                "Cannot create Attr from ",
                haskell_type_name(other)
            ))),
        }
    }

    /// Reads list attributes: an object or a table of three items.
    fn list_attributes(&self, value: &Value) -> Peek<Node> {
        let result = or_else(self.object("ListAttributes", value), || {
            let table = self.raw_table(value)?;
            let mut fields = Vec::with_capacity(3);
            for (index, spec) in Kind::ListAttributes.fields().enumerate() {
                let item = crate::push::raw_get_index(table, index + 1)?;
                fields.push(self.field(spec.letter, &item)?);
            }
            Node::from_fields(self, Kind::ListAttributes, fields)
        });
        retrieving("ListAttributes", all_choices(result))
    }

    /// Reads a shared caption: an object, a table with the field `long`, or blocks.
    fn scaption_fuzzy(&self, value: &Value) -> Peek<Node> {
        let caption = |long, short| Node::new(self, Kind::Caption, [Field::Blocks(long), short]);
        let result = or_else(self.object("Caption", value), || {
            let short =
                optional(self.table_field(value, "short", |item| self.sinlines_fuzzy(item)))?;
            let long = self.table_field(value, "long", |item| self.sblocks_fuzzy(item))?;
            caption(long, short.map_or(Field::Nil, Field::Inlines))
        });
        let result = or_else(result, || caption(self.sblocks_fuzzy(value)?, Field::Nil));
        let result = or_else(result, || {
            Err(mismatch(
                self.lua,
                "Caption, list of Blocks, or compatible element",
                value,
            ))
        });
        retrieving("Caption", result)
    }

    /// Reads a shared table cell: an object or a table with the cell fields.
    fn scell_fuzzy(&self, value: &Value) -> Peek<Node> {
        match value {
            Value::UserData(_) => self.object("Cell", value),
            Value::Table(_) => {
                self.charge(1, 0)?;
                self.table_node(Kind::Cell, value, &[4, 1, 2, 3, 0])
            }
            _ => Err(mismatch(self.lua, "Cell or table", value)),
        }
    }

    /// Reads a shared table row: an object or a pair of attributes and cells.
    fn srow_fuzzy(&self, value: &Value) -> Peek<Node> {
        match value {
            Value::UserData(_) => self.object("Row", value),
            Value::Table(_) => {
                self.charge(1, 0)?;
                let (attr, cells) = self.pair(
                    value,
                    |item| self.field(b'a', item),
                    |item| self.field(b'C', item),
                )?;
                Node::new(self, Kind::Row, [cells, attr])
            }
            _ => Err(mismatch(self.lua, "Row or table", value)),
        }
    }

    /// Reads a shared table body: an object or a table with the body fields.
    pub(crate) fn stable_body_fuzzy(&self, value: &Value) -> Peek<Node> {
        let result = match value {
            Value::UserData(_) => self.object("TableBody", value),
            Value::Table(_) => self.table_node(Kind::TableBody, value, &[3, 0, 1, 2]),
            _ => Err(mismatch(self.lua, "Cell or table", value)),
        };
        retrieving("TableBody", result)
    }

    /// Reads the `bodies` argument of `pandoc.Table`: one table body, or
    /// else a list of table bodies. <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> gives "all choices failed"
    /// when neither form converts.
    fn stable_bodies(&self, value: &Value) -> Peek<Vec<Node>> {
        let one = self.stable_body_fuzzy(value).map(|body| vec![body]);
        all_choices(or_else(one, || {
            self.list(value, |body| self.stable_body_fuzzy(body))
        }))
    }

    /// Reads the items of a definition list, or one item.
    fn definitions(&self, value: &Value) -> Peek<Vec<super::Definition>> {
        all_choices(or_else(
            self.list(value, |item| self.sdefinition_item(item)),
            || self.sdefinition_item(value).map(|item| vec![item]),
        ))
    }

    /// Reads a column specification: a pair of an alignment and a width.
    pub(crate) fn col_spec(&self, value: &Value) -> Peek<ColSpec> {
        let (align, width) = self.pair(
            value,
            |item| self.constructor(b'g', item),
            |item| {
                let width = retrieving("ColWidth", optional(self.real_float(item)))?;
                Ok(width.map_or(ColWidth::ColWidthDefault, ColWidth::ColWidth))
            },
        )?;
        Ok(ColSpec {
            align: (&Field::Constructor(align)).into(),
            width,
        })
    }

    pub(crate) fn smeta_value(&self, value: &Value, depth: usize) -> Peek<Field> {
        let mut seen = Vec::new();
        self.smeta_value_seen(value, depth, &mut seen)
    }

    pub(crate) fn meta_value(&self, value: &Value, depth: usize) -> Peek<MetaValue> {
        let value = self.smeta_value(value, depth)?;
        crate::tree::check_materialize_ast(self.lua, value_stats(&value))?;
        Ok(MetaValue::from(&value))
    }

    fn smeta_value_seen(&self, value: &Value, depth: usize, seen: &mut Vec<usize>) -> Peek<Field> {
        if depth > self.max_depth {
            return Err(PeekError::throw(depth_message(self.max_depth)));
        }
        self.charge(1, 0)?;
        let mut read = || match value {
            Value::Boolean(flag) => Ok(Field::Bool(*flag)),
            Value::String(text) => self.lua_text(text).map(Field::Text),
            Value::Integer(number) => {
                let text = number.to_string();
                self.charge(1, text.len())?;
                Ok(Field::Text(text.into_text()))
            }
            Value::Number(number) => {
                let text = weavon_ast::json::show_double(*number);
                self.charge(1, text.len())?;
                Ok(Field::Text(text.into_text()))
            }
            Value::UserData(_) => {
                or_else(self.sinline(value).map(|x| Field::Inlines(vec![x])), || {
                    self.sblock(value).map(|x| Field::Blocks(vec![x]))
                })
            }
            Value::Table(table) => {
                let ptr = table.to_pointer() as usize;
                let mt = metatable_name(table);
                let is_list = matches!(mt.as_deref(), Some("Inlines" | "Blocks" | "List"))
                    || table.raw_len() > 0;
                if seen.contains(&ptr) {
                    let message = if is_list {
                        "stack overflow (retrieving a list)"
                    } else {
                        "stack overflow (retrieving key-value pairs)"
                    };
                    return Err(PeekError::throw(message.to_string()));
                }
                seen.push(ptr);
                let result = match mt.as_deref() {
                    Some("Inlines") => self.sinlines_fuzzy(value).map(Field::Inlines),
                    Some("Blocks") => self.sblocks_fuzzy(value).map(Field::Blocks),
                    Some("List") => self
                        .list(value, |item| self.smeta_value_seen(item, depth + 1, seen))
                        .map(Field::List),
                    _ if table.raw_len() == 0 => self
                        .map(value, |item| self.smeta_value_seen(item, depth + 1, seen))
                        .map(|map| Field::Map(Box::new(map))),
                    _ => {
                        let inlines = self
                            .list(value, |item| self.sinline(item))
                            .map(Field::Inlines);
                        let result = or_else(inlines, || {
                            self.list(value, |item| self.sblock(item))
                                .map(Field::Blocks)
                        });
                        or_else(result, || {
                            self.list(value, |item| self.smeta_value_seen(item, depth + 1, seen))
                                .map(Field::List)
                        })
                    }
                };
                seen.pop();
                result
            }
            _ => Err(PeekError::failure("could not get meta value")),
        };
        retrieving("MetaValue", read())
    }

    /// Reads shared metadata of a document: a table with string keys.
    pub(crate) fn smeta(&self, value: &Value) -> Peek<Box<Map>> {
        let _scope = self.begin_conversion();
        let mut seen = Vec::new();
        if let Value::Table(table) = value {
            seen.push(table.to_pointer() as usize);
        }
        retrieving(
            "Meta",
            self.map(value, |item| self.smeta_value_seen(item, 1, &mut seen)),
        )
        .map(Box::new)
    }

    /// Reads the metadata of a document as `weavon_ast::Meta`.
    pub(crate) fn meta(&self, value: &Value) -> Peek<Meta> {
        let meta = Field::Meta(self.smeta(value)?);
        crate::tree::check_materialize_ast(self.lua, value_stats(&meta))?;
        Ok(Meta::from(&meta))
    }

    /// Reads a shared `Pandoc` object (`O(1)` when unmodified).
    pub(crate) fn spandoc(&self, value: &Value) -> Peek<Node> {
        let _scope = self.begin_conversion();
        retrieving("Pandoc", self.object("Pandoc", value))
    }

    /// Reads a `Pandoc` object as `weavon_ast::Pandoc`.
    pub(crate) fn pandoc(&self, value: &Value) -> Peek<Pandoc> {
        self.spandoc(value).map(|doc| Pandoc::from(&doc))
    }
}
