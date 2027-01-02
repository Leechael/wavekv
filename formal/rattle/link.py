#!/usr/bin/env python3
"""Write the linked Rust files with their contracts into wavekv/src, for Rattle to prove.

Also checks what the proof itself can't see: that the types written out here are those of production, that
production compiles the linked files and no second copy, and that its code still calls them.
"""

import pathlib
import re
import sys
import tomllib

HERE = pathlib.Path(__file__).resolve().parent
SOURCE = HERE.parents[1] / "wavekv/src"
PROOF = HERE / "wavekv"
# Each linked file, the line that includes it, and its contracts
LINKED = {
    "delta/scan": ("delta.rs", "mod scan;", "delta_scan.contracts"),
    "digest/encoding": ("digest.rs", "mod encoding;", "digest_encoding.contracts"),
    "lww": ("lib.rs", "mod lww;", "lww.contracts"),
    "node/winners": ("node.rs", "mod winners;", "node_winners.contracts"),
    "ops/apply": ("ops.rs", "mod apply;", "ops_apply.contracts"),
    "ops/gc": ("ops.rs", "mod gc;", "ops_gc.contracts"),
    "ops/own_seq": ("ops.rs", "mod own_seq;", "ops_own_seq.contracts"),
    "persist/journal": ("persist.rs", "mod journal;", "persist_journal.contracts"),
    "persist/replace": ("persist.rs", "mod replace;", "persist_replace.contracts"),
    "wal/record": ("wal.rs", "mod record;", "wal_record.contracts"),
}
TYPES = {
    "delta": ["struct PageInfo", "struct Delta"],
    "types": ["type NodeId", "struct Metadata", "struct Entry"],
    "node": ["struct Winners", "struct Change"],
    "ops": ["enum StateOp", "struct CoreState", "type Marks"],
    "digest": ["trait Sink"],
    "persist": ["struct Journal", "struct Logged", "struct Saved"],
}
# Traits whose methods the linked files call
TRAITS = {"persist": ["Log", "Replacement", "Snapshot"]}
# How often the other files call a linked function. Code that stops calling one is no longer covered by its proof.
# After a wanted change, correct the number.
CALLS = {
    "compute_delta(": 3,
    "beats(": 1,
    "stamp(": 1,
    "offer(": 1,
    "into_entries(": 1,
    "self.set(": 1,
    "self.clear(": 1,
    "core.others(": 1,
    "core.due(": 1,
    "encoding::encode(": 1,
    # The log comes before the memory, and a snapshot before the log is cut.
    "journal.read(": 1,
    "journal.append(": 1,
    "journal.sync(": 1,
    "journal.begin(": 1,
    "journal.finish(": 2,
    "persist::save(": 1,
    "persist::replace(": 1,
    "core.execute(": 3,
    "execute_op(": 2,
    "core.recover_next_seq(": 1,
    "state.recover_next_seq(": 2,
    "record_end(": 1,
    # No test sees a missing sync, or a log that is deleted before the new one has its name.
    "sync_all(": 7,
    "self.replace_with_ops(": 1,
}
# A second function of these names could be called instead. Of the methods, rustc refuses a second one.
FREE = ["beats", "stamp", "compare_entries", "compute_delta", "entry_weight"]
HEADER = re.compile(r"\s*((?:pub(?:\([a-z]+\))? )?fn .*) \{")
CLAUSE = re.compile(r"    (?:requires|ensures) [a-z]+ \{ [^{}]* \}")


def production(path):
    """The text of a Rust file without comments and without its unit tests."""
    text = path.read_text(encoding="utf-8").split("#[cfg(test)]\nmod ")[0]
    return re.sub(r"//[^\n]*", "", text)


def definition(text, name):
    """The fields of `name`, and the traits that it derives."""
    found = re.findall(rf"((?:^#\[[^\n]*\]\n)*)^(?:pub(?:\([a-z]+\))? )?({name}\b[^{{;]*(?:;|\{{.*?^\}}))", text, re.M | re.S)
    if len(found) != 1:
        sys.exit(f"{len(found)} definitions of {name}")
    attributes, body = found[0]
    derives = re.findall(r"\w+", " ".join(re.findall(r"derive\((.*?)\)", attributes)))
    # The contract of a trait is only in ours.
    return re.sub(r"#\[[^\n]*\]|\bghost [^;]*;|\bensures \{[^{}]*\}|\s", "", body), set(derives)


def check_types():
    """Compare fields, and ask that production derives each trait that the proof uses."""
    for file, names in TYPES.items():
        real, ours = production(SOURCE / f"{file}.rs"), production(PROOF / f"src/{file}.rt").replace("<L: Drop>", "<L>")
        for name in names:
            (fields, derives), (our_fields, our_derives) = definition(real, name), definition(ours, name)
            if fields != our_fields:
                sys.exit(
                    f"{name} is not as in {file}.rs:\n{fields}\n{our_fields}\n"
                    f"Change it in {PROOF.name}/src/{file}.rt. A new field of CoreState has to go into SameAcks and"
                    " SameButAcks of specs/Lib.antt too, or nothing is proved about it."
                )
            written = set(re.findall(rf"^impl (\w+) for {name.split()[1]}\b", ours, re.M))
            if missing := (our_derives | written) - {"Drop"} - derives:
                sys.exit(f"{name} in {file}.rs does not derive {', '.join(sorted(missing))}")


def methods(text, name):
    """The signatures of a trait's methods, without the clauses of a contract."""
    found = re.findall(rf"^pub(?:\(crate\))? (trait {name}\b.*?(?:\{{\}}$|^\}}))", text, re.M | re.S)
    if len(found) != 1:
        sys.exit(f"{len(found)} definitions of the trait {name}")
    body = re.sub(r"\n *ghost [^\n]*|\n *(?:requires|ensures) [^\n]*?(?=;?\n)", "", found[0])
    return re.sub(r"\s+", " ", body)


def check_traits():
    """Compare the methods of the traits by which the linked files reach files."""
    for file, names in TRAITS.items():
        real, ours = production(SOURCE / f"{file}.rs"), production(PROOF / f"src/{file}.rt")
        for name in names:
            if (theirs := methods(real, name)) != (own := methods(ours.replace(": Drop", ""), name)):
                sys.exit(f"trait {name} is not as in {file}.rs:\n{theirs}\n{own}")


def check_uses():
    """Look for another copy of a linked function, and for calls that are gone."""
    files = {path.relative_to(SOURCE).as_posix(): production(path) for path in SOURCE.rglob("*.rs")}
    files = {file: text for file, text in files.items() if not re.match(r"tests\b", file)}
    everything = "\n".join(files.values())
    if re.search(r'\bpath\s*=\s*"', everything):
        sys.exit("a `#[path]` attribute can include another file than the one that is proved")
    for path, (parent, line, _) in LINKED.items():
        if files[parent].splitlines().count(line) != 1:
            sys.exit(f"{parent} does not include {path}.rs")
    manifest = tomllib.loads((SOURCE.parent / "Cargo.toml").read_text(encoding="utf-8"))
    if manifest.get("lib", {}).get("path", "src/lib.rs") != "src/lib.rs":
        sys.exit("`[lib] path` in Cargo.toml is another file than the one that is proved")
    for name in FREE:
        if (count := len(re.findall(rf"\bfn {name}\b", everything))) != 1:
            sys.exit(f"{count} functions have the name `{name}`, and only the linked one is proved")
    if found := re.search(r"^impl Metadata \{(?:(?!^\}).)*?\bfn ((?:partial_)?cmp)\b", everything, re.M | re.S):
        sys.exit(f"`impl Metadata` has a method `{found[1]}`, which is called instead of the proved one")
    callers = "\n".join(text for file, text in files.items() if file.removesuffix(".rs") not in LINKED)
    for call, count in CALLS.items():
        if (found := len(re.findall(rf"\b{re.escape(call)}", callers))) != count:
            sys.exit(f"`{call}` is called {found} times outside of the linked files, not {count} (see CALLS in link.py)")


def contracts(path):
    """Each function header with its clauses. `@trait` marks one whose contract is in specs/Impls.antt."""
    found, in_trait = {}, set()
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("@"):
            header = line[1:].removeprefix("trait ")
            found[header] = clauses = []
            if line.startswith("@trait "):
                in_trait.add(header)
        elif CLAUSE.fullmatch(line):
            clauses.append(line)
        elif line and not line.startswith("#"):
            sys.exit(f"{path.name}: not a clause on one line: {line}")
    for header, clauses in found.items():
        if bool(clauses) == (header in in_trait):
            sys.exit(f"{path.name}: this needs a clause or `@trait`, and not both: {header}")
    return found


def link(path, contract_file):
    """Write one file with its contracts."""
    source = (SOURCE / f"{path}.rs").read_text(encoding="utf-8")
    if re.search(r"/\*|#!?\[|\b(macro_rules|include|unsafe|mod)\b", re.sub(r"//[^\n]*", "", source)):
        sys.exit(f"{path}.rs has a block comment, an attribute, a macro, a module or unsafe code")
    todo, output = contracts(PROOF / "contracts" / contract_file), []
    lines = iter(source.splitlines())
    for line in lines:
        if re.search(r"\bfn\b", line.split("//")[0]):
            # rustfmt breaks a long header into lines; the contract has it on one.
            while line.endswith(("(", ",")):
                line += next(lines).strip().join(["" if line.endswith("(") else " ", ""])
            line = line.replace(",) ->", ") ->").replace(", ) ->", ") ->")
            header = HEADER.fullmatch(line)
            if not header or header[1] not in todo:
                sys.exit(f"{path}.rs: no contract for this function: {line.strip()}")
            clauses = todo.pop(header[1])
            output += [line.removesuffix(" {"), *clauses, "{"] if clauses else [line]
        else:
            output.append(line)
    if todo:
        sys.exit(f"{path}.rs has no function for: {', '.join(todo)}")
    target = PROOF / f"src/{path}.rt"
    target.parent.mkdir(exist_ok=True)
    target.write_text("\n".join(output) + "\n", encoding="utf-8")


def main():
    """Exit with a message at the first difference."""
    check_types()
    check_traits()
    check_uses()
    for path, (_, _, file) in LINKED.items():
        link(path, file)


main()
