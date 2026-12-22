use weavon_cos::{CosDoc, Dict, Indirect, Object, PdfString};

use crate::error::{Result, TrustError};

const STRING_BYTES_PER_VALUE: usize = 16;

#[derive(Debug)]
pub(crate) struct Budget {
    left: usize,
}

impl Budget {
    pub(crate) fn new(max_values: usize) -> Self {
        Budget { left: max_values }
    }

    pub(crate) fn take(&mut self, values: usize) -> Result<()> {
        self.left = self
            .left
            .checked_sub(values)
            .ok_or(TrustError::Limit("max_values"))?;
        Ok(())
    }

    pub(crate) fn resolve(&mut self, doc: &CosDoc<'_>, object: &Object) -> Result<Indirect> {
        let found = doc.resolve(object)?;
        self.take(match &found {
            Indirect::Object(object) => weight(object),
            Indirect::Stream(stream) => dict_weight(&stream.dict),
        })?;
        Ok(found)
    }

    pub(crate) fn dict(
        &mut self,
        doc: &CosDoc<'_>,
        object: Option<&Object>,
    ) -> Result<Option<Dict>> {
        let Some(object) = object else {
            return Ok(None);
        };
        Ok(match self.resolve(doc, object)? {
            Indirect::Object(Object::Dict(dict)) => Some(dict),
            Indirect::Object(_) => None,
            Indirect::Stream(stream) => Some(stream.dict),
        })
    }

    pub(crate) fn array(
        &mut self,
        doc: &CosDoc<'_>,
        object: Option<&Object>,
    ) -> Result<Vec<Object>> {
        let Some(object) = object else {
            return Ok(Vec::new());
        };
        Ok(match self.resolve(doc, object)? {
            Indirect::Object(Object::Array(items)) => items,
            _ => Vec::new(),
        })
    }

    pub(crate) fn text(
        &mut self,
        doc: &CosDoc<'_>,
        object: Option<&Object>,
    ) -> Result<Option<PdfString>> {
        let Some(object) = object else {
            return Ok(None);
        };
        Ok(match self.resolve(doc, object)? {
            Indirect::Object(Object::String(text)) => Some(text),
            _ => None,
        })
    }

    pub(crate) fn numbers(
        &mut self,
        doc: &CosDoc<'_>,
        object: Option<&Object>,
    ) -> Result<Vec<f64>> {
        let mut found = Vec::new();
        for item in self.array(doc, object)? {
            let item = self.resolve(doc, &item)?;
            found.extend(item.as_object().and_then(Object::as_number));
        }
        Ok(found)
    }
}

fn weight(object: &Object) -> usize {
    1 + match object {
        Object::Array(items) => items.iter().map(weight).sum(),
        Object::Dict(dict) => dict_weight(dict),
        Object::String(string) => string.bytes.len() / STRING_BYTES_PER_VALUE,
        _ => 0,
    }
}

fn dict_weight(dict: &Dict) -> usize {
    1 + dict.iter().map(|(_, value)| weight(value)).sum::<usize>()
}
