#!/usr/bin/env python3
"""Asks the Pandoc oracle how the HTML writer treats each attribute name and
writes the attribute tables.

Method: the candidate names below come from the attribute index and the event
handler list of the WHATWG HTML standard, the ARIA attributes, RDFa, microdata
and obsolete HTML4 attributes. The author wrote the list; nothing comes from
the Pandoc source. For each name the script writes one element of each kind
(span, div, heading, link, image, inline code, table, row, cell) with the
attribute `NAME="v"`, converts it with `pandoc -f json -t html` and `-t html4`,
and records the name that the output has: NAME, data-NAME or nothing.

Usage: WEAVON_ORACLE_PANDOC=... python3 crates/weavon-html/tools/attributes.py
The script writes the HTML5 table to `crates/weavon-core/src/shared/html_attributes.rs`
and the heading tables to `crates/weavon-html/src/attributes.rs`. Run it again
when the oracle changes.

Usage: python3 crates/weavon-html/tools/attributes.py --check
The script reads the names from the two files, writes the files again in memory
and exits with 1 when a file is different. This needs no oracle.

Result for Pandoc 3.14: the form of a name is the same for each element kind,
except headings (HTML4 keeps only a few names on a heading; `role` and
`epub:type` move to the section) and the `width` and `height` of images.
"""
import json, os, re, subprocess, sys
from pathlib import Path

HTML = """abbr accept accept-charset accesskey action allow allowfullscreen alpha alt as async
autocapitalize autocomplete autocorrect autofocus autoplay blocking charset checked cite class
closedby color colorspace cols colspan command commandfor content contenteditable controls coords
crossorigin data datetime decoding default defer dir dirname disabled download draggable enctype
enterkeyhint fetchpriority for form formaction formenctype formmethod formnovalidate formtarget
headers height hidden high href hreflang http-equiv imagesizes imagesrcset inert inputmode
integrity is ismap itemid itemprop itemref itemscope itemtype kind label lang list loading loop low
max maxlength media method min minlength multiple muted name nomodule nonce novalidate open optimum
pattern ping placeholder playsinline popover popovertarget popovertargetaction poster preload
readonly referrerpolicy rel required reversed rows rowspan sandbox scope selected
shadowrootclonable shadowrootdelegatesfocus shadowrootmode shadowrootserializable shape size sizes
slot span spellcheck src srcdoc srclang srcset start step style tabindex target title translate
type usemap value width wrap writingsuggestions id"""
EVENTS = """onabort onafterprint onauxclick onbeforeinput onbeforematch onbeforeprint onbeforetoggle
onbeforeunload onblur oncancel oncanplay oncanplaythrough onchange onclick onclose oncommand
oncontextlost oncontextmenu oncontextrestored oncopy oncuechange oncut ondblclick ondrag ondragend
ondragenter ondragexit ondragleave ondragover ondragstart ondrop ondurationchange onemptied onended
onerror onfocus onformdata onhashchange oninput oninvalid onkeydown onkeypress onkeyup
onlanguagechange onload onloadeddata onloadedmetadata onloadend onloadstart onmessage
onmessageerror onmousedown onmouseenter onmouseleave onmousemove onmouseout onmouseover onmouseup
onmousewheel onoffline ononline onpagehide onpagereveal onpageshow onpageswap onpaste onpause
onplay onplaying onpopstate onprogress onratechange onrejectionhandled onreset onresize onscroll
onscrollend onsecuritypolicyviolation onseeked onseeking onselect onshow onslotchange onsort
onstalled onstorage onsubmit onsuspend ontimeupdate ontoggle onunhandledrejection onunload
onvolumechange onwaiting onwheel"""
OTHER = """role aria-label aria-hidden about datatype inlist prefix property resource rev typeof vocab
align alink archive axis background bgcolor border cellpadding cellspacing char charoff classid
clear codebase codetype compact declare face frame frameborder hspace language link longdesc
marginheight marginwidth noresize noshade nowrap profile rules scheme scrolling standby summary
text valign valuetype version vlink vspace manifest typemustmatch updateviacache workertype
allowpaymentrequest allowusermedia xmlns xml:lang epub:type data-x x-foo foo number"""
NAMES = sorted(set((HTML + " " + EVENTS + " " + OTHER).split()))

ROOT = Path(__file__).resolve().parents[3]
CORE_OUT = ROOT / "crates/weavon-core/src/shared/html_attributes.rs"
HTML_OUT = ROOT / "crates/weavon-html/src/attributes.rs"
A = ["", [], []]
S = lambda t: {"t": "Str", "c": t}


def element(kind, key, index):
    kv = [[key, "v"]]
    mark = f"k{index}"
    if kind == "span":
        return {"t": "Para", "c": [{"t": "Span", "c": [["", [], kv], [S(mark)]]}]}
    if kind == "div":
        return {"t": "Div", "c": [["", [], kv], [{"t": "Para", "c": [S(mark)]}]]}
    if kind == "heading":
        return {"t": "Header", "c": [2, [mark, [], kv], [S(mark)]]}
    if kind == "link":
        return {"t": "Para", "c": [{"t": "Link", "c": [["", [], kv], [S(mark)], ["u", ""]]}]}
    if kind == "image":
        return {"t": "Para", "c": [{"t": "Image", "c": [["", [], kv], [S(mark)], ["u", ""]]}]}
    if kind == "code":
        return {"t": "Para", "c": [{"t": "Code", "c": [["", [], kv], mark]}]}
    attr = ["", [], kv]
    cell = [attr if kind == "cell" else A, {"t": "AlignDefault"}, 1, 1, [{"t": "Plain", "c": [S(mark)]}]]
    row = [attr if kind == "row" else A, [cell]]
    return {"t": "Table", "c": [attr if kind == "table" else A, [None, []],
                                [[{"t": "AlignDefault"}, {"t": "ColWidthDefault"}]], [A, []],
                                [[A, 0, [], [row]]], [A, []]]}


TAG = {"span": "span", "div": "div", "heading": "h2", "link": "a", "image": "img", "code": "code",
       "table": "table", "row": "tr", "cell": "td"}


def probe(kind, fmt):
    """Returns {name: output form} for one element kind and one format."""
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(2) as pool:
        forms = list(pool.map(lambda i: probe_one(kind, fmt, i), range(len(NAMES))))
    return dict(zip(NAMES, forms))


def probe_one(kind, fmt, i):
    """Returns the output form of name number `i`: plain, data, dropped, or section-..."""
    # One document for each name keeps the parse simple and robust.
    block = element(kind, NAMES[i], i)
    if True:
        doc = json.dumps({"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [block]})
        try:
            r = subprocess.run([os.environ["WEAVON_ORACLE_PANDOC"], "-f", "json", "-t", fmt, "--wrap=none"], input=doc.encode(),
                               capture_output=True, timeout=20)
            text = r.stdout.decode()
        except subprocess.TimeoutExpired:
            text = None
        key = NAMES[i]
        if text is None:
            return "timeout"
        tag = TAG[kind]
        m = re.search(r"<" + tag + r"(\s[^>]*)?>", text)
        attrs = m.group(1) or "" if m else ""
        # Only a pair with the probe value counts, not the identifier of the element.
        names = re.findall(r'\s([^\s=]+)="v"', attrs)
        section = re.search(r"<(section|div)\b([^>]*)>\s*<h2", text)
        form = "dropped"
        if key in names:
            form = "plain"
        elif "data-" + key in names:
            form = "data"
        if kind == "heading" and section:
            sec_names = re.findall(r'\s([^\s=]+)="v"', section.group(2))
            if key in sec_names or "data-" + key in sec_names:
                form = "section-" + form
        return form


def main():
    if sys.argv[1:] == ["--check"]:
        sys.exit(check())
    sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools"))
    from oracle import checked_oracle

    checked_oracle(os.environ.get("WEAVON_ORACLE_PANDOC"))
    kinds = ["span", "div", "heading", "link", "image", "code", "table", "row", "cell"]
    table = {}
    for fmt in ["html", "html4"]:
        for kind in kinds:
            table[(fmt, kind)] = probe(kind, fmt)
            print(fmt, kind, "done", file=sys.stderr)
    html5, html4_heading, section = names_of(table)
    for path, text in render(html5, html4_heading, section).items():
        path.write_text(text, encoding="utf-8")
    print(len(html5), len(html4_heading), section, file=sys.stderr)


def by_rule(name):
    """Names that Pandoc writes without `data-` by a rule, not by the list."""
    return name.startswith("data-") or name.startswith("aria-") or ":" in name


def names_of(table):
    span5 = table[("html", "span")]
    heading4 = table[("html4", "heading")]
    heading5 = table[("html", "heading")]
    html5 = sorted(n for n in NAMES if span5[n] == "plain" and not by_rule(n))
    html4_heading = sorted(n for n in NAMES if heading4[n] == "plain")
    section = sorted(n for n in NAMES if heading5[n].startswith("section-"))
    for kind in ["div", "link", "code", "table", "row", "cell"]:
        for fmt in ["html", "html4"]:
            other = table[(fmt, kind)]
            base = table[(fmt, "span")]
            assert other == base, (fmt, kind)
    return html5, html4_heading, section


def pack(names):
    text = ""
    for name in sorted(names, key=lambda n: (-len(n), n)):
        if name not in text:
            text += name
    return text, [(text.find(n), text.find(n) + len(n)) for n in sorted(names)]


def fnv1a(names):
    value = 0xCBF29CE484222325
    for name in names:
        for byte in name.encode() + b"\xff":
            value = ((value ^ byte) * 0x100000001B3) % 2**64
    digits = f"{value:016x}"
    return "0x" + "_".join(digits[i : i + 4] for i in range(0, 16, 4))


def render(html5, html4_heading, section):
    text, spans = pack(html5)
    text_lines = "".join(f'    "{text[i : i + 88]}",\n' for i in range(0, len(text), 88))
    span_lines = "".join(f"    Span::new({a}, {b}),\n" for a, b in spans)
    heading_lines = "".join(f'    "{n}",\n' for n in html4_heading)
    section_names = " | ".join(f'"{n}"' for n in section)
    core = CORE_TEMPLATE.format(
        count=len(spans), text=text_lines, spans=span_lines, fingerprint=fnv1a(html5)
    )
    html = HTML_TEMPLATE.format(
        count=len(html4_heading),
        names=heading_lines,
        kept="\n            | ".join(f'"{n}"' for n in html4_heading),
        section=section_names,
        fingerprint=fnv1a(html4_heading),
    )
    return {CORE_OUT: core, HTML_OUT: html}


def stored_names():
    core = CORE_OUT.read_text(encoding="utf-8")
    text = "".join(re.findall(r'^    "([^"]*)",$', core.split("const ATTRIBUTE_TEXT")[1].split(");")[0], re.M))
    spans = re.findall(r"^    Span::new\((\d+), (\d+)\),$", core.split("static HTML5_ATTRIBUTES")[1].split("];")[0], re.M)
    html5 = [text[int(a) : int(b)] for a, b in spans]
    html = HTML_OUT.read_text(encoding="utf-8")
    html4_heading = re.findall(r'^    "([^"]*)",$', html.split("static HTML4_KEPT_ON_HEADING")[1].split("];")[0], re.M)
    section = re.findall(r'"([^"]*)"', html.split("fn moves_to_section")[1].split("matches!(name, ")[1].split(")")[0])
    return html5, html4_heading, section


def check():
    stale = [path for path, text in render(*stored_names()).items() if path.read_text(encoding="utf-8") != text]
    for path in stale:
        print(f"{path.relative_to(ROOT)} is not up to date; run crates/weavon-html/tools/attributes.py", file=sys.stderr)
    return 1 if stale else 0


CORE_TEMPLATE = """\
// Generated by `crates/weavon-html/tools/attributes.py` from the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Do not edit.

/// Returns `true` when HTML5 permits the attribute name without a `data-`
/// prefix, as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->: a name of the HTML5 attribute list, or a name
/// that starts with `data-` or `aria-` or that contains a `:`.
pub fn is_html5_attribute(key: &str) -> bool {{
    key.starts_with("data-")
        || key.starts_with("aria-")
        || key.contains(':')
        || is_html5_attribute_name(key)
}}

fn is_html5_attribute_name(name: &str) -> bool {{
    HTML5_ATTRIBUTES
        .binary_search_by(|&span| text(span).cmp(name))
        .is_ok()
}}

#[derive(Clone, Copy)]
struct Span {{
    start: u16,
    end: u16,
}}

impl Span {{
    const fn new(start: u16, end: u16) -> Self {{
        Self {{ start, end }}
    }}
}}

fn text(span: Span) -> &'static str {{
    ATTRIBUTE_TEXT
        .get(usize::from(span.start)..usize::from(span.end))
        .unwrap_or_default()
}}

const ATTRIBUTE_TEXT: &str = concat!(
{text});

static HTML5_ATTRIBUTES: [Span; {count}] = [
{spans}];

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn attribute_table_matches_pre_pack_fingerprint() {{
        assert!(HTML5_ATTRIBUTES.windows(2).all(|w| text(w[0]) < text(w[1])));
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for &span in &HTML5_ATTRIBUTES {{
            let s = ATTRIBUTE_TEXT
                .get(usize::from(span.start)..usize::from(span.end))
                .expect("valid span");
            assert!(is_html5_attribute_name(s), "{{s}}");
            for byte in s.bytes().chain([0xFF]) {{
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }}
        }}
        assert_eq!(fp, {fingerprint});
        assert!(!is_html5_attribute_name(""));
        assert!(!is_html5_attribute_name("not-an-attr"));
    }}
}}
"""

HTML_TEMPLATE = """\
// Generated by `tools/attributes.py` from the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Do not edit.
//! The attribute names that the HTML writer treats specially.

pub(crate) fn html4_keeps_heading_attribute(name: &str) -> bool {{
    weavon_ast::is_name!(
        name,
        {kept}
    )
}}

pub(crate) fn moves_to_section(name: &str) -> bool {{
    matches!(name, {section})
}}

#[cfg(test)]
static HTML4_KEPT_ON_HEADING: [&str; {count}] = [
{names}];

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn attribute_tables_match_pre_pack_fingerprints() {{
        assert!(HTML4_KEPT_ON_HEADING.windows(2).all(|w| w[0] < w[1]));
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for name in HTML4_KEPT_ON_HEADING {{
            assert!(html4_keeps_heading_attribute(name), "{{name}}");
            for byte in name.bytes().chain([0xFF]) {{
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }}
        }}
        assert_eq!(fp, {fingerprint});
        assert!(!html4_keeps_heading_attribute(""));
        assert!(!html4_keeps_heading_attribute("not-an-attr"));
        assert!(moves_to_section("epub:type"));
        assert!(moves_to_section("role"));
        assert!(!moves_to_section("class"));
    }}
}}
"""


if __name__ == "__main__":
    main()
