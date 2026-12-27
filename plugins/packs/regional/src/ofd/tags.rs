//! The tags of a document. A tag names the objects of a page that show the
//! value of a field, for example the number of an invoice.

use std::borrow::Cow;
use std::collections::BTreeMap;

use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_kit::xml::children;
use weavon_plugin_sdk::Failure;

use super::elements::{Element, Elements, id};
use super::page::Drawing;
use super::{Package, child_text};
use crate::{Budget, Kept};

#[derive(Debug, Default)]
struct Field {
    name: String,
    values: Vec<Option<String>>,
}

#[derive(Debug, Default)]
pub(crate) struct Tags {
    fields: Vec<Field>,
    objects: BTreeMap<(u32, u32), Vec<(usize, usize)>>,
}

pub(crate) fn read(
    path: &str,
    package: &mut Package<'_>,
    budget: &mut Budget,
) -> Result<Kept<Tags>, Failure> {
    let mut tags: Kept<Tags> = Kept::default();
    let Some(list) = package.tree(path)? else {
        return Ok(tags);
    };
    for tag in children(list.root(), "CustomTag") {
        check_fuel(0)?;
        if let Some(target) = child_text(tag, "FileLoc") {
            let path = package.resolve(path, &target)?;
            package.elements(&path, |elements| match elements.child()? {
                Some(root) => tags.element(root, elements, budget),
                None => Ok(()),
            })?;
        }
    }
    Ok(tags)
}

impl Tags {
    fn element(
        &mut self,
        element: Element<'_>,
        elements: &mut Elements<'_>,
        budget: &mut Budget,
    ) -> Result<(), Failure> {
        budget.spend_tag(element.name())?;
        let number = self.fields.len();
        self.fields.push(Field {
            name: copy(element.name()),
            values: Vec::new(),
        });
        while let Some(child) = elements.child()? {
            let value = match child.name() {
                "ObjectRef" => {
                    let [page] = child.attributes(["PageRef"])?;
                    let object = id(Some(&elements.text()?));
                    budget.spend_tag("")?;
                    let values = self
                        .fields
                        .get(number)
                        .map_or(0, |field| field.values.len());
                    if let Some(object) = id(page).zip(object) {
                        let places = self.objects.entry(object).or_default();
                        places.push((number, values));
                    }
                    None
                }
                "ObjectData" => {
                    let text = elements.text()?;
                    budget.spend_tag(text.trim())?;
                    Some(copy(text.trim()))
                }
                _ => {
                    self.element(child, elements, budget)?;
                    continue;
                }
            };
            if let Some(field) = self.fields.get_mut(number) {
                field.values.push(value);
            }
        }
        Ok(())
    }

    pub(crate) fn find(
        &mut self,
        page: u32,
        drawings: &[Cow<'_, Drawing>],
        budget: &mut Budget,
    ) -> Result<(), Failure> {
        if self.objects.is_empty() {
            return Ok(());
        }
        for piece in drawings.iter().flat_map(|drawing| &drawing.pieces) {
            let places = piece
                .object
                .and_then(|object| self.objects.get(&(page, object)));
            for &(field, value) in places.into_iter().flatten() {
                budget.spend_tag(&piece.text)?;
                let field = self.fields.get_mut(field);
                if let Some(value) = field.and_then(|field| field.values.get_mut(value)) {
                    let value = value.get_or_insert_default();
                    if !value.is_empty() {
                        value.push(' ');
                    }
                    value.push_str(&piece.text);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn missing(&self) -> impl Iterator<Item = &str> {
        let fields = self.fields.iter();
        fields
            .filter(|field| field.values.contains(&None))
            .map(|field| field.name.as_str())
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = (&str, String)> {
        self.fields.iter().map(|field| {
            let values: Vec<&str> = field.values.iter().flatten().map(String::as_str).collect();
            (field.name.as_str(), values.join(" "))
        })
    }
}
