//! Which entries of a merge batch win, decided before any of them is applied.
//!
//! `formal/rattle` proves from this file that setting the winners afterwards gives the same
//! state as merging the entries one by one. Its contracts have to change with it.

use super::{Change, Winners};
use crate::lww::beats;
use crate::types::Entry;
use std::collections::{BTreeMap, HashMap};

pub(super) fn entry_storage_bytes(entry: &Entry) -> usize {
    entry.key.len() + entry.value.as_ref().map_or(0, Vec::len)
}

impl Winners {
    pub(super) fn empty() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
        }
    }

    pub(super) fn winner(&self, key: &str) -> Option<&Entry> {
        let at = *self.index.get(key)?;
        self.entries.get(at)
    }

    /// Stage `entry` if it beats what its key holds after the entries before it: the
    /// winner so far, or else what is in `data`.
    pub(super) fn offer(&mut self, data: &BTreeMap<String, Entry>, entry: Entry) -> Option<Change> {
        let previous = self.winner(&entry.key).or_else(|| data.get(&entry.key));
        if !beats(previous, &entry) {
            return None;
        }
        let change = Change {
            bytes: entry_storage_bytes(&entry),
            replaced: previous.map(entry_storage_bytes),
        };
        self.place(entry);
        Some(change)
    }

    /// Put `entry` in the place of its key's winner, or after the others.
    fn place(&mut self, entry: Entry) {
        match self.index.get(&entry.key) {
            Some(at) => self.entries[*at] = entry,
            None => {
                self.index.insert(entry.key.clone(), self.entries.len());
                self.entries.push(entry);
            }
        }
    }

    pub(super) fn into_entries(self) -> Vec<Entry> {
        self.entries
    }
}
