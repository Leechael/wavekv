# Formal proofs of the wavekv replication core

There are two kinds. `WavekvFormal` has Lean proofs about hand-written models of the code.
`rattle` has proofs about a part of the Rust code itself, see [below](#proofs-of-the-rust-code).

## Lean models

Lean 4 models of the pure core of `wavekv/src` (as of wavekv 2.2.0), with
machine-checked proofs.
Core Lean only (no Mathlib). No `sorry`, `axiom`, `native_decide`, or unchecked code.
CI rejects all of these.

```sh
cd formal && lake build
```

## What is modeled

| Module | Rust | Main results |
| --- | --- | --- |
| `Metadata` | `lww.rs`: `impl Ord for Metadata` | the `(timestamp, node, seq)` comparison is a total order |
| `Lww` | `lww.rs`: `beats`; `node.rs`: `sync`; `ops.rs`: `execute(Set)` | per-key and whole-state merge is a join-semilattice; `convergence` (strong eventual consistency) |
| `MergeBatch` | `node/winners.rs`; `node.rs`: `merge_batch`, `alloc_entry_meta`, `put`/`delete`; `admission.rs`: `check_clock` | the staged batch equals one-at-a-time merge; convergence under entry-only admission; a counterexample for clock admission; local writes always beat the held entry, so convergence includes them |
| `Delta` | `delta/scan.rs`: `compute_delta` | resuming from each page cursor yields exactly the owed entries, once each |
| `TombstoneGc` | `node.rs`: `collect_tombstone_garbage`; `ops/gc.rs` (two-phase `gc_marked`); `ops/apply.rs`: `clear` | GC clears only tombstones that every peer acked and the previous call marked; no older value is ever held again under the delivery bound |
| `Digest` | `digest.rs`: `StateDigest::compute`; `digest/encoding.rs` | the length-prefixed encoding is injective, so digests are equal iff states are |

Each module's header names the Rust functions it mirrors, its assumptions, and the
gap between model and code. Several Rust unit tests are restated as `example`s.

## Trusted assumptions

These are explicit hypotheses of the theorems that use them, never axioms:

- **Coherence:** a `(timestamp, node, seq)` is never used for two different entries
  (`Coherent`, `BatchCoherent`).
- **Ack soundness:** a peer's reported ack means it holds the acknowledged tombstone
  or something newer (`AckSound`, RFC 0001 INV). Closed membership is also assumed.
- **Delivery bound:** a message is delivered or dropped before its receiver's second
  GC call after it was sent. This is what two-phase GC relies on; a message delayed
  past two calls still resurrects the key (`delayed_message_resurrects`).
- **Hash injectivity:** SHA-256 is treated as injective on encoded states, an
  idealization of collision resistance. Field lengths must fit their `u32` prefixes.

## Model and code gap

- `BTreeMap`/`HashMap` become total functions or sorted lists. `u32`/`u64`/`i64`
  become `Nat`/`Int`, so the overflow branches are not modeled.
- Wall-clock time is a parameter. Capacity admission, WAL durability, persistence,
  and the transport are not modeled.
- The cluster model in `TombstoneGc` is an abstract step relation: send any held
  entries, deliver (with loss, duplication, and reordering), collect, and write.
  `no_resurrection` starts from a state where the delete has reached every member
  and no member has marked its copy yet (`inv_establish`). Reaching that state from
  the sync protocol (rules R1-R4) is not derived.

## Findings

Two issues these proofs found were fixed in wavekv 2.2.0 and are now proven fixed:
local writes stamped below the held entry (`clock_skew_scenario_converges`), and stale
messages delivered after GC (`stale_message_within_period_rejected`,
`no_resurrection`). One caveat remains: clock admission depends on local time, so
equal received sets do not imply equal states until clocks catch up
(`clock_admission_diverges`, `convergence_clock_caught_up`).

## Proofs of the Rust code

[Rattle](https://rattlefoundation.org) is a language that reads like Rust and proves that a
function returns and meets its contract, for every input. `rattle/verify.sh` takes the files below as
cargo compiles them, adds the contracts, and proves them. CI runs it, so a change that breaks a
contract fails there.

| File | What is proved |
| --- | --- |
| `lww.rs` | `cmp` is the exact `(timestamp, node, seq)` order, and it is total. `beats` is true if nothing is held or the candidate is greater in that order, and only then. `stamp` is never below the clock, is above the held timestamp (unless that is `i64::MAX`), and is at most one above it or the clock itself. |
| `node/winners.rs` | How `merge_batch` picks the winners of a batch before it applies any. `offer` stages an entry if and only if it beats what its key holds after the entries before it, and reports the sizes that the capacity check counts. The staged entries have different keys. |
| `delta/scan.rs` | `compute_delta`, for every store, acks, cursor and limits. The page is the next part of what the peer is owed: the held entries above its acks and after the cursor, in the order of the index, with none left out. `page` is `None` only if nothing is left. Otherwise the cursor is the seq of the last entry, the next owed entry has another seq, and it did not fit. An entry goes over a limit only if it is the first one or has the seq of the one before. So each page has an entry if one is owed. It assumes that the index fits the entries and that their sizes add up to less than 2^64. A third premise, `words`, says that the ids and seqs in the index are `u32` and `u64`. Their types make that true, but Rattle does not know it for the items of a set. |
| `ops/apply.rs` | `set` holds the entry and leaves other keys alone. It removes the index item of the entry that it replaces, adds the new one, and leaves the others, also where two keys share a `(node, seq)`. It raises `next_seq` past an own seq, and only for an own entry and only that far. `bump_ack` raises one ack to the maximum and never lowers it. For a seq of `u64::MAX`, which does not occur in normal operation, only the latter is stated. `clear` removes one key and its index item, and nothing else. No other field changes. `max_own_seq` is the highest own seq in the index, or 0. |
| `ops/gc.rs` | What a GC call removes. `due` names a tombstone if and only if every peer reported an ack that reaches it and the call before found the same one covered, or if there are no peers. It never names a live entry, and no key twice. If there are peers, the marks that it leaves are all the covered tombstones of this call. `others` is the members without the node itself. |
| `digest/encoding.rs` | `encode` gives exactly the documented bytes for each entry, in the order of the map, for keys and values shorter than 4 GiB. |

Some theorems join these contracts. They are functions in `rattle/wavekv/src` that call the functions above
and decide nothing themselves:

- `merge` in `node/batch.rt`: staging a batch and then setting the winners leaves the same entry under
  each key as merging the entries one by one with `beats`.
- `two_replicas` in `node/batch.rt`: two replicas that hold the same entries, and get the same set of
  entries, hold the same entries again. The order, the repeats and the split into batches can differ. This is
  `convergence` of `Lww.lean`, proved again for the Rust functions. It has the same assumption, that a
  `(timestamp, node, seq)` is never used for two different entries of a key (`IsCoherent`).
- `all_pages` in `delta/pages.rt`: asking for page after page, until there is none, ends. The pages together
  have each held entry above the acks, and nothing else, in the order of the index. None comes twice, because the
  index is a set. This is `paginate_complete` of
  `Delta.lean`, proved again for the Rust function.
- `execute_set` in `ops.rt`: `compute_delta` needs an index that has the items of the held entries and no
  others. `set` keeps it so.
- `collect` in `node/collect.rt`: a whole GC call, as `gcCall` in `TombstoneGc.lean`. What it removes was a
  tombstone that every peer acknowledged and the call before had marked, or there is no peer. Live entries and
  all other entries stay.
- `one_period` in `node/collect.rt`: why there are two phases. A key is deleted or written again, and no call
  has marked that yet. Then batches arrive, one GC call runs, and more batches arrive. Whatever is in them, an
  older entry of the key is not held at the end. This is about one node and one call. `no_resurrection` in
  `TombstoneGc.lean` is about a whole cluster, and is only proved for the model.
- `same_bytes` in `digest.rt`: two states have the same bytes if and only if they are the same. That different
  bytes give different SHA-256 hashes is assumed.

To run it, put the [v0.1.0-preview.4 package](https://github.com/rattle-foundation/rattle/releases/tag/v0.1.0-preview.4)
for Linux x86-64 on `PATH`. It also needs Python 3.11.

```sh
formal/rattle/verify.sh      # a few seconds
formal/rattle/negatives.py   # 115 wrong edits, each has to be refused; some minutes, not in CI
```

- `contracts/` has the contracts, one block for each function, and `specs/` the words they use.
- `proofs/` has the proofs that Rattle doesn't find by itself. They name the steps of `set`, `clear`,
  `index_remove_for_key`, `winner`, `place`, `max_own_seq`, `compute_delta`, `due` and `encode`, so a
  harmless rewrite of these can need a new proof.
- `src/types.rt`, `src/node.rt`, `src/ops.rt`, `src/delta.rt` and `src/digest.rt` repeat the types that these
  files use.
- `link.py` adds the contracts. It also checks that the repeated types have the fields and derives of
  the real ones, that cargo compiles these files and no second `beats`, `stamp`, `compare_entries`,
  `compute_delta`, `entry_weight` or `cmp` of `Metadata`, and that the number of calls of `beats`, `stamp`,
  `offer`, `into_entries`, `set`, `compute_delta`, `max_own_seq`, `clear`, `others`, `due` and
  `encode` is as expected.

### When it fails

| Message | What to do |
| --- | --- |
| From `link.py`, one line | It says what differs. After a wanted change, correct the repeated type, the header in `contracts/` (also for a renamed parameter) or the number in `CALLS`. |
| `has goals that its tactic doesn't prove`, at a line of `src/` | Each line that starts with `goal` names a clause that isn't shown for this function, or a place where it may panic or not end. Most likely the code is wrong. |
| An error at a line of `proofs/` | The name above that line says the function and the clause. The code may be wrong, or it was only written in another way and the proof names a step that is gone. |

For the last one, compare the clause in `contracts/` with what the code does now, and run `cargo test`. If
the clause still holds, the proof is outdated: keep the old shape of the function, or adapt the proof.
Don't merge with the job failing.

An edit in `contracts/` or `specs/` changes what is promised, and wrong code passes if the promise is
changed with it. Review it as a change of its own. A new field of `CoreState` also has to go into
`SameAcks` and `SameButAcks` in `specs/Lib.antt`. Without this, nothing says that `set` and `bump_ack`
leave it alone.

What this doesn't cover:

- **The loop of `merge_batch`.** It checks each entry for admission, calls `offer` for those it admits, and
  passes the winners through the WAL to `set`. The theorems are about entries that are all admitted, and
  `merge` repeats the order of these calls. The test
  `random_batches_give_what_their_entries_give_one_by_one` compares the real `merge_batch` with `sync`.
- **The use of the pages.** Not proved: when a node takes over the acks of a peer after a page, what acks and
  cursor it passes, and the full exchange after a digest mismatch. `a_round_of_several_pages_leaves_nothing_out`
  in `wavekv/src/tests.rs` tests one round of three pages. `all_pages` is about a store that does not change
  between two pages.
- **The index after `Clear` and after a load.** That these two leave an index that fits the entries is
  tested, not proved.
- **The rest of `collect_tombstone_garbage`.** It passes the keys through the WAL to `clear` and then takes
  them out of the marks. `collect` repeats the order of these calls. The tests in
  `wavekv/tests/gc_and_digest.rs` compare the real function with a plain model.
- **Whether an ack is true.** The proof says that each peer *reported* an ack that reaches the tombstone.
  If a peer reports more than it holds, or if a member is missing in the list, a deleted key can come back.
  The same holds for a message that is older than one GC period.
- **The hasher.** `digest.rs` passes the bytes to SHA-256. Tests with fixed digests check this.
  `same_bytes` also assumes that an entry is held under its own key, and that keys and values are shorter
  than 4 GiB.
- **The other callers.** `sync`, admission, the ack rules R1 to R5 and the WAL are not
  proved here. `wavekv/tests/merge_rules.rs` and the other tests check how they use these functions, but
  only for the cases that they try.
- **The Lean theorems.** Nothing proves that the Lean models and these contracts say the same. Only
  `convergence` and `paginate_complete` are proved for both.
- **Trusted:** Rattle with its checker and its model of Rust's standard library, and `link.py`. Rattle
  runs some of its checks only on a whole program, and this is a library.
