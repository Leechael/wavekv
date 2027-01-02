#!/usr/bin/env python3
"""Make one wrong edit at a time to wavekv/src. verify.sh has to refuse it for the reason given, or rustc where that is the reason.

    negatives.py [PATTERN]    only the edits whose name matches

It edits the files in place and puts them back.
"""

import pathlib
import re
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
SOURCE = HERE.parents[1] / "wavekv/src"
FREE = "        self.index_remove_for_key(&entry.key);\n"
META = "        let meta = entry.meta;\n"
SLOT = "        *slot = (*slot).max(seq);\n"
STAMP = "now.max(existing.meta.timestamp.saturating_add(1))"
SPENT = "self.next_seq.max(entry.meta.seq.saturating_add(1))"
NEXT_SEQ = f"        if entry.meta.node == self.id {{\n            self.next_seq = {SPENT};\n        }}\n"
END = "        self.data.insert(entry.key.clone(), entry);\n"
PLACE = "        self.place(entry);\n"
ADD = "            log.append(&ops)?;\n"
TAIL = "            if let Some(tail) = self.tail.as_mut() {\n                tail.extend_from_slice(&ops);\n            }\n"
CUT = "(Some(log), Some(tail), Some(saved)) => log.replace(&tail, saved),"
CLOSE = "                .remove(&(existing.meta.node, existing.meta.seq, key.to_string()));\n        }\n"
REMOVE = "        self.data.remove(key);\n"
REPORTED = "            let reported = *self.peer_acks.get(peer)?.get(&origin)?;\n"
FOUND = "                found.insert(key.clone(), entry.meta);\n"
ALONE = "            return due;\n"
DUE = "self.core.due(&peers, &mut self.gc_marked)"

# Name, file, the function and clause that refuse it or a text of the message, and the replacements
EDITS = [
    ("cmp_node_first", "lww.rs", "cmp returns", [("self.timestamp.cmp(&other.timestamp)", "self.node.cmp(&other.node)"), ("match self.node.cmp(&other.node) {\n                O", "match self.timestamp.cmp(&other.timestamp) {\n                O")]),
    ("cmp_without_seq", "lww.rs", "cmp returns", [("self.seq.cmp(&other.seq)", "Ordering::Equal")]),
    ("cmp_seq_reversed", "lww.rs", "cmp returns", [("self.seq.cmp(&other.seq)", "other.seq.cmp(&self.seq)")]),
    ("entries_swapped_less", "lww.rs", "compare_entries less", [("entry1.meta.cmp(&entry2.meta)", "entry2.meta.cmp(&entry1.meta)")]),
    ("entries_swapped_greater", "lww.rs", "compare_entries greater", [("entry1.meta.cmp(&entry2.meta)", "entry2.meta.cmp(&entry1.meta)")]),
    ("entries_by_timestamp", "lww.rs", "compare_entries equal", [("entry1.meta.cmp(&entry2.meta)", "entry1.meta.timestamp.cmp(&entry2.meta.timestamp)")]),
    ("beats_on_tie", "lww.rs", "beats newer", [("candidate) == std::cmp::Ordering::Less", "candidate) != std::cmp::Ordering::Greater")]),
    ("beats_reversed", "lww.rs", "beats newer", [("compare_entries(current, candidate)", "compare_entries(candidate, current)")]),
    ("beats_not_on_absence", "lww.rs", "beats empty", [("None => true", "None => false")]),
    ("stamp_not_above", "lww.rs", "stamp newer", [("timestamp.saturating_add(1)", "timestamp")]),
    ("stamp_min", "lww.rs", "stamp clock", [("now.max(", "now.min(")]),
    ("stamp_minute_ahead", "lww.rs", "stamp least", [("saturating_add(1)", "saturating_add(60_000)")]),
    ("stamp_ahead_of_clock", "lww.rs", "⟦held ≡ None → result ≡ now⟧", [("None => now", "None => now.saturating_add(1)")]),
    ("free_next_seq", "ops/apply.rs", "index_remove_for_key frees", [("existing.meta.seq,", "existing.meta.seq.saturating_add(1),")]),
    ("free_own_id", "ops/apply.rs", "index_remove_for_key others", [(".remove(&(existing.meta.node,", ".remove(&(self.id,")]),
    ("free_drops_data", "ops/apply.rs", "index_remove_for_key data", [(CLOSE, CLOSE + "        self.data.remove(key);\n")]),
    ("free_drops_ack", "ops/apply.rs", "index_remove_for_key rest", [(CLOSE, CLOSE + "        self.acks.remove(&self.id);\n")]),
    ("set_under_other_key", "ops/apply.rs", "set holds", [("self.data.insert(entry.key.clone()", "self.data.insert(String::new().clone()")]),
    ("set_drops_others", "ops/apply.rs", "set keeps", [(END, END + "        self.data.remove(\"\");\n")]),
    ("set_indexes_own_id", "ops/apply.rs", "set indexes", [(".insert((entry.meta.node,", ".insert((self.id,")]),
    ("set_frees_other_slot", "ops/apply.rs", "set frees", [("for_key(&entry.key)", "for_key(&String::new())")]),
    ("set_drops_index", "ops/apply.rs", "set others", [(END, END + "        self.origin_index.clear();\n")]),
    ("set_seq_not_spent", "ops/apply.rs", "set spent", [("entry.meta.seq.saturating_add(1)", "entry.meta.seq")]),
    ("set_seq_lowered", "ops/apply.rs", "set grows", [(SPENT, "entry.meta.seq.saturating_add(1)")]),
    ("set_seq_to_the_end", "ops/apply.rs", "set least", [(SPENT, "u64::MAX")]),
    ("set_any_node", "ops/apply.rs", "set foreign", [(NEXT_SEQ, f"        self.next_seq = {SPENT};\n")]),
    ("set_raises_ack", "ops/apply.rs", "set rest", [(FREE, META + FREE), (END, END + "        self.acks.insert(meta.node, meta.seq);\n")]),
    ("set_clears_peer_acks", "ops/apply.rs", "set rest", [(END, END + "        self.peer_acks.clear();\n")]),
    ("set_adds_member", "ops/apply.rs", "set rest", [(FREE, META + FREE), (END, END + "        self.members.push(meta.node);\n")]),
    ("set_changes_id", "ops/apply.rs", "set rest", [(FREE, META + FREE), (END, END + "        self.id = meta.node;\n")]),
    ("ack_lowered", "ops/apply.rs", "bump_ack raises", [("(*slot).max(seq)", "seq")]),
    ("ack_reset_at_the_end", "ops/apply.rs", "bump_ack grows", [("(*slot).max(seq)", "if seq == u64::MAX { 0 } else { (*slot).max(seq) }")]),
    ("ack_drops_own", "ops/apply.rs", "bump_ack others", [(SLOT, SLOT + "        if origin != self.id {\n            self.acks.remove(&self.id);\n        }\n")]),
    ("ack_forgets_peer", "ops/apply.rs", "bump_ack rest", [(SLOT, SLOT + "        self.peer_acks.remove(&origin);\n")]),
    ("size_without_key", "node/winners.rs", "entry_storage_bytes size", [("entry.key.len() + ", "")]),
    ("empty_with_index", "node/winners.rs", "empty sound", [("index: HashMap::new()", "index: HashMap::from([(String::new(), 0)])")]),
    ("empty_with_entry", "node/winners.rs", "empty none", [("entries: Vec::new()", "entries: vec![Entry {\n                key: String::new(),\n                value: None,\n                meta: crate::types::Metadata {\n                    node: 0,\n                    seq: 0,\n                    timestamp: 0,\n                },\n            }]")]),
    ("winner_of_other_key", "node/winners.rs", "winner found", [("self.entries.get(at)", "self.entries.get(at.saturating_sub(1))")]),
    ("offer_forgets_index", "node/winners.rs", "offer sound", [(PLACE, PLACE + "        self.index.clear();\n")]),
    ("offer_against_data_only", "node/winners.rs", "offer step", [("self.winner(&entry.key).or_else(|| data.get(&entry.key))", "data.get(&entry.key)")]),
    ("offer_against_data_first", "node/winners.rs", "offer step", [("self.winner(&entry.key).or_else(|| data.get(&entry.key))", "data.get(&entry.key).or_else(|| self.winner(&entry.key))")]),
    ("offer_against_batch_only", "node/winners.rs", "offer step", [("self.winner(&entry.key).or_else(|| data.get(&entry.key))", "self.winner(&entry.key)")]),
    ("offer_keeps_older", "node/winners.rs", "offer step", [("if !beats(", "if beats(")]),
    ("offer_not_counted", "node/winners.rs", "offer change", [("        Some(change)", "        Some(change).filter(|it| it.bytes > 0)")]),
    ("offer_forgets_replaced", "node/winners.rs", "offer change", [("previous.map(entry_storage_bytes)", "None")]),
    ("place_index_off", "node/winners.rs", "place sound", [("self.entries.len())", "self.entries.len().saturating_sub(1))")]),
    ("place_drops_others", "node/winners.rs", "place placed", [("                self.entries.push", "                self.entries.clear();\n                self.entries.push")]),
    ("result_is_empty", "node/winners.rs", "into_entries applied", [("        self.entries\n    }", "        Vec::new()\n    }")]),
    # The pages of a delta
    ("delta_sends_acked", "delta/scan.rs", "compute_delta loop-scan-preserved-3", [("if seq <= ack", "if seq < ack")]),
    ("delta_jumps_too_far", "delta/scan.rs", "compute_delta loop-scan-preserved", [("ack.checked_add(1)", "ack.checked_add(2)")]),
    ("delta_jumps_to_next_origin", "delta/scan.rs", "compute_delta loop-scan-preserved", [("match ack.checked_add(1) {\n                Some(next) => (origin, next, String::new()),", "match ack.checked_add(1) {\n                Some(_) => (origin.saturating_add(1), 0, String::new()),")]),
    ("delta_jumps_to_same_item", "delta/scan.rs", "compute_delta loop-scan-smaller", [("match ack.checked_add(1) {\n                Some(next) => (origin, next, String::new()),", "match ack.checked_add(1) {\n                Some(_) => (origin, seq, String::new()),")]),
    ("delta_jumps_over_origin", "delta/scan.rs", "compute_delta loop-scan-preserved", [("                    Some(next_origin) => (next_origin, 0,", "                    Some(next_origin) => (next_origin, 2,")]),
    ("delta_restarts", "delta/scan.rs", "compute_delta loop-scan-init", [("match seq.checked_add(1) {\n            Some(next) => (origin, next, String::new()),", "match seq.checked_add(1) {\n            Some(next) => (NodeId::MIN, next, String::new()),")]),
    ("delta_repeats_cursor", "delta/scan.rs", "compute_delta loop-scan-init", [("match seq.checked_add(1) {\n            Some(next) => (origin, next, String::new()),", "match seq.checked_add(1) {\n            Some(_) => (origin, seq, String::new()),")]),
    ("delta_resumes_too_far", "delta/scan.rs", "compute_delta loop-scan-init", [("match seq.checked_add(1)", "match seq.checked_add(2)")]),
    ("delta_resumes_over_origin", "delta/scan.rs", "compute_delta loop-scan-init", [("                Some(next_origin) => (next_origin, 0, String::new()),\n                None => {\n                    return", "                Some(next_origin) => (next_origin, 2, String::new()),\n                None => {\n                    return")]),
    ("delta_cuts_within_seq", "delta/scan.rs", "compute_delta returns-then-bytes-max_bytes-clause-next", [("last != (origin, seq)", "last != (origin, seq) || last.1 == seq")]),
    ("delta_cuts_between_origins_only", "delta/scan.rs", "compute_delta loop-scan-preserved-3", [("last != (origin, seq)", "last.0 != origin")]),
    ("delta_stalls_on_large_entry", "delta/scan.rs", "compute_delta returns-then-bytes-max_bytes-clause-next", [("last_included.is_some_and", "last_included.or(Some((origin, 0))).is_some_and")]),
    ("delta_one_entry_more", "delta/scan.rs", "compute_delta loop-scan-preserved-3", [("entries.len() >= max_entries", "entries.len() > max_entries")]),
    ("delta_one_entry_less", "delta/scan.rs", "compute_delta returns-then-bytes-max_bytes-clause-next", [("entries.len() >= max_entries", "entries.len() + 1 >= max_entries")]),
    ("delta_byte_limit_too_late", "delta/scan.rs", "compute_delta loop-scan-preserved-3", [("bytes + weight > max_bytes", "bytes > max_bytes")]),
    ("delta_bytes_half_counted", "delta/scan.rs", "compute_delta loop-scan-preserved-3", [("bytes += weight", "bytes += weight / 2")]),
    ("delta_cursor_of_next", "delta/scan.rs", "compute_delta returns-then-bytes-max_bytes-clause-next", [("last_included.unwrap_or((origin, seq))", "last_included.map(|_| (origin, seq)).unwrap_or((origin, seq))")]),
    ("delta_cursor_of_first", "delta/scan.rs", "compute_delta loop-scan-preserved-3", [("last_included = Some((origin, seq));", "last_included = last_included.or(Some((origin, seq)));")]),
    ("delta_cut_is_last", "delta/scan.rs", "expected type `true ≡ false`", [("last: false", "last: true")]),
    ("delta_cut_without_page", "delta/scan.rs", "a tuple is checked against `elim known.filter.result", [("                    last: false,\n                }),", "                    last: false,\n                })\n                .filter(|page| page.last),")]),
    ("delta_drops_entries", "delta/scan.rs", "compute_delta loop-scan-preserved-3", [("entries.push(entry.clone());", "entries.push(entry.clone());\n        if entry.value.is_none() {\n            entries.clear();\n        }")]),
    ("weight_without_value", "delta/scan.rs", "entry_weight weight", [("entry.value.as_ref().map_or(0, |v| v.len()) + ", "")]),
    ("own_seq_lowered", "ops/apply.rs", "max_own_seq held", [("*seq)", "seq.saturating_sub(1))")]),
    ("own_seq_of_later_node", "ops/apply.rs", "max_own_seq held", [("self.id.checked_add(1)", "self.id.checked_add(2)")]),
    ("own_seq_of_earlier_node", "ops/apply.rs", "max_own_seq held", [("Bound::Included((self.id,", "Bound::Included((NodeId::MIN,")]),
    ("own_seq_without_any", "ops/apply.rs", "max_own_seq held", [(".unwrap_or(0)", ".unwrap_or(1)")]),
    ("own_seq_from_the_middle", "ops/apply.rs", "max_own_seq greatest", [("Bound::Included((self.id, 0,", "Bound::Included((self.id, 9,")]),
    # Tombstone collection and the digest
    ("clear_other_key", "ops/apply.rs", "clear gone", [(REMOVE, '        self.data.remove("");\n')]),
    ("clear_drops_others", "ops/apply.rs", "clear keeps", [(REMOVE, REMOVE + '        self.data.remove("");\n')]),
    ("clear_keeps_index", "ops/apply.rs", "clear frees", [("self.index_remove_for_key(key);", 'self.index_remove_for_key("");')]),
    ("clear_drops_index", "ops/apply.rs", "clear others", [(REMOVE, REMOVE + "        self.origin_index.clear();\n")]),
    ("clear_drops_ack", "ops/apply.rs", "clear rest", [(REMOVE, REMOVE + "        self.acks.remove(&self.id);\n")]),
    ("others_with_itself", "ops/gc.rs", "others loop-member-preserved", [("if *member != id {", "if *member >= id {")]),
    ("watermark_highest", "ops/gc.rs", "watermark loop-peer-preserved", [("low.min(reported)", "low.max(reported)")]),
    ("watermark_one_more", "ops/gc.rs", "watermark reached", [("Some(low)\n    }", "Some(low.saturating_add(1))\n    }")]),
    ("watermark_skips_silent_peer", "ops/gc.rs", "watermark loop-peer-preserved", [(REPORTED, "            let Some(acks) = self.peer_acks.get(peer) else {\n                continue;\n            };\n            let reported = *acks.get(&origin)?;\n")]),
    ("covered_one_early", "ops/gc.rs", "is_covered all", [("low >= meta.seq", "low.saturating_add(1) >= meta.seq")]),
    ("covered_without_ack", "ops/gc.rs", "is_covered all", [("None => false", "None => true")]),
    ("due_at_once", "ops/gc.rs", "due loop-key-2-preserved", [("                }\n" + FOUND, "                } else {\n                    due.push(key.clone());\n                }\n" + FOUND)]),
    ("due_twice", "ops/gc.rs", "found no proof of `known.after-if-is_none.due ≡ known.loop-key-2.due ++ known.in-Some-next", [("                    due.push(key.clone());\n                }\n" + FOUND, "                    due.push(key.clone());\n                    due.push(key.clone());\n                }\n" + FOUND)]),
    ("due_twice_alone", "ops/gc.rs", "due loop-key-preserved", [("due.push(key.clone());\n                }\n            }\n            return", "due.push(key.clone());\n                    due.push(key.clone());\n                }\n            }\n            return")]),
    ("due_live_entries", "ops/gc.rs", "found no proof of `known.if-is_some.due ≡ known.loop-key-2.due ++ known.in-Some-next", [(FOUND + "            }\n", FOUND + "            }\n            if entry.value.is_some() {\n                due.push(key.clone());\n            }\n")]),
    ("due_live_entries_alone", "ops/gc.rs", "due loop-key-preserved", [("due.push(key.clone());\n                }\n            }\n            return", "due.push(key.clone());\n                }\n                if entry.value.is_some() {\n                    due.push(key.clone());\n                }\n            }\n            return")]),
    ("due_keeps_old_marks", "ops/gc.rs", "due marks", [("*marks = found;", "marks.extend(found);")]),
    ("due_drops_marks_alone", "ops/gc.rs", "due alone", [(ALONE, "            marks.clear();\n" + ALONE)]),
    ("due_drops_keys", "ops/gc.rs", "due due", [("        *marks = found;\n", "        *marks = found;\n        due.clear();\n")]),
    ("encode_deleted_as_held", "digest/encoding.rs", "only where one has `0` (expected) and the other has `1` (found)", [("[0x00]", "[0x01]")]),
    ("encode_seq_twice", "digest/encoding.rs", "encode loop-key-preserved", [("entry.meta.timestamp.to", "entry.meta.seq.to")]),
    ("encode_other_length", "digest/encoding.rs", "encode loop-key-preserved", [("value.len() as u32", "key.len() as u32")]),
    ("encode_inner_key", "digest/encoding.rs", "encode loop-key-preserved", [("out.take(key.as_bytes())", "out.take(entry.key.as_bytes())")]),
    ("encode_more_at_the_end", "digest/encoding.rs", "encode encoded", [("            }\n        }\n    }\n}", "            }\n        }\n    }\n    out.take(&[0x00]);\n}")]),
    ("ack_invented", "ops/own_seq.rs", "ack_for returns", [("unwrap_or(0)", "unwrap_or(1)")]),
    ("recover_without_ack", "ops/own_seq.rs", "recover_next_seq unused", [("self.max_own_seq().max(self.ack_for(self.id))", "self.max_own_seq()")]),
    ("recover_without_index", "ops/own_seq.rs", "recover_next_seq unused", [("self.max_own_seq().max(self.ack_for(self.id))", "self.ack_for(self.id)")]),
    ("recover_last_seq", "ops/own_seq.rs", "recover_next_seq unused", [("max_own + 1", "max_own")]),
    ("recover_lowers", "ops/own_seq.rs", "recover_next_seq grows", [("self.next_seq.max(max_own + 1)", "max_own + 1")]),
    ("recover_too_far", "ops/own_seq.rs", "recover_next_seq least", [("max_own + 1", "u64::MAX")]),
    ("recover_drops_acks", "ops/own_seq.rs", "recover_next_seq rest", [("        if max_own > 0 {\n", "        self.peer_acks.clear();\n        if max_own > 0 {\n")]),
    ("record_without_length", "wal/record.rs", "record_end inside", [("Some(at + LENGTH + len as u64)", "Some(at + len as u64)")]),
    ("record_past_the_end", "wal/record.rs", "record_end inside", [("if len as u64 > room {", "if len as u64 > file_len {")]),
    ("record_last_refused", "wal/record.rs", "record_end refused", [("if len as u64 > room {", "if len as u64 >= room {")]),
    ("file_not_synced", "persist/replace.rs", "set_aside-requires-clause-ready", [("    file.sync()?;\n", "")]),
    ("file_named_first", "persist/replace.rs", "publish-requires-clause-ready", [("    file.sync()?;\n    file.set_aside()?;\n    file.publish()?;\n", "    file.publish()?;\n    file.sync()?;\n    file.set_aside()?;\n")]),
    ("file_not_set_aside", "persist/replace.rs", "publish-requires-clause-ready", [("    file.set_aside()?;\n", "")]),
    ("file_error_ignored", "persist/replace.rs", "set_aside-requires-clause-ready", [("    file.sync()?;\n", "    let _ = file.sync();\n")]),
    ("file_not_settled", "persist/replace.rs", "replace settled", [("    file.settle()\n", "    Ok(())\n")]),
    ("saved_without_steps", "persist/replace.rs", "save settled", [("    replace(snapshot)?;\n", "    let _ = &snapshot;\n")]),
    ("saved_after_error", "persist/replace.rs", "save settled", [("    replace(snapshot)?;\n", "    let _ = replace(snapshot);\n")]),
    ("logged_ops_lost", "persist/journal.rs", "into_ops all", [("        self.0\n", "        Vec::new()\n")]),
    ("new_forgets_log", "persist/journal.rs", "new fresh", [("Self { log, tail: None }", "Self { log: log.filter(|_| false), tail: None }")]),
    ("read_nothing", "persist/journal.rs", "read all", [("Some(log) => Ok(Logged(log.read()?)),", "Some(log) => {\n                log.read()?;\n                Ok(Logged(Vec::new()))\n            }")]),
    ("append_returns_none", "persist/journal.rs", "append same", [("        Ok(Logged(ops))\n    }\n\n    pub(crate) fn sync", "        Ok(Logged(Vec::new()))\n    }\n\n    pub(crate) fn sync")]),
    ("append_not_logged", "persist/journal.rs", "append logged", [(ADD, "")]),
    ("append_error_ignored", "persist/journal.rs", "append logged", [(ADD, "            let _ = log.append(&ops);\n")]),
    ("append_not_synced", "persist/journal.rs", "append synced", [("if !defer {", "if defer {")]),
    ("append_not_all_in_tail", "persist/journal.rs", "append follows", [("extend_from_slice(&ops)", "extend_from_slice(&ops[1..])")]),
    ("append_restarts_tail", "persist/journal.rs", "append follows", [("                tail.extend", "                tail.clear();\n                tail.extend")]),
    ("append_starts_tail", "persist/journal.rs", "append idle", [(TAIL, TAIL + "            if self.tail.is_none() {\n                self.tail = Some(ops.clone());\n            }\n")]),
    ("append_tail_first", "persist/journal.rs", "append refused", [(TAIL, ""), (ADD, TAIL + ADD)]),
    ("sync_nothing", "persist/journal.rs", "sync synced", [("Some(log) => log.sync(),", "Some(_) => Ok(()),")]),
    ("sync_drops_tail", "persist/journal.rs", "sync tail", [("        match self.log.as_mut() {\n            Some(log) => log.sync(),", "        self.tail = None;\n        match self.log.as_mut() {\n            Some(log) => log.sync(),")]),
    ("begin_twice", "persist/journal.rs", "begin refused", [("        if self.tail.is_some() {\n            return false;\n        }\n", "")]),
    ("begin_never", "persist/journal.rs", "begin started", [("        true\n", "        false\n")]),
    ("begin_without_tail", "persist/journal.rs", "begin tail", [("self.tail = Some(Vec::new());", "self.tail = None;")]),
    ("finish_cuts_tail", "persist/journal.rs", "finish whole", [(CUT, CUT.replace("&tail", "&tail[..0]"))]),
    ("finish_unsaved", "persist/journal.rs", "finish unsaved", [(CUT, "(Some(log), Some(tail), saved) => log.replace(&tail, saved.unwrap_or(Saved(()))),")]),
    ("finish_never_cuts", "persist/journal.rs", "finish cut", [(CUT, "(Some(log), Some(_), Some(_)) => log.sync(),")]),
    ("finish_keeps_tail", "persist/journal.rs", "finish idle", [("self.tail.take()", "self.tail.clone()")]),
    ("finish_drops_log", "persist/journal.rs", "finish log", [("            _ => Ok(()),\n        }\n    }\n}", "            _ => {\n                self.log = None;\n                Ok(())\n            }\n        }\n    }\n}")]),
    # Each function returns, for every input.
    ("watermark_panics", "ops/gc.rs", "CoreState-watermark-panics_only_if", [(REPORTED, REPORTED + "            assert!(reported < u64::MAX);\n")]),
    ("beats_panics", "lww.rs", "lww-beats-panics_only_if", [("    match current {\n        Some(current)", "    assert!(candidate.meta.timestamp < i64::MAX);\n    match current {\n        Some(current)")]),
    ("set_panics", "ops/apply.rs", "CoreState-set-panics_only_if", [(NEXT_SEQ, "        if entry.meta.seq == u64::MAX {\n            panic!();\n        }\n" + NEXT_SEQ)]),
    ("ack_never_ends", "ops/apply.rs", "goal loop-seq-smaller", [("        let slot = self.acks", "        while seq == u64::MAX {}\n        let slot = self.acks")]),
    # Outside of persist.rs and its two files, nothing can claim that the log or the disk has something.
    ("apply_unlogged", "node.rs", "error[E0423]", [("let logged = self.append_durable(ops)?;", "self.append_durable(Vec::new())?;\n        let logged = Logged(ops);")]),
    ("cut_unsaved", "node.rs", "error[E0423]", [("self.journal.finish(None).and(Err(err))", "self.journal.finish(Some(Saved(()))).and(Err(err))")]),
    # These stay outside of the proof, and link.py refuses them.
    ("memory_only", "node.rs", "`execute_op(` is called 3 times", [("let logged = self.append_durable(ops)?;\n        self.apply(logged);", "for op in ops {\n            self.execute_op(op);\n        }")]),
    ("log_past_the_journal", "node.rs", "`journal.sync(` is called 0 times", [("self.journal.sync()?;", "")]),
    ("snapshot_not_synced", "node.rs", "`sync_all(` is called 6 times", [("        writer.get_ref().sync_all()?;\n", "        drop(writer);\n")]),
    ("snapshot_folder_not_synced", "node.rs", "`sync_all(` is called 6 times", [("            File::open(parent)?.sync_all()?;\n", "            File::open(parent)?;\n")]),
    ("log_folder_not_synced", "wal.rs", "`sync_all(` is called 6 times", [("            File::open(parent)?.sync_all()?;\n", "            File::open(parent)?;\n")]),
    ("log_deleted_first", "wal.rs", "`self.replace_with_ops(` is called 0 times", [("        self.replace_with_ops(ops)\n", "        self.reset()?;\n        self.write_ops(ops)\n")]),
    ("recover_never", "node.rs", "`state.recover_next_seq(` is called 1 times", [("        state.recover_next_seq();\n", "")]),
    ("op_swapped", "ops.rs", "enum StateOp is not as in ops.rs", [("    Set(Entry),\n\n    /// Clear a key from storage (used for tombstone GC)\n    Clear(String),", "    Clear(String),\n\n    Set(Entry),")]),
    ("step_added", "persist.rs", "trait Replacement is not as in persist.rs", [("pub(crate) trait Replacement {\n    type Error;\n", "pub(crate) trait Replacement {\n    type Error;\n\n    fn skip(&mut self) {}\n")]),
    ("fields_swapped", "types.rs", "struct Metadata is not as in types.rs", [("    pub node: NodeId,\n    pub seq: u64,", "    pub seq: u64,\n    pub node: NodeId,")]),
    ("eq_by_hand", "types.rs", "does not derive PartialEq", [("Deserialize, PartialEq, Eq, Hash)]\npub struct Metadata", "Deserialize, Eq, Hash)]\npub struct Metadata"), ("impl Metadata {", "impl PartialEq for Metadata {\n    fn eq(&self, other: &Self) -> bool {\n        self.seq == other.seq\n    }\n}\n\nimpl Metadata {")]),
    ("second_cmp", "types.rs", "`impl Metadata` has a method `cmp`", [("impl Metadata {", "impl Metadata {\n    pub fn cmp(&self, other: &Self) -> std::cmp::Ordering {\n        self.timestamp.cmp(&other.timestamp)\n    }\n")]),
    ("other_file", "lib.rs", "a `#[path]` attribute", [("mod lww;", '#[path = "lww.rs"]\nmod lww;')]),
    ("second_beats", "node.rs", "2 functions have the name `beats`", [("use crate::lww::{beats, stamp};", "use crate::lww::stamp;"), ("impl StagedBatch {", "fn beats(_: Option<&Entry>, _: &Entry) -> bool {\n    true\n}\n\nimpl StagedBatch {")]),
    ("marks_by_other_type", "ops.rs", "type Marks is not as in ops.rs", [("type Marks = HashMap<String, Metadata>", "type Marks = HashMap<String, Metadata, std::hash::RandomState>")]),
    ("sink_with_more", "digest.rs", "trait Sink is not as in digest.rs", [("fn take(&mut self, bytes: &[u8]);", "fn take(&mut self, bytes: &[u8]);\n\n    fn end(&mut self) {}")]),
    ("clear_call_gone", "ops.rs", "`self.clear(` is called 0 times", [("self.clear(&key)", "{\n                self.data.remove(&key);\n            }")]),
    ("due_call_gone", "node.rs", "`core.due(` is called 0 times", [(DUE, "Vec::<String>::new()")]),
    ("others_call_gone", "node.rs", "`core.others(` is called 0 times", [("self.core.others(self.id)", "self.core.members().to_vec()")]),
    ("encode_call_gone", "digest.rs", "`encoding::encode(` is called 0 times", [("encoding::encode(data, &mut hasher);", "for key in data.keys() {\n            hasher.update(key);\n        }")]),
    ("call_gone", "ops.rs", "`self.set(` is called 0 times", [("self.set(entry)", "{\n                self.data.insert(entry.key.clone(), entry);\n            }")]),
]


def run(name, file, reason, changes):
    """Apply one edit, and say what came of it."""
    path = SOURCE / file
    original = text = path.read_text(encoding="utf-8")
    for old, new in changes:
        if text.count(old) != 1:
            sys.exit(f"{name}: {text.count(old)} places for: {old}")
        text = text.replace(old, new)
    path.write_text(text, encoding="utf-8")
    try:
        built = subprocess.run(["cargo", "check", "--quiet", "--lib"], cwd=SOURCE, capture_output=True, text=True, check=False)
        if built.returncode:
            return "refused" if reason in built.stderr else "DOES NOT COMPILE"
        checked = subprocess.run([HERE / "verify.sh"], capture_output=True, text=True, check=False)
    finally:
        path.write_text(original, encoding="utf-8")
    said = checked.stdout + checked.stderr
    (HERE / "wavekv/target").mkdir(exist_ok=True)
    (HERE / f"wavekv/target/negative-{name}.log").write_text(said, encoding="utf-8")
    if not checked.returncode:
        return "ACCEPTED"
    return "refused" if refused_for(reason, said) else f"refused, but not for {reason}"


def names(goal):
    """The full name of a goal, and the name of its clause alone."""
    return {goal, goal.removeprefix("returns-clause-"), re.sub(r"^returns-(?:[\w-]+-)?clause-", "", goal)}


def refused_for(reason, said):
    """Whether the output has the text `reason`, or a goal of that function and clause fails.

    A proof that no longer fits the steps of the function is an error too, but it says nothing about the contract.
    """
    if reason in said:
        return True
    failed = set()
    for error in said.split("\nerror: ")[1:]:
        title = error.splitlines()[0]
        if found := re.match(r"`(?:.*-)?(\w+)` has goals", title):
            for goal in re.findall(r"^    goal ([^ ,]+)", error, re.M):
                failed |= {f"{found[1]} {name}" for name in names(goal)}
        elif "the goal fails" in error and (found := re.search(r"--> proofs/(\w+).antt:(\d+)", error)):
            proofs = (HERE / f"wavekv/proofs/{found[1]}.antt").read_text(encoding="utf-8").splitlines()
            above = re.findall(r"^ *pub \S*?(\w+)-((?:returns|loop)-\S+) ", "\n".join(proofs[: int(found[2])]), re.M)
            if above:
                failed |= {f"{above[-1][0]} {name}" for name in names(above[-1][1])}
    return reason in failed


def main():
    """Run the edits, and fail if one isn't refused as it says."""
    pattern = sys.argv[1] if len(sys.argv) > 1 else ""
    failed = False
    for name, *edit in EDITS:
        if re.search(pattern, name):
            result = run(name, *edit)
            print(f"{name}: {result}", flush=True)
            failed |= result != "refused"
    sys.exit(failed)


main()
