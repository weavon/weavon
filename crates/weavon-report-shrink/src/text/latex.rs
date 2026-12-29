use super::{NameTable, Payload, balanced, known, prose};
use crate::{
    Result, Tree, Unsafe,
    tree::Piece::{CloseCustomEnv, CloseEnv, Command, CustomEnv, Environment, OpenEnv, Pair},
};
use weavon_base::{BoundedVec, Fuel};

const COMMANDS: &str = "section subsection subsubsection chapter paragraph subparagraph title subtitle maketitle tableofcontents listoffigures listoftables text textbf textit texttt textsf textrm textsc textsl textup textmd emph underline sout footnote footnotemark footnotetext marginpar caption label ref pageref eqref nameref autoref cref Cref cite citep citet autocite parencite textcite footcite nocite item frac dfrac tfrac binom sqrt sum prod int oint lim left right big Big bigg Bigg over overset underset stackrel hat bar vec tilde dot ddot overline overbrace underbrace mathrm mathbf mathit mathsf mathtt mathcal mathbb mathfrak mathscr boldsymbol operatorname displaystyle textstyle scriptstyle times cdot cdots ldots dots alpha beta gamma delta epsilon theta lambda mu pi sigma omega infty partial nabla forall exists in notin subset subseteq cup cap pm mp leq geq neq approx equiv sim to rightarrow leftarrow Rightarrow Leftarrow iff mapsto linebreak newline pagebreak newpage clearpage cleardoublepage hline cline toprule midrule bottomrule multicolumn multirow centering raggedright raggedleft url nolinkurl href hyperlink hypertarget includegraphics par thanks part frame frametitle framesubtitle parbox mbox sbox hbox vbox fbox framebox makebox raisebox colorbox fcolorbox textcolor color index glossary LaTeX TeX setcounter addtocounter stepcounter setlength addtolength vspace hspace quad qquad phantom vphantom hphantom rule noindent indent tiny scriptsize footnotesize small normalsize large Large LARGE huge Huge bfseries itshape ttfamily sffamily rmfamily scshape mdseries upshape slshape normalfont newblock bibitem";

const ENVS: &str = "document itemize itemize* enumerate enumerate* description description* align align* alignat alignat* flalign flalign* equation equation* eqnarray eqnarray* gather gather* multline multline* split subequations displaymath math array matrix pmatrix bmatrix Bmatrix vmatrix Vmatrix smallmatrix cases dcases rcases aligned gathered tabular tabular* tabularx longtable supertabular tabbing table table* figure figure* wrapfigure subfigure subtable minipage quote quotation verse center flushleft flushright abstract titlepage letter theorem proof lemma corollary proposition definition remark example exercise solution frame block columns column verbatim verbatim* Verbatim BVerbatim LVerbatim SaveVerbatim lstlisting minted alltt comment filecontents filecontents* Shaded Highlighting thebibliography tikzpicture pgfpicture scope axis picture multicols sloppypar landscape sidewaystable sidewaysfigure CJK CJK* list trivlist footnotesize small large algorithm algorithmic shaded framed mdframed tcolorbox singlespace onehalfspace doublespace spacing adjustbox forest";

const VERBATIM_ENVS: &str = "verbatim verbatim* Verbatim BVerbatim LVerbatim SaveVerbatim lstlisting minted comment filecontents filecontents* Highlighting";

const PREAMBLE_CMDS: &str = "documentclass documentstyle usepackage RequirePackage author date institute address email hypersetup geometry bibliography bibliographystyle newenvironment renewenvironment NewDocumentCommand RenewDocumentCommand ProvideDocumentCommand DeclareDocumentCommand DeclareRobustCommand DeclareOption DeclareTextCommand DeclareFontEncoding DeclareFontSubstitution DeclareSymbolFont DeclareMathAlphabet DeclareMathSymbol let";

const SYNTHETIC_MACROS: [&str; 52] = [
    "mza", "mzb", "mzc", "mzd", "mze", "mzf", "mzg", "mzh", "mzi", "mzj", "mzk", "mzl", "mzm",
    "mzn", "mzo", "mzp", "mzq", "mzr", "mzs", "mzt", "mzu", "mzv", "mzw", "mzx", "mzy", "mzz",
    "nza", "nzb", "nzc", "nzd", "nze", "nzf", "nzg", "nzh", "nzi", "nzj", "nzk", "nzl", "nzm",
    "nzn", "nzo", "nzp", "nzq", "nzr", "nzs", "nzt", "nzu", "nzv", "nzw", "nzx", "nzy", "nzz",
];

fn synthetic_macro(
    macros: &mut NameTable,
    name: &str,
    f: &mut Fuel,
) -> Result<Option<&'static str>> {
    let idx = macros.intern(name.as_bytes(), f)?;
    Ok(SYNTHETIC_MACROS.get(usize::from(idx)).copied())
}

fn parse_macro_header<'a>(cmd: &str, after_cmd: &'a str) -> Option<(&'a str, bool, &'a str)> {
    if matches!(cmd, "newcommand" | "renewcommand" | "providecommand") {
        let probe = after_cmd
            .strip_prefix('*')
            .unwrap_or(after_cmd)
            .trim_start();
        let (raw_name, tail) = probe.strip_prefix("{\\")?.split_once('}')?;
        if raw_name.is_empty()
            || !raw_name.bytes().all(|b| b.is_ascii_alphabetic())
            || known_exact(raw_name, COMMANDS).is_some()
            || known_exact(raw_name, PREAMBLE_CMDS).is_some()
        {
            return None;
        }
        let mut rest = tail.trim_start();
        let mut has_args = false;
        let rb = rest.as_bytes();
        if rb.len() >= 3 && rb[0] == b'[' && (b'1'..=b'9').contains(&rb[1]) && rb[2] == b']' {
            has_args = true;
            rest = rest[3..].trim_start();
        }
        let body_rest = rest.strip_prefix('{')?;
        return Some((raw_name, has_args, body_rest));
    }
    if matches!(cmd, "def" | "gdef" | "edef" | "xdef") {
        let after_bs = after_cmd.trim_start().strip_prefix('\\')?;
        let n = after_bs.bytes().take_while(u8::is_ascii_alphabetic).count();
        if n == 0 {
            return None;
        }
        let raw_name = &after_bs[..n];
        if known_exact(raw_name, COMMANDS).is_some()
            || known_exact(raw_name, PREAMBLE_CMDS).is_some()
        {
            return None;
        }
        let mut rest = &after_bs[n..];
        let mut has_args = false;
        loop {
            let trimmed = rest.trim_start();
            let tb = trimmed.as_bytes();
            if tb.len() >= 2 && tb[0] == b'#' && (b'1'..=b'9').contains(&tb[1]) {
                has_args = true;
                rest = &trimmed[2..];
            } else {
                rest = trimmed;
                break;
            }
        }
        let body_rest = rest.strip_prefix('{')?;
        return Some((raw_name, has_args, body_rest));
    }
    None
}

fn prescan_macros(s: &str, macros: &mut NameTable, f: &mut Fuel) -> Result<()> {
    let mut rest = s;
    while let Some(pos) = rest.find('\\') {
        f.step(1)?;
        rest = &rest[pos + 1..];
        let n = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        let cmd = &rest[..n];
        rest = &rest[n..];
        if let Some((raw_name, _, body_rest)) = parse_macro_header(cmd, rest)
            && let Ok((_, Some(_))) = balanced(body_rest, "{", "}", f)
        {
            let _ = synthetic_macro(macros, raw_name, f)?;
        }
    }
    Ok(())
}

fn find_macro(macros: &NameTable, name: &str) -> Option<&'static str> {
    let hash = weavon_base::hash::Sha256::digest(name.as_bytes()).into_bytes();
    macros
        .hashes
        .iter()
        .position(|h| *h == hash)
        .and_then(|pos| SYNTHETIC_MACROS.get(pos).copied())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EnvId {
    Std(&'static str),
    Custom(u16),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Close {
    Delim(&'static str),
    Env(EnvId),
}

fn known_exact(name: &str, names: &'static str) -> Option<&'static str> {
    names.split_ascii_whitespace().find(|n| *n == name)
}

fn is_valid_tabular_spec(spec: &str) -> bool {
    let mut saw_col = false;
    let mut depth = 0usize;
    for c in spec.chars() {
        if c == '{' {
            depth += 1;
            continue;
        }
        if c == '}' {
            if depth == 0 {
                return false;
            }
            depth -= 1;
            continue;
        }
        if depth > 0 {
            continue;
        }
        match c {
            'l' | 'c' | 'r' | 'p' | 'm' | 'b' | 'X' | 'S' | 'L' | 'C' | 'R' => saw_col = true,
            '|' | '@' | '!' | '*' | '>' | '<' | ':' | ' ' | '\t' | '\n' | '\r' => {}
            _ => return false,
        }
    }
    depth == 0 && saw_col
}

fn skip_preamble_cmd(s: &mut &str, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    *s = s.strip_prefix('*').unwrap_or(s);
    let trimmed = s.trim_start();
    if let Some(after_bs) = trimmed.strip_prefix('\\') {
        let len = after_bs
            .bytes()
            .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
            .count();
        let take = if len > 0 {
            len
        } else {
            after_bs.chars().next().map_or(0, char::len_utf8)
        };
        if take > 0 {
            inv.preamble(&after_bs.as_bytes()[..take], f)?;
            *s = &after_bs[take..];
        }
    }
    loop {
        let rest = s.trim_start();
        if let Some(after_hash) = rest.strip_prefix('#') {
            if let Some(d) = after_hash.chars().next().filter(char::is_ascii_digit) {
                *s = &after_hash[d.len_utf8()..];
                continue;
            }
            break;
        }
        if let Some(after_eq) = rest.strip_prefix('=') {
            *s = after_eq;
            let next = s.trim_start();
            if let Some(after_bs) = next.strip_prefix('\\') {
                let len = after_bs
                    .bytes()
                    .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
                    .count();
                let take = if len > 0 {
                    len
                } else {
                    after_bs.chars().next().map_or(0, char::len_utf8)
                };
                inv.preamble(&after_bs.as_bytes()[..take], f)?;
                *s = &after_bs[take..];
            }
            break;
        }
        if rest.starts_with(['{', '[']) {
            let (left, right) = if rest.starts_with('{') {
                ("{", "}")
            } else {
                ("[", "]")
            };
            let (value, tail) = balanced(&rest[1..], left, right, f)?;
            inv.preamble(value.as_bytes(), f)?;
            if let Some(tail) = tail {
                *s = tail;
            } else {
                *s = "";
                break;
            }
        } else {
            break;
        }
    }
    Ok(())
}

fn find_verbatim_end<'a>(
    s: &'a str,
    raw_env: &str,
    f: &mut Fuel,
) -> Result<Option<(&'a str, &'a str)>> {
    let mut scan = 0usize;
    while let Some(rel) = s[scan..].find("\\end") {
        f.step(1)?;
        let idx = scan + rel;
        let after = &s[idx + 4..];
        let trimmed = after.trim_start();
        if let Some(inside) = trimmed.strip_prefix('{')
            && let Some(after_name) = inside.strip_prefix(raw_env)
            && let Some(rest) = after_name.strip_prefix('}')
        {
            return Ok(Some((&s[..idx], rest)));
        }
        scan = idx + 4;
    }
    Ok(None)
}

fn intern_env(
    raw: &str,
    envs: &mut NameTable,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<EnvId> {
    if let Some(std_env) = known_exact(raw, ENVS).or_else(|| known(raw, ENVS)) {
        inv.syntax(std_env)?;
        Ok(EnvId::Std(std_env))
    } else {
        inv.field(raw.as_bytes(), f)?;
        Ok(EnvId::Custom(envs.intern(raw.as_bytes(), f)?))
    }
}

struct TexState {
    open_envs: BoundedVec<EnvId>,
    envs: NameTable,
    macros: NameTable,
}

fn scan_macro_def<'a>(
    cmd: &str,
    after_cmd: &'a str,
    s: &mut &'a str,
    state: &mut TexState,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    if let Some((raw_name, has_args, body_rest)) = parse_macro_header(cmd, after_cmd) {
        let (body, tail) = balanced(body_rest, "{", "}", f)?;
        if let Some(tail) = tail
            && let Some(syn) = synthetic_macro(&mut state.macros, raw_name, f)?
        {
            inv.field(raw_name.as_bytes(), f)?;
            let is_def = matches!(cmd, "def" | "gdef" | "edef" | "xdef");
            let open = if is_def { "\\def\\" } else { "\\newcommand{\\" };
            let mid = match (is_def, has_args) {
                (true, true) => "#1{",
                (true, false) => "{",
                (false, true) => "}[1]{",
                (false, false) => "}{",
            };
            let def_node = t.start(Pair(open, "}"), false, f)?;
            t.fixed(syn, f)?;
            t.fixed(mid, f)?;
            let mut body_slice = body;
            let _ = scan_tex(&mut body_slice, None, state, t, inv, f)?;
            t.end(def_node, f)?;
            *s = tail;
            return Ok(());
        }
    }
    let mut skip = after_cmd;
    skip_preamble_cmd(&mut skip, inv, f)?;
    *s = skip;
    Ok(())
}

fn scan_env_args(
    name: &'static str,
    s: &mut &str,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    if matches!(name, "tabular*" | "tabularx")
        && let Some(rest) = s.trim_start().strip_prefix('{')
    {
        let (width, tail) = balanced(rest, "{", "}", f)?;
        inv.payload(width.as_bytes(), f)?;
        if let Some(tail) = tail {
            *s = tail;
            t.fixed("{1in}", f)?;
        } else {
            *s = "";
        }
    }
    if matches!(
        name,
        "tabular" | "tabular*" | "tabularx" | "array" | "longtable"
    ) {
        if let Some(rest) = s.trim_start().strip_prefix('[') {
            let (alignment, tail) = balanced(rest, "[", "]", f)?;
            inv.payload(alignment.as_bytes(), f)?;
            if let Some(tail) = tail {
                *s = tail;
                t.fixed(
                    match alignment.trim() {
                        "b" => "[b]",
                        "t" => "[t]",
                        _ => "[c]",
                    },
                    f,
                )?;
            } else {
                *s = "";
            }
        }
        if let Some(rest) = s.trim_start().strip_prefix('{') {
            let (spec, tail) = balanced(rest, "{", "}", f)?;
            inv.payload(spec.as_bytes(), f)?;
            if let Some(tail) = tail {
                *s = tail;
                t.fixed(
                    if is_valid_tabular_spec(spec) {
                        "{cc}"
                    } else {
                        "{q}"
                    },
                    f,
                )?;
            } else {
                *s = "";
            }
        }
    } else if name == "minipage" {
        while let Some(rest) = s.trim_start().strip_prefix('[') {
            let (opt, tail) = balanced(rest, "[", "]", f)?;
            inv.payload(opt.as_bytes(), f)?;
            if let Some(tail) = tail {
                *s = tail;
            } else {
                *s = "";
                break;
            }
        }
        if let Some(rest) = s.trim_start().strip_prefix('{') {
            let (width, tail) = balanced(rest, "{", "}", f)?;
            inv.payload(width.as_bytes(), f)?;
            if let Some(tail) = tail {
                *s = tail;
                t.fixed("{1in}", f)?;
            } else {
                *s = "";
            }
        }
    }
    Ok(())
}

fn scan_begin_env(
    s: &mut &str,
    state: &mut TexState,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    let Some((raw_env, rest)) = s
        .trim_start()
        .strip_prefix('{')
        .and_then(|after| after.split_once('}'))
    else {
        return t.leaf("\\begin{", f);
    };
    *s = rest;
    let trimmed_env = raw_env.trim();
    if let Some(verb_env) = known_exact(trimmed_env, VERBATIM_ENVS) {
        inv.syntax(verb_env)?;
        if let Some((body, tail)) = find_verbatim_end(s, trimmed_env, f)? {
            inv.payload(body.as_bytes(), f)?;
            let i = t.start(Environment(verb_env), false, f)?;
            t.leaf("w", f)?;
            t.end(i, f)?;
            *s = tail;
        } else {
            inv.payload(s.as_bytes(), f)?;
            let i = t.start(OpenEnv(verb_env), false, f)?;
            t.leaf("w", f)?;
            t.end(i, f)?;
            *s = "";
        }
        return Ok(());
    }
    let env_id = intern_env(trimmed_env, &mut state.envs, inv, f)?;
    let piece = match env_id {
        EnvId::Std(name) => Environment(name),
        EnvId::Custom(idx) => CustomEnv(idx),
    };
    let i = t.start(piece, false, f)?;
    if let EnvId::Std(name) = env_id {
        scan_env_args(name, s, t, inv, f)?;
    }
    *s = s
        .strip_prefix("\r\n")
        .or_else(|| s.strip_prefix('\n'))
        .unwrap_or(s);
    state.open_envs.push(env_id, f)?;
    let matched = scan_tex(s, Some(Close::Env(env_id)), state, t, inv, f)?;
    let _ = state.open_envs.pop();
    if !matched {
        t.unclose(i);
    }
    t.end(i, f)
}

fn scan_verb(s: &mut &str, t: &mut Tree, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    let star = s.starts_with('*');
    let rest = s.strip_prefix('*').unwrap_or(s);
    let Some(delimiter) = rest.chars().next().filter(|c| !c.is_whitespace()) else {
        return t.leaf(if star { r"\verb*" } else { r"\verb" }, f);
    };
    let body_start = &rest[delimiter.len_utf8()..];
    if let Some((value, tail)) = body_start.split_once(delimiter)
        && !value.contains(['\r', '\n'])
    {
        inv.payload(value.as_bytes(), f)?;
        t.leaf(if star { r"\verb*|w|" } else { r"\verb|w|" }, f)?;
        *s = tail;
    } else {
        let (line, tail) = body_start.split_once('\n').unwrap_or((body_start, ""));
        inv.payload(line.as_bytes(), f)?;
        t.leaf(if star { "\\verb*|w\n" } else { "\\verb|w\n" }, f)?;
        *s = tail;
    }
    Ok(())
}

fn scan_known_cmd(
    std_cmd: &'static str,
    s: &mut &str,
    state: &mut TexState,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<()> {
    inv.syntax(std_cmd)?;
    let i = t.start(Command(std_cmd), false, f)?;
    if let Some(rest) = s.strip_prefix('*') {
        t.leaf("*", f)?;
        *s = rest;
    }
    while s.starts_with(['{', '[']) {
        let (left, right) = if s.starts_with('{') {
            ("{", "}")
        } else {
            ("[", "]")
        };
        *s = &s[1..];
        let j = t.start(Pair(left, right), true, f)?;
        let matched = scan_tex(s, Some(Close::Delim(right)), state, t, inv, f)?;
        if !matched {
            t.unclose(j);
        }
        t.end(j, f)?;
    }
    t.end(i, f)
}

fn scan_tex(
    s: &mut &str,
    close: Option<Close>,
    state: &mut TexState,
    t: &mut Tree,
    inv: &mut dyn Payload,
    f: &mut Fuel,
) -> Result<bool> {
    while !s.is_empty() {
        f.step(1)?;
        if let Some(Close::Delim(end)) = close
            && let Some(tail) = s.strip_prefix(end)
        {
            *s = tail;
            return Ok(true);
        }
        if s.starts_with('%') {
            let (comment, tail) = s.split_once('\n').unwrap_or((s, ""));
            inv.payload(comment.as_bytes(), f)?;
            *s = tail;
            continue;
        }
        if let Some(tail) = s.strip_prefix('\\') {
            let n = tail.bytes().take_while(u8::is_ascii_alphabetic).count();
            if n == 0 {
                let Some(c) = tail.chars().next() else {
                    t.leaf("\\", f)?;
                    *s = "";
                    continue;
                };
                *s = &tail[c.len_utf8()..];
                if c == '\\' {
                    t.leaf("\\\\\n", f)?;
                } else if matches!(c, '[' | '(') {
                    let (l, r) = if c == '[' {
                        ("\\[", "\\]")
                    } else {
                        ("\\(", "\\)")
                    };
                    let i = t.start(Pair(l, r), false, f)?;
                    let matched = scan_tex(s, Some(Close::Delim(r)), state, t, inv, f)?;
                    if !matched {
                        t.unclose(i);
                    }
                    t.end(i, f)?;
                }
                continue;
            }
            let cmd = &tail[..n];
            let after_cmd = &tail[n..];
            if cmd == "endinput" {
                inv.payload(after_cmd.as_bytes(), f)?;
                *s = "";
                return Ok(close.is_none());
            }
            if cmd == "iffalse" {
                if let Some((skipped, rest)) = after_cmd.split_once("\\fi") {
                    inv.payload(skipped.as_bytes(), f)?;
                    *s = rest;
                } else {
                    inv.payload(after_cmd.as_bytes(), f)?;
                    *s = "";
                }
                continue;
            }
            if cmd == "verb" {
                *s = after_cmd;
                scan_verb(s, t, inv, f)?;
                continue;
            }
            if matches!(
                cmd,
                "newcommand" | "renewcommand" | "providecommand" | "def" | "gdef" | "edef" | "xdef"
            ) {
                scan_macro_def(cmd, after_cmd, s, state, t, inv, f)?;
                continue;
            }
            if known_exact(cmd, PREAMBLE_CMDS).is_some() {
                *s = after_cmd;
                skip_preamble_cmd(s, inv, f)?;
                if cmd == "documentclass" {
                    t.leaf("\\documentclass{article}\n", f)?;
                }
                continue;
            }
            if cmd == "end" {
                let Some(after_open) = after_cmd.trim_start().strip_prefix('{') else {
                    *s = after_cmd;
                    t.leaf("\\end", f)?;
                    continue;
                };
                let Some((raw_env, rest)) = after_open.split_once('}') else {
                    *s = after_cmd;
                    t.leaf("\\end{", f)?;
                    continue;
                };
                let env_id = intern_env(raw_env.trim(), &mut state.envs, inv, f)?;
                if close == Some(Close::Env(env_id)) {
                    *s = rest;
                    return Ok(true);
                }
                if state.open_envs.contains(&env_id) {
                    return Ok(false);
                }
                *s = rest;
                match env_id {
                    EnvId::Std(name) => t.leaf_piece(CloseEnv(name), false, f)?,
                    EnvId::Custom(idx) => t.leaf_piece(CloseCustomEnv(idx), false, f)?,
                }
                continue;
            }
            if cmd == "begin" {
                *s = after_cmd;
                scan_begin_env(s, state, t, inv, f)?;
                continue;
            }
            *s = after_cmd;
            if let Some(std_cmd) = known_exact(cmd, COMMANDS).or_else(|| known(cmd, COMMANDS)) {
                scan_known_cmd(std_cmd, s, state, t, inv, f)?;
            } else if let Some(syn) = find_macro(&state.macros, cmd) {
                inv.field(cmd.as_bytes(), f)?;
                t.leaf_piece(Command(syn), false, f)?;
            } else {
                inv.payload(cmd.as_bytes(), f)?;
            }
            continue;
        }
        let pair = if s.starts_with("$$") {
            Some(("$$", "$$"))
        } else if s.starts_with('$') {
            Some(("$", "$"))
        } else if s.starts_with('{') {
            Some(("{", "}"))
        } else {
            None
        };
        if let Some((left, right)) = pair {
            *s = &s[left.len()..];
            let piece = match left {
                "$$" => Pair("$$ ", " $$"),
                "$" => Pair("$ ", " $"),
                _ => Pair(left, right),
            };
            let i = t.start(piece, false, f)?;
            let matched = scan_tex(s, Some(Close::Delim(right)), state, t, inv, f)?;
            if !matched {
                t.unclose(i);
            }
            t.end(i, f)?;
        } else if let Some(rest) = s.strip_prefix('}') {
            t.leaf("}", f)?;
            *s = rest;
        } else if let Some(rest) = s.strip_prefix('&') {
            t.leaf("&", f)?;
            *s = rest;
        } else if let Some(rest) = s.strip_prefix('|') {
            t.leaf("|", f)?;
            *s = rest;
        } else if let Some(rest) = s.strip_prefix('#') {
            if rest
                .as_bytes()
                .first()
                .is_some_and(|b| (b'1'..=b'9').contains(b))
            {
                inv.syntax("#1")?;
                t.leaf("#1", f)?;
                *s = &rest[1..];
            } else {
                *s = rest;
            }
        } else {
            let n = s
                .find(['\\', '$', '{', '}', '%', '&', ']', '|', '#', '\n'])
                .unwrap_or(s.len());
            if n == 0 {
                if let Some(after_nl) = s.strip_prefix('\n') {
                    if !after_nl
                        .trim_start_matches([' ', '\t'])
                        .starts_with("\\end{")
                    {
                        t.leaf("\n", f)?;
                    }
                    *s = after_nl;
                } else {
                    if s.starts_with(']') {
                        t.leaf("]", f)?;
                    }
                    *s = &s[1..];
                }
            } else {
                prose(&s[..n], t, inv, f)?;
                *s = &s[n..];
            }
        }
    }
    Ok(close.is_none())
}

pub(super) fn build(s: &str, t: &mut Tree, inv: &mut dyn Payload, f: &mut Fuel) -> Result<()> {
    let mut rest = s.trim();
    let mut state = TexState {
        open_envs: BoundedVec::new(),
        envs: NameTable::new(),
        macros: NameTable::new(),
    };
    prescan_macros(rest, &mut state.macros, f)?;
    let _ = scan_tex(&mut rest, None, &mut state, t, inv, f)?;
    if !rest.is_empty() {
        return Err(Unsafe);
    }
    Ok(())
}
