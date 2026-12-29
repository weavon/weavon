use super::*;
pub(super) fn check_page_order(
    page_in: &PageInput,
    prev_page: u64,
    max_pages: u64,
    pp: &str,
) -> Result<()> {
    if page_in.page == 0 || page_in.page <= prev_page {
        return Err(Error::SemanticViolation {
            path: format!("{pp}.page"),
            detail: format!(
                "page numbers must be strictly ascending, got {} after {prev_page}",
                page_in.page
            ),
        });
    }
    if page_in.page > max_pages {
        return Err(Error::SemanticViolation {
            path: format!("{pp}.page"),
            detail: format!(
                "page {} exceeds max declared page_count {max_pages}",
                page_in.page
            ),
        });
    }
    Ok(())
}

pub(crate) fn check_subset(
    page_subset: &Option<Vec<u64>>,
    page_numbers: &BoundedVec<u64>,
    max_pages: u64,
) -> Result<()> {
    if let Some(subset) = page_subset {
        if subset.is_empty() {
            return Err(Error::SchemaViolation {
                path: "$.page_subset".to_string(),
                detail: "page_subset must be non-empty when present".to_string(),
            });
        }
        for (idx, &pno) in subset.iter().enumerate() {
            if pno == 0 || pno > max_pages {
                return Err(Error::SemanticViolation {
                    path: format!("$.page_subset[{idx}]"),
                    detail: format!("page {pno} out of bounds 1..={max_pages}"),
                });
            }
            if idx > 0 && pno <= subset[idx - 1] {
                return Err(Error::SemanticViolation {
                    path: format!("$.page_subset[{idx}]"),
                    detail: "page_subset must be strictly ascending".to_string(),
                });
            }
        }
        if page_numbers.as_ref() != subset.as_slice() {
            return Err(Error::SemanticViolation {
                path: "$.pages".to_string(),
                detail: format!(
                    "page_subset requires pages {subset:?}, got {:?}",
                    page_numbers.as_ref()
                ),
            });
        }
    } else {
        let complete = page_numbers.len() as u64 == max_pages
            && page_numbers
                .iter()
                .enumerate()
                .all(|(i, &p)| p == i as u64 + 1);
        if !complete {
            return Err(Error::SemanticViolation {
                path: "$.pages".to_string(),
                detail: format!(
                    "whole-document comparison requires complete pages 1..={max_pages}, got {:?}",
                    page_numbers.as_ref()
                ),
            });
        }
    }

    Ok(())
}
