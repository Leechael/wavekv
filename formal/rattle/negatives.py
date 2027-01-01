#!/usr/bin/env python3
"""Make one wrong edit at a time to wavekv/src. Each compiles, and verify.sh has to refuse it for the reason given.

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
CLOSE = "                .remove(&(existing.meta.node, existing.meta.seq, key.to_string()));\n        }\n"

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
    # Each function returns, for every input.
    ("beats_panics", "lww.rs", "lww-beats-panics_only_if", [("    match current {\n        Some(current)", "    assert!(candidate.meta.timestamp < i64::MAX);\n    match current {\n        Some(current)")]),
    ("set_panics", "ops/apply.rs", "CoreState-set-panics_only_if", [(NEXT_SEQ, "        if entry.meta.seq == u64::MAX {\n            panic!();\n        }\n" + NEXT_SEQ)]),
    ("ack_never_ends", "ops/apply.rs", "goal loop-seq-smaller", [("        let slot = self.acks", "        while seq == u64::MAX {}\n        let slot = self.acks")]),
    # These stay outside of the proof, and link.py refuses them.
    ("fields_swapped", "types.rs", "struct Metadata is not as in types.rs", [("    pub node: NodeId,\n    pub seq: u64,", "    pub seq: u64,\n    pub node: NodeId,")]),
    ("eq_by_hand", "types.rs", "does not derive PartialEq", [("Deserialize, PartialEq, Eq, Hash)]\npub struct Metadata", "Deserialize, Eq, Hash)]\npub struct Metadata"), ("impl Metadata {", "impl PartialEq for Metadata {\n    fn eq(&self, other: &Self) -> bool {\n        self.seq == other.seq\n    }\n}\n\nimpl Metadata {")]),
    ("second_cmp", "types.rs", "`impl Metadata` has a method `cmp`", [("impl Metadata {", "impl Metadata {\n    pub fn cmp(&self, other: &Self) -> std::cmp::Ordering {\n        self.timestamp.cmp(&other.timestamp)\n    }\n")]),
    ("other_file", "lib.rs", "a `#[path]` attribute", [("mod lww;", '#[path = "lww.rs"]\nmod lww;')]),
    ("second_beats", "node.rs", "2 functions have the name `beats`", [("use crate::lww::{beats, stamp};", "use crate::lww::stamp;"), ("impl StagedBatch {", "fn beats(_: Option<&Entry>, _: &Entry) -> bool {\n    true\n}\n\nimpl StagedBatch {")]),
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
        if subprocess.run(["cargo", "check", "--quiet", "--lib"], cwd=SOURCE, capture_output=True, check=False).returncode:
            return "DOES NOT COMPILE"
        checked = subprocess.run([HERE / "verify.sh"], capture_output=True, text=True, check=False)
    finally:
        path.write_text(original, encoding="utf-8")
    said = checked.stdout + checked.stderr
    (HERE / "wavekv/target").mkdir(exist_ok=True)
    (HERE / f"wavekv/target/negative-{name}.log").write_text(said, encoding="utf-8")
    if not checked.returncode:
        return "ACCEPTED"
    return "refused" if refused_for(reason, said) else f"refused, but not for {reason}"


def refused_for(reason, said):
    """Whether the output has the text `reason`, or a goal of that function and clause fails.

    A proof that no longer fits the steps of the function is an error too, but it says nothing about the contract.
    """
    if reason in said:
        return True
    proofs = (HERE / "wavekv/proofs/Lib.antt").read_text(encoding="utf-8").splitlines()
    failed = set()
    for error in said.split("\nerror: ")[1:]:
        title = error.splitlines()[0]
        if found := re.match(r"`(?:.*-)?(\w+)` has goals", title):
            failed |= {f"{found[1]} {goal}" for goal in re.findall(r"^    goal (?:returns-clause-)?(\w+)", error, re.M)}
        elif "the goal fails" in error and (found := re.search(r"--> proofs/Lib.antt:(\d+)", error)):
            above = re.findall(r"^ *pub .*-(\w+)-returns-clause-(\w+) ", "\n".join(proofs[: int(found[1])]), re.M)
            failed.add(" ".join(above[-1]))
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
