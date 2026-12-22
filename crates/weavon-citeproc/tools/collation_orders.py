#!/usr/bin/env python3
"""Records the sort order of the pandoc program for each language.

Sorts a synthetic bibliography for each language tag and writes
`tests/fixtures/collation-orders.tsv`. One line holds tags with the same
order, a tab, and the titles in sort order. Two titles that sort as equal have
`=` between them. Run it from the crate folder:

    python3 tools/collation_orders.py PANDOC
"""

import json
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

CRATE = Path(__file__).resolve().parent.parent
STYLE = """<style xmlns="http://purl.org/net/xbiblio/csl" version="1.0" class="in-text">
<info><title>t</title><id>t</id></info>
<citation><layout><text variable="title"/></layout></citation>
<bibliography><sort><key variable="title"/></sort>
<layout><text variable="call-number"/></layout></bibliography></style>"""
# The other languages of common/collation in CLDR 38.1, and tags with subtags.
ROOT_ORDER = """und af am bg bo br bs bs-Cyrl ceb chr de de-AT dz el en en-US ff ff-Adlm
fr ga gl hsb hy id it ka km ko ku ky lb lo mn ms my ne nl ps pt ru smn sr sr-Latn sw
tk ug uz xh yi zu""".split()
SUBTAGS = """fr-CA ja es-MX es-MX-u-co-trad es-u-co-search sr-Cyrl az-Cyrl fa-AF nb-NO
de-CH-u-co-phonebk de-u-co-search sv-FI zh-CN zh-Hant-TW""".split()
HAN_ORDERS = "big5han gb2312 pinyin stroke zhuyin".split()
LETTERS = """cote coté côte côté a á ä å æ ą ab aa b c ch č ç cs cz d dd đ ð dz dž e é ë ê ẹ ə ɛ f ff g ğ gb
gy h hz x i í ì ı j k kp q l ll lj ł ly ľ m n ñ ng ny nj ŋ o ö ó ő ô ø œ õ ơ ɔ p ph r ř
rh s š ş sch sh ss ß sz t th ts ț þ ty u ü ú ű ū ư v w y ý ÿ ƴ z ž zs zz ʒ ʼ
α β γ а б г ґ ѓ д е ё є ж з и і ї й к ќ л о ө у ў ү ц ч ш ь ы э ю я
א ב ׳ ״ ا آ أ ب پ ت ة ج چ د ر س ک ك گ و ه ہ ی ي ى ے
अ अं अः क क्ष ळ ह ज्ञ অ ং ক ক্ষ ণ ৎ ত ਅ ਂ ੜ અ અં ହ କ୍ଷ ஃ க க் ங ன ஜ ஸ ಅ ಂ ೞ ക ക് ൗ
අ ං ඤ ඥ ග ก า ำ ๆ ฯ 가 나 あ ア い か が カー ガー アーー アｰ ｱｰ ンー ゝー パ ㇰー aー ー 一 丁 中 人 国 國 文 漢""".split()


def sort(pandoc, tag, titles):
    references = [
        {"id": f"r{i}", "type": "book", "title": title, "call-number": f"n{i}"}
        for i, title in titles
    ]
    with tempfile.TemporaryDirectory() as folder:
        Path(folder, "refs.json").write_text(json.dumps(references))
        Path(folder, "style.csl").write_text(STYLE)
        command = [pandoc, "-f", "markdown", "-t", "plain", "--citeproc"]
        command += ["--bibliography=refs.json", "--csl=style.csl", f"-Mlang={tag}"]
        source = '---\nnocite: "@*"\n---\n'
        run = subprocess.run(
            command, input=source, cwd=folder, capture_output=True, text=True, timeout=120, check=True
        )
    return [int(number) for number in re.findall(r"n(\d+)", run.stdout)]


def order(pandoc, tag, titles):
    """Equal titles keep the order of the input, thus two runs show them."""
    numbered = list(enumerate(titles))
    first = sort(pandoc, tag, numbered)
    second = {i: at for at, i in enumerate(sort(pandoc, tag, numbered[::-1]))}
    line = titles[first[0]]
    for before, after in zip(first, first[1:]):
        line += ("=" if second[after] < second[before] else " ") + titles[after]
    return line


def titles_of(tag, tailored):
    own = [title for title in tailored.get(tag, []) if not re.search(r"[\s',=]", title)]
    titles = LETTERS + own + [title + "b" for title in own]
    if tag.partition("-u-co-")[2] in HAN_ORDERS:
        titles = titles + list("爱北京大学上海语言文字山川水火木金土日月张王李赵陈")
    return list(dict.fromkeys(titles))


def main():
    pandoc = sys.argv[1]
    tailored = {}
    for line in (CRATE / "src/collate/tailorings.tsv").read_text("utf-8").splitlines():
        tags, *entries = line.split("\t")
        sequences = [entry.partition("=")[0].split(" ") for entry in entries]
        for tag in tags.split(" "):
            tailored[tag] = ["".join(chr(int(cp, 16)) for cp in cps) for cps in sequences]
    tags = [*tailored, *SUBTAGS, *ROOT_ORDER]
    with ThreadPoolExecutor(4) as pool:
        orders = pool.map(lambda tag: order(pandoc, tag, titles_of(tag, tailored)), tags)
        same = {}
        for tag, line in zip(tags, orders):
            same.setdefault(line, []).append(tag)
    text = "".join(f"{' '.join(tags)}\t{line}\n" for line, tags in same.items())
    out = CRATE / "tests/fixtures/collation-orders.tsv"
    out.parent.mkdir(exist_ok=True)
    out.write_text(text, "utf-8")
    print(f"{len(tags)} tags, {len(same)} orders")


if __name__ == "__main__":
    main()
