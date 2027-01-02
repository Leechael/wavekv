//! The bytes that a state's digest is the hash of.
//!
//! `formal/rattle` proves from this file that different states give different bytes. Its
//! contract has to change with it. So do the digests, and nodes of different versions
//! would never agree again.

use super::Sink;
use crate::types::Entry;
use std::collections::BTreeMap;

/// Every variable-width field has its length first, so that no two distinct states can
/// produce the same byte stream (e.g. a key `"ab"` with an empty value cannot collide with
/// a key `"a"` whose value is `"b"`).
pub(super) fn encode<S: Sink>(data: &BTreeMap<String, Entry>, out: &mut S) {
    for (key, entry) in data {
        out.take(&(key.len() as u32).to_le_bytes());
        out.take(key.as_bytes());
        out.take(&entry.meta.node.to_le_bytes());
        out.take(&entry.meta.seq.to_le_bytes());
        out.take(&entry.meta.timestamp.to_le_bytes());
        match &entry.value {
            None => out.take(&[0x00]),
            Some(value) => {
                out.take(&[0x01]);
                out.take(&(value.len() as u32).to_le_bytes());
                out.take(value);
            }
        }
    }
}
