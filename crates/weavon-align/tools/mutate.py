#!/usr/bin/env python3
"""Mutation check of the link rules of weavon-scene and weavon-align.

Each mutant breaks one rule with one text change. The script applies one
mutant, runs the tests of its crate, and restores the file. A mutant that
the tests do not find is a rule without a test.

Usage, from the repository root:

    python3 -B crates/weavon-align/tools/mutate.py            # all mutants
    python3 -B crates/weavon-align/tools/mutate.py M01 X02    # some mutants
    python3 -B crates/weavon-align/tools/mutate.py --list

The exit status is 1 when a mutant survives or a mutant does not apply.
"""

import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools"))
from source_anchor import AnchorMissing, Source  # noqa: E402

SCENE = "crates/weavon-scene/src"
ALIGN = "crates/weavon-align/src"

MUTANTS = [
    (
        "M01",
        "a story id of a different builder is refused",
        f"{SCENE}/builder.rs",
        "pub fn para(&mut self, story: StoryId, para: Paragraph) -> Result<ParaId, SceneError> {\n"
        "        self.check_story(story)?;\n",
        "pub fn para(&mut self, story: StoryId, para: Paragraph) -> Result<ParaId, SceneError> {\n",
        "weavon-scene",
    ),
    (
        "M02",
        "only a text box links to a text box",
        f"{SCENE}/builder.rs",
        "if !is_box(from) || !is_box(to) || from == to {",
        "if from == to {",
        "weavon-scene",
    ),
    (
        "M03",
        "the largest EMU value is inside the bound",
        f"{SCENE}/units.rs",
        "if n > MAX_EMU { None } else { Some(Self(n * 2)) }",
        "if n >= MAX_EMU { None } else { Some(Self(n * 2)) }",
        "weavon-scene",
    ),
    (
        "M04",
        "a sum above the bound is None",
        f"{SCENE}/units.rs",
        "(sum <= MAX_EMU * 2).then_some(Self(sum))",
        "Some(Self(sum))",
        "weavon-scene",
    ),
    (
        "M05",
        "nested transparent divs flatten to their leaves",
        f"{ALIGN}/linker.rs",
        "stack.extend(self.child_list(side, u).into_iter().rev());",
        "out.extend(self.child_list(side, u));",
        "weavon-align",
    ),
    (
        "M06",
        "a similarity tie goes to the later source",
        f"{ALIGN}/similar.rs",
        "u128::from(num) * u128::from(bd) >= u128::from(bn) * u128::from(den)",
        "u128::from(num) * u128::from(bd) > u128::from(bn) * u128::from(den)",
        "weavon-align",
    ),
    (
        "M07",
        "the suffix trim keeps only equal keys",
        f"{ALIGN}/chain.rs",
        "while a0 < a1 && b0 < b1 && a.copy_at(a1 - 1) == b.copy_at(b1 - 1) {",
        "while a0 < a1 && b0 < b1 {",
        "weavon-align",
    ),
    (
        "M08",
        "the prefix trim keeps only equal keys",
        f"{ALIGN}/chain.rs",
        "while a0 < a1 && b0 < b1 && a.copy_at(a0) == b.copy_at(b0) {",
        "while a0 < a1 && b0 < b1 {",
        "weavon-align",
    ),
    (
        "M09",
        "the nearest copy takes the earlier copy on a tie",
        f"{ALIGN}/linker.rs",
        "(Some(b), Some(a)) if a - anchor < anchor - b => Some(a),",
        "(Some(b), Some(a)) if a - anchor <= anchor - b => Some(a),",
        "weavon-align",
    ),
    (
        "M10",
        "a join takes the last source",
        f"{ALIGN}/similar.rs",
        "item.join = Some(i);",
        "item.join = item.join.or(Some(i));",
        "weavon-align",
    ),
    (
        "M11",
        "the leftovers of a gap pair with the next gap",
        f"{ALIGN}/seq.rs",
        "        cross(&mut left.src, &mut right.tree);\n",
        "",
        "weavon-align",
    ),
    (
        "M12",
        "each scene error has its message",
        f"{SCENE}/builder.rs",
        'write!(f, "cell {cell} is outside its table")',
        'write!(f, "cell {cell}")',
        "weavon-scene",
    ),
    (
        "X01",
        "the leftovers of a gap pair with the gap before",
        f"{ALIGN}/seq.rs",
        "        cross(&mut right.src, &mut left.tree);\n",
        "",
        "weavon-align",
    ),
    (
        "X02",
        "a cross pair that is not positional is dropped",
        f"{ALIGN}/seq.rs",
        "            *pairs.at_mut(t as usize) = None;\n",
        "",
        "weavon-align",
    ),
    (
        "X03",
        "a copy outside the chain takes the nearest source copy",
        f"{ALIGN}/linker.rs",
        "let k = list.partition_point(|&(_, _, s)| s < anchor);",
        "let k = 0;",
        "weavon-align",
    ),
    (
        "X04",
        "a common function word weighs 0",
        f"{ALIGN}/similar.rs",
        "        if function_words().contains(token) {\n            return 0;\n        }\n",
        "",
        "weavon-align",
    ),
    (
        "X05",
        "a split covers half the weight of its source",
        f"{ALIGN}/similar.rs",
        "candidate.cover * 100 >= SPLIT_COVER_PERCENT * candidate.total",
        "candidate.cover <= candidate.total",
        "weavon-align",
    ),
    (
        "X06",
        "the similarity threshold keeps its calibrated value",
        f"{ALIGN}/similar.rs",
        "THRESHOLD_PERCENT: u64 = 40;",
        "THRESHOLD_PERCENT: u64 = 30;",
        "weavon-align",
    ),
    (
        "X07",
        "a token in more than 32 sources gives no postings",
        f"{ALIGN}/similar.rs",
        "            list.extend(postings.of(token).take(POSTING_CAP + 1));\n"
        "            budget.spend(1 + list.len().min(POSTING_CAP));\n"
        "            if list.is_empty() || list.len() > POSTING_CAP {\n",
        "            list.extend(postings.of(token));\n"
        "            budget.spend(1 + list.len().min(POSTING_CAP));\n"
        "            if list.is_empty() {\n",
        "weavon-align",
    ),
    (
        "X08",
        "a new block between two pairs takes the next section",
        f"{ALIGN}/linker.rs",
        "                    sections: SectionSpan::one(r.sections.first),\n"
        "                    stories: if l.stories == r.stories {",
        "                    sections: SectionSpan::one(l.sections.last),\n"
        "                    stories: if l.stories == r.stories {",
        "weavon-align",
    ),
    (
        "X09",
        "the sections of the blocks never go back",
        f"{ALIGN}/linker.rs",
        "            if span.first < top {",
        "            if false {",
        "weavon-align",
    ),
    (
        "X10",
        "a text box with no tree content follows its anchor paragraph",
        f"{ALIGN}/draw.rs",
        "None if !story.is_some_and(|s| used_stories.copy_at(items.position(s))) => {",
        "None if false => {",
        "weavon-align",
    ),
    (
        "X11",
        "a text box anchor falls back to the nearest drawn block",
        f"{ALIGN}/draw.rs",
        "ix: TreeIx(near.unwrap_or(first)),",
        "ix: TreeIx(first),",
        "weavon-align",
    ),
    (
        "X12",
        "a body ghost with no drawn neighbour goes to the top",
        f"{ALIGN}/linker.rs",
        "homes: vec![(scene.body(), Gap::TOP)],",
        "homes: Vec::new(),",
        "weavon-align",
    ),
    (
        "X13",
        "a ghost in a cell with no drawn neighbour goes to its cell",
        f"{ALIGN}/linker/table.rs",
        "self.homes.push((story, Gap::start(t, slot)));",
        "let _ = (story, slot);",
        "weavon-align",
    ),
    (
        "X14",
        "equal counts pair by position only when the roles match",
        f"{ALIGN}/similar.rs",
        "    src.roles.copy_at(s as usize) == tree.roles.copy_at(t as usize)",
        "    true",
        "weavon-align",
    ),
    (
        "X15",
        "a table with only empty cells pairs its cells",
        f"{ALIGN}/linker.rs",
        "if node.end > t + 1 || matches!(node.node, NodeRef::Block(Block::Table(_))) {",
        "if node.end > t + 1 {",
        "weavon-align",
    ),
    (
        "X16",
        "unrelated blocks in an equal-count gap stay new below the positional floor",
        f"{ALIGN}/similar.rs",
        "POSITIONAL_FLOOR_PERCENT: u32 = 25;",
        "POSITIONAL_FLOOR_PERCENT: u32 = 0;",
        "weavon-align",
    ),
    (
        "X17",
        "a short single-token edit pairs by position",
        f"{ALIGN}/similar.rs",
        "    src_tokens <= SHORT_BLOCK_TOKENS || tree_tokens <= SHORT_BLOCK_TOKENS",
        "    false",
        "weavon-align",
    ),
    (
        "X18",
        "a mostly rewritten sequence pairs remaining equal-count blocks by position",
        f"{ALIGN}/seq.rs",
        "    let whole_rewrite = is_whole_rewrite(src, &chained);",
        "    let whole_rewrite = false;",
        "weavon-align",
    ),
    (
        "X19",
        "a paired table relaxes the positional floor for its cells and columns",
        f"{ALIGN}/seq.rs",
        "    let positional = if in_cell || whole_rewrite {",
        "    let positional = if whole_rewrite {",
        "weavon-align",
    ),
    (
        "X20",
        "a join in an equal-count gap stops leftover positional pairing",
        f"{ALIGN}/similar.rs",
        "    if equal_count && !had_join {",
        "    if equal_count {",
        "weavon-align",
    ),
    (
        "X21",
        "equal-count structural containers pair by position below the floor",
        f"{ALIGN}/similar.rs",
        "fn is_container(role: Role) -> bool {\n"
        "    matches!(\n"
        "        role,\n"
        "        Role::Table | Role::BulletList | Role::OrderedList | Role::DefinitionList\n"
        "    )\n"
        "}",
        "fn is_container(_role: Role) -> bool {\n"
        "    false\n"
        "}",
        "weavon-align",
    ),
    (
        "X22",
        "whole-rewrite detection ignores non-translatable blocks",
        f"{ALIGN}/seq.rs",
        "fn is_translatable(role: Role) -> bool {\n"
        "    !matches!(role, Role::Code | Role::Rule | Role::Raw)\n"
        "}",
        "fn is_translatable(_role: Role) -> bool {\n"
        "    true\n"
        "}",
        "weavon-align",
    ),
]


def run_tests(crate: str) -> tuple[bool, str]:
    proc = subprocess.run(
        ["cargo", "test", "-p", crate, "--tests", "-q"],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    failed = [line for line in proc.stdout.splitlines() if line.endswith("FAILED")]
    errors = [line for line in proc.stderr.splitlines() if line.startswith("error")]
    return proc.returncode == 0, "; ".join(failed[:3] or errors[:2])


def main() -> int:
    args = sys.argv[1:]
    if args == ["--list"]:
        for name, rule, path, *_ in MUTANTS:
            print(f"{name}  {path}  {rule}")
        return 0
    chosen = [m for m in MUTANTS if not args or m[0] in args]
    unknown = set(args) - {m[0] for m in MUTANTS}
    if unknown:
        print(f"unknown mutants: {sorted(unknown)}")
        return 1
    paths = sorted({m[2] for m in chosen})
    dirty = subprocess.run(["git", "status", "--porcelain", "--", *paths],
                           capture_output=True, text=True).stdout.strip()
    if dirty:
        print(f"commit or stash these files first:\n{dirty}")
        return 1
    bad = 0
    for name, rule, path, old, new, crate in chosen:
        file = Path(path)
        source = Source(__file__, file)
        text = source.text
        try:
            source.index(old)
        except AnchorMissing as error:
            print(f"{name}  NOT APPLIED ({error})  {rule}")
            bad += 1
            continue
        if text.count(old) > 1:
            print(f"{name}  NOT APPLIED ({text.count(old)} matches)  {rule}")
            bad += 1
            continue
        try:
            file.write_text(text.replace(old, new))
            passed, detail = run_tests(crate)
        finally:
            file.write_text(text)
        if passed:
            print(f"{name}  SURVIVED  {rule}")
            bad += 1
        else:
            print(f"{name}  killed    {rule}  [{detail}]")
    print(f"{len(chosen) - bad} of {len(chosen)} mutants killed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
