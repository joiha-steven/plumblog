//! Section flags and order in the memory store (what `tags.section_order` holds in D1).

use plumblog_model::{Result, TagId};

use super::{State, not_found};
use crate::{MAX_SECTIONS, Tag};

impl State {
    /// The sections, ordered by `(section_order, id)`.
    pub(super) fn sections(&self) -> Vec<Tag> {
        let mut all: Vec<Tag> = self
            .tags
            .values()
            .filter(|t| t.section_order.is_some())
            .cloned()
            .collect();
        all.sort_by_key(|t| (t.section_order, t.id));
        all
    }

    pub(super) fn set_tag_section(&mut self, id: TagId, on: bool) -> Result<()> {
        let tag = self.tags.get(&id).ok_or_else(|| not_found("tag", id.0))?;
        if tag.section_order.is_some() == on {
            return Ok(());
        }
        let current = self.sections();
        let order = if on {
            if current.len() >= MAX_SECTIONS {
                return Err(crate::section_limit());
            }
            Some(current.last().and_then(|t| t.section_order).unwrap_or(0) + 1)
        } else {
            None
        };
        if let Some(t) = self.tags.get_mut(&id) {
            t.section_order = order;
        }
        self.bump();
        Ok(())
    }

    pub(super) fn set_sections(&mut self, ids: &[TagId]) -> Result<()> {
        if let Some(id) = ids.iter().find(|i| !self.tags.contains_key(i)) {
            return Err(not_found("tag", id.0));
        }
        let now: Vec<TagId> = self.sections().iter().map(|t| t.id).collect();
        if now == ids {
            return Ok(());
        }
        for t in self.tags.values_mut() {
            let place = ids.iter().position(|i| *i == t.id);
            t.section_order = place.map(|p| i64::try_from(p).unwrap_or(i64::MAX - 1) + 1);
        }
        self.bump();
        Ok(())
    }
}
