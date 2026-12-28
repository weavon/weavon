#!/usr/bin/env python3
"""Calibrates the similarity rules of the link on real text.

The link pairs an edited tree block with a deleted source block of the same
gap by word similarity (rule 4), and handles splits and joins first
(rule 5). This script measures each candidate rule on real paragraphs:

- English: the paragraphs and headings of the Markdown files of this
  repository. Each file is one source document.
- Chinese, Japanese and Korean: the paragraphs of cjk_samples.txt.

For each paragraph it makes edited pairs (one word changed, two words
added, a split, a join) and unrelated pairs (two other paragraphs or
headings of the same document, and a short insert against a deleted
paragraph). It prints the missed edits and the false matches of each rule
and threshold. The tokens are the tokens of weavon-align: a word of a
script with spaces, folded to lower case with no punctuation, and the
bigrams of a script with no spaces. A weight is the rarity of a token in
its source document.

Run from the repository root:

    python3 -I crates/weavon-align/tools/calibrate.py
"""
import math
import random
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
SEED = 20261210


def spaceless(ch):
    cp = ord(ch)
    return cp >= 0x0E00 and (
        0x0E00 <= cp <= 0x0EFF or 0x1000 <= cp <= 0x109F or 0x1780 <= cp <= 0x17FF
        or 0x3000 <= cp <= 0x312F or 0x3190 <= cp <= 0x9FFF or 0xF900 <= cp <= 0xFAFF
        or 0xFF00 <= cp <= 0xFFEF or 0x20000 <= cp <= 0x2FA1F)


def normalize(word):
    return "".join(c for c in word.lower() if c.isalnum())


def tokens(text):
    out = set()
    for raw in text.split():
        word = normalize(raw)
        if not word:
            continue
        if not any(spaceless(c) for c in word):
            out.add(word)
            continue
        pieces, run = [], ""
        for c in word:
            if spaceless(c):
                if run:
                    pieces.append(run)
                    run = ""
                pieces.append(c)
            else:
                run += c
        if run:
            pieces.append(run)
        for a, b in zip(pieces, pieces[1:]):
            out.add(a + "\0" + b)
        for p in pieces:
            if not spaceless(p[0]):
                out.add(p)
        if len(pieces) == 1:
            out.add(pieces[0])
    return out


def drop_comments(line):
    kept, i = [], 0
    while (start := line.find("<!--", i)) >= 0 and (end := line.find("-->", start + 4)) >= 0:
        kept.append(line[i:start])
        i = end + 3
    return "".join(kept) + line[i:]


def strip_markdown(line):
    line = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", line)
    line = drop_comments(line)
    line = re.sub(r"<[^>]+>", "", line)
    return line.replace("`", "").replace("**", "").replace("*", "")


def markdown_documents(root):
    files = subprocess.run(
        ["git", "-C", str(root), "ls-files", "*.md"], capture_output=True, text=True, check=True
    ).stdout.split()
    docs = []
    for name in files:
        if name.startswith(("conformance/", "third_party/", "spec/", "benchmarks/")) or "/fuzz/" in name:
            continue
        text = (root / name).read_text(encoding="utf-8", errors="replace")
        paras, heads, block, fence = [], [], [], False
        for line in text.splitlines() + [""]:
            if line.startswith("```"):
                fence = not fence
                continue
            if fence:
                continue
            if line.startswith("#"):
                head = strip_markdown(line.lstrip("#").strip())
                if 1 <= len(head.split()) <= 6:
                    heads.append(head)
                continue
            if not line.strip() or line.lstrip().startswith(("|", "- ", "* ", "> ")):
                if block:
                    para = strip_markdown(" ".join(block))
                    if len(para.split()) >= 6:
                        paras.append(para)
                    block = []
                continue
            block.append(line.strip())
        if len(paras) >= 4:
            docs.append((name, paras, heads))
    return docs


def cjk_documents():
    docs, name, paras = [], None, []
    for line in (HERE / "cjk_samples.txt").read_text(encoding="utf-8").splitlines():
        if line.startswith("## "):
            if name:
                docs.append((name, paras, []))
            name, paras = line[3:].strip(), []
        elif line.strip() and not line.startswith("#"):
            paras.append(line.strip())
    if name:
        docs.append((name, paras, []))
    return docs


class Weights:
    def __init__(self, texts):
        self.n = len(texts)
        self.df = Counter(t for text in texts for t in tokens(text))

    def __call__(self, tok):
        return math.log2(1 + self.n / max(self.df.get(tok, 0), 1))


STOP_WORDS = frozenset("""
a about above after again against all am an and any are as at be because been before being
below between both but by can could did do does doing down during each few for from further
had has have having he her here hers him his how i if in into is it its itself just me more
most my no nor not now of off on once only or other our ours out over own same she should so
some such than that the their theirs them then there these they this those through to too
under until up very was we were what when where which while who whom why will with would you
your yours
""".split())


class NoStopWords:
    def __init__(self, weights):
        self.weights = weights

    def __call__(self, tok):
        return 0 if tok in STOP_WORDS else self.weights(tok)


ADVERSARIAL = [
    ("In summary", "In conclusion"),
    ("The Beginning", "The End"),
    ("The company will provide a written notice to the client before the end of the month in "
     "accordance with the terms of the agreement and with all rules that apply to the service.",
     "The agency will submit a formal report to the committee at the end of the quarter in "
     "response to the request of the chairman and with all data that apply to the project."),
    ("In the winter of the year the rain in the valley was heavier than the average for the "
     "region and the water in the river rose to a level that was close to the top of the bank.",
     "In the quarter of the year the cost of the project was higher than the estimate for the "
     "budget and the margin on the product fell to a level that was close to the bottom of the "
     "range."),
]


def total(bag, w):
    return sum(w(t) for t in bag) if w else len(bag)


def dice(a, b, w=None):
    size = total(a, w) + total(b, w)
    return 2 * total(a & b, w) / size if size else 0.0


def share_in(part, whole, w=None):
    whole_part = total(part, w)
    return total(part & whole, w) / whole_part if whole_part else 0.0


def split_ok(parts, whole, w, coverage):
    if not all(share_in(p, whole, w) >= 0.8 for p in parts):
        return False
    union = set().union(*parts)
    return share_in(whole, union, w) >= coverage


def join_ok(joined, sources, w):
    hits = 0
    for i, s in enumerate(sources):
        others = set().union(*(o for j, o in enumerate(sources) if j != i))
        own = s - others
        if own and total(s, w) and total(own & joined, w) / total(s, w) >= 0.5:
            hits += 1
    return hits >= 2


def words_of(text):
    return text.split()


def change_word(text, rng, new):
    words = words_of(text)
    if not any(spaceless(c) for c in text):
        i = rng.randrange(len(words))
        words[i] = new
        return " ".join(words)
    chars = list(text)
    i = rng.randrange(len(chars) - 1)
    chars[i:i + 2] = list(new[:2])
    return "".join(chars)


def add_words(text, rng, new):
    if any(spaceless(c) for c in text) and len(words_of(text)) < 3:
        i = rng.randrange(len(text))
        return text[:i] + new[:4] + text[i:]
    words = words_of(text)
    i = rng.randrange(len(words) + 1)
    return " ".join(words[:i] + new.split()[:2] + words[i:])


def halves(text):
    words = words_of(text)
    if len(words) >= 4:
        mid = len(words) // 2
        return " ".join(words[:mid]), " ".join(words[mid:])
    mid = len(text) // 2
    return text[:mid], text[mid:]


def short_insert(text, rng):
    words = words_of(text)
    if len(words) >= 4:
        i = rng.randrange(len(words) - 1)
        return " ".join(words[i:i + 2])
    i = rng.randrange(max(len(text) - 4, 1))
    return text[i:i + 4]


def main():
    root = Path(subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True,
                               text=True, check=True).stdout.strip())
    rng = random.Random(SEED)
    docs = markdown_documents(root) + cjk_documents()
    foreign = [w for _, paras, _ in docs for p in paras for w in words_of(p)]
    edits = {"one word changed": [], "two words added": []}
    labels_edit, labels_unrelated, adversarial = [], [], []
    unrelated, splits, joins, join_false, inserts = [], [], [], [], []
    for name, paras, heads in docs:
        w = Weights(paras + heads)
        bags = [tokens(p) for p in paras]
        for i, p in enumerate(paras):
            new = rng.choice(foreign) + " " + rng.choice(foreign)
            if any(spaceless(c) for c in p):
                new = rng.choice(paras)[:6]
            edits["one word changed"].append((bags[i], tokens(change_word(p, rng, new.split()[0])), w))
            edits["two words added"].append((bags[i], tokens(add_words(p, rng, new)), w))
            j = rng.randrange(len(paras))
            if j != i:
                unrelated.append((bags[i], bags[j], w))
            a, b = halves(p)
            splits.append(([tokens(a), tokens(b)], [tokens(a)], bags[i], w))
            k = (i + 1) % len(paras)
            joins.append((tokens(p + " " + paras[k]), [bags[i], bags[k]], w))
            m = rng.randrange(len(paras))
            if len({i, k, m}) == 3:
                join_false.append((bags[m], [bags[i], bags[k]], w))
            inserts.append((tokens(short_insert(p, rng)), bags[i], w))
        for i, h in enumerate(heads):
            if len(h.split()) < 3:
                continue
            new = rng.choice(foreign)
            labels_edit.append((tokens(h), tokens(change_word(h, rng, new)), w))
            labels_edit.append((tokens(h), tokens(add_words(h, rng, new + " " + rng.choice(foreign))), w))
            j = rng.randrange(len(heads))
            if j != i and heads[j].casefold() != h.casefold():
                labels_unrelated.append((tokens(h), tokens(heads[j]), w))
        for a, b in ADVERSARIAL:
            adversarial.append((tokens(a), tokens(b), Weights(paras + heads + [a])))

    n_docs = len(docs)
    n_paras = sum(len(p) for _, p, _ in docs)
    print(f"corpus: {n_docs} documents, {n_paras} paragraphs, "
          f"{sum(len(h) for _, _, h in docs)} headings (seed {SEED})")
    print()
    print("Rule 4: the share of edited pairs that the rule misses, and of unrelated pairs that it matches.")
    print()
    print("| Rule | Threshold | Missed: one word changed | Missed: two words added | Missed: edited heading "
          "| False: unrelated paragraphs | False: unrelated headings | False: reviewer pairs |")
    print("| --- | --- | --- | --- | --- | --- | --- | --- |")
    rules = (("Dice", lambda w: None), ("Dice weighted by rarity", lambda w: w),
             ("Weighted, no function words", NoStopWords))
    for rule, weight in rules:
        for threshold in (0.20, 0.25, 0.30, 0.35, 0.40, 0.45, 0.50, 0.55, 0.60):
            def rate(pairs, want):
                hits = sum((dice(a, b, weight(w)) >= threshold) == want for a, b, w in pairs)
                return f"{100 * (len(pairs) - hits) / max(len(pairs), 1):.1f} %"
            print(f"| {rule} | {threshold:.2f} | {rate(edits['one word changed'], True)} "
                  f"| {rate(edits['two words added'], True)} | {rate(labels_edit, True)} "
                  f"| {rate(unrelated, False)} | {rate(labels_unrelated, False)} "
                  f"| {rate(adversarial, False)} |")
    print()
    print("Short equal-count edits (weighted, no function words):")
    for a, b in (
        ("Total sales", "Net total quarterly revenue"),
        ("See Table 1", "Refer to Table 2"),
        ("Weather report for Monday", "Quarterly revenue grew"),
    ):
        score = dice(tokens(a), tokens(b), NoStopWords(Weights(["X", a, "Y"])))
        print(f"  {a!r} -> {b!r}: {100 * score:.1f} %")
    print()
    print("Rule 5: the split, the join and a short unrelated insert.")
    print()
    print("| Rule | Missed: split | Missed: one part kept (rule 4 or 5) | Missed: join | False: unrelated join "
          "| False: short insert takes a deleted paragraph |")
    print("| --- | --- | --- | --- | --- | --- |")
    for rule, weight, coverage in (("Split share 0.80, no coverage", lambda w: None, 0.0),
                                   ("Split share 0.80, coverage 0.50", lambda w: None, 0.5),
                                   ("Weighted, coverage 0.50", lambda w: w, 0.5),
                                   ("Weighted, no function words, coverage 0.50", NoStopWords, 0.5)):
        def wt(w):
            return weight(w)
        missed_split = sum(not split_ok(parts, whole, wt(w), coverage) for parts, _, whole, w in splits)
        missed_part = sum(not split_ok(one, whole, wt(w), coverage) and dice(one[0], whole, wt(w)) < 0.4
                          for _, one, whole, w in splits)
        missed_join = sum(not join_ok(j, s, wt(w)) for j, s, w in joins)
        false_join = sum(join_ok(j, s, wt(w)) for j, s, w in join_false)
        false_insert = sum(split_ok([i], whole, wt(w), coverage) for i, whole, w in inserts)
        n = len(splits)
        print(f"| {rule} | {100 * missed_split / n:.1f} % | {100 * missed_part / n:.1f} % "
              f"| {100 * missed_join / len(joins):.1f} % | {100 * false_join / max(len(join_false), 1):.1f} % "
              f"| {100 * false_insert / len(inserts):.1f} % |")
    print()
    print(f"pairs: {len(edits['one word changed'])} edited paragraphs of each kind, {len(labels_edit)} edited "
          f"headings, {len(unrelated)} unrelated paragraphs, {len(labels_unrelated)} unrelated headings, "
          f"{len(splits)} splits, {len(joins)} joins, {len(join_false)} unrelated joins, "
          f"{len(inserts)} short inserts")
    return 0


if __name__ == "__main__":
    sys.exit(main())
