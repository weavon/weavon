use weavon_cos::{CosDoc, Dict, Indirect, Object, PdfString};

use crate::error::{Result, TrustError};

pub(crate) type Step<T> = std::result::Result<T, Failed>;

#[derive(Debug)]
pub(crate) struct Failed;

const STRING_BYTES_PER_VALUE: usize = 16;

#[derive(Debug)]
pub(crate) struct Budget {
    left: usize,
    reason: Option<TrustError>,
}

impl Budget {
    pub(crate) fn new(max_values: usize) -> Self {
        Budget {
            left: max_values,
            reason: None,
        }
    }

    pub(crate) fn take(&mut self, values: usize) -> Step<()> {
        let Some(left) = self.left.checked_sub(values) else {
            self.reason.take();
            return Err(Failed);
        };
        self.left = left;
        Ok(())
    }

    pub(crate) fn fail(&mut self, reason: TrustError) -> Failed {
        self.reason = Some(reason);
        Failed
    }

    pub(crate) fn keep<T, E: Into<TrustError>>(
        &mut self,
        result: std::result::Result<T, E>,
    ) -> Step<T> {
        result.map_err(|error| self.fail(error.into()))
    }

    pub(crate) fn explain<T>(&mut self, step: Step<T>) -> Result<T> {
        let limit = TrustError::Limit("max_values");
        step.map_err(|Failed| self.reason.take().unwrap_or(limit))
    }

    pub(crate) fn unless_damaged<T>(&mut self, step: Step<T>) -> Step<Option<T>> {
        match step {
            Ok(value) => Ok(Some(value)),
            Err(Failed) => {
                self.reason
                    .take_if(|reason| reason.is_damage())
                    .ok_or(Failed)?;
                Ok(None)
            }
        }
    }

    pub(crate) fn resolve(&mut self, doc: &CosDoc<'_>, object: &Object) -> Step<Indirect> {
        let found = self.keep(doc.resolve(object))?;
        self.take(match &found {
            Indirect::Object(object) => weight(object),
            Indirect::Stream(stream) => dict_weight(&stream.dict),
        })?;
        Ok(found)
    }

    pub(crate) fn dict(&mut self, doc: &CosDoc<'_>, object: Option<&Object>) -> Step<Option<Dict>> {
        let Some(object) = object else {
            return Ok(None);
        };
        Ok(match self.resolve(doc, object)? {
            Indirect::Object(Object::Dict(dict)) => Some(dict),
            Indirect::Object(_) => None,
            Indirect::Stream(stream) => Some(stream.dict),
        })
    }

    pub(crate) fn entries(&mut self, doc: &CosDoc<'_>, object: Option<&Object>) -> Step<Dict> {
        Ok(self.dict(doc, object)?.unwrap_or_default())
    }

    pub(crate) fn array(&mut self, doc: &CosDoc<'_>, object: Option<&Object>) -> Step<Vec<Object>> {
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
    ) -> Step<Option<PdfString>> {
        let Some(object) = object else {
            return Ok(None);
        };
        Ok(match self.resolve(doc, object)? {
            Indirect::Object(Object::String(text)) => Some(text),
            _ => None,
        })
    }

    pub(crate) fn numbers(&mut self, doc: &CosDoc<'_>, object: Option<&Object>) -> Step<Vec<f64>> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_clears_stale_reason_so_limit_is_never_masked() {
        let mut budget = Budget::new(2);
        let _dropped = budget.fail(TrustError::Refused("stale"));
        let step = budget.take(3);
        assert!(matches!(
            budget.explain(step),
            Err(TrustError::Limit("max_values"))
        ));

        let mut budget = Budget::new(10);
        let err = budget.fail(TrustError::Refused("kept"));
        assert!(matches!(
            budget.explain::<()>(Err(err)),
            Err(TrustError::Refused("kept"))
        ));
    }
}
