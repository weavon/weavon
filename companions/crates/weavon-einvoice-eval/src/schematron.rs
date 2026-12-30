use crate::{
    Descriptor, Error, Findings, Result, Severity,
    descriptor::Closure,
    nested,
    xml::{El, SCH, ncname},
    xpath::{Item, Namespaces, Program, Vars, truth},
};
use weavon_base::{BoundedVec as List, Fuel};

const BAD: Error = Error::Schematron;
type Lets<'a> = List<(&'a str, Program<'a>)>;
struct Test<'a> {
    id: &'a str,
    message: &'a str,
    report: bool,
    severity: Severity,
    condition: Program<'a>,
}
struct Rule<'a> {
    context: Program<'a>,
    bindings: Lets<'a>,
    tests: List<Test<'a>>,
}
struct Pattern<'a> {
    bindings: Lets<'a>,
    rules: List<Rule<'a>>,
}
struct Plan<'a> {
    bindings: Lets<'a>,
    patterns: List<Pattern<'a>>,
}

fn required<'a>(el: El<'a>, key: &str) -> Result<&'a str> {
    el.attr(key).filter(|s| !s.is_empty()).ok_or(BAD)
}
fn level(flag: &str) -> Result<Severity> {
    match flag {
        "fatal" | "error" | "Error" | "ERROR" | "FATAL" => Ok(Severity::Error),
        "warning" | "Warning" | "WARNING" | "warn" => Ok(Severity::Warning),
        "information" | "info" | "Info" | "INFO" | "Information" => Ok(Severity::Info),
        _ => Err(BAD),
    }
}
fn expand<'a>(files: &'a Closure, el: El<'a>, out: &mut List<El<'a>>, f: &mut Fuel) -> Result<()> {
    nested(f, |f| {
        for e in el.children() {
            f.step(1 + e.attrs.len())?;
            if e.uri != SCH {
                return Err(BAD);
            }
            match e.local() {
                "include" | "extends" => {
                    let dest = if let Some(id) = e.attr("rule") {
                        if e.local() != "extends" || e.attr("href").is_some() {
                            return Err(BAD);
                        }
                        let mut dest = None;
                        for root in files.roots() {
                            f.step(root.end)?;
                            for i in 1..root.end {
                                let r = root.doc.el(i);
                                if r.is(SCH, "rule")
                                    && r.attr("abstract") == Some("true")
                                    && r.attr("id") == Some(id)
                                    && dest.replace(r).is_some()
                                {
                                    return Err(BAD);
                                }
                            }
                        }
                        dest.ok_or(BAD)?
                    } else {
                        files.target(e, f)?
                    };
                    if dest.uri != SCH {
                        return Err(BAD);
                    }
                    if dest.local() == el.local() || dest.local() == "extends" {
                        expand(files, dest, out, f)?
                    } else if e.local() == "include" {
                        out.push(dest, f)?
                    } else {
                        return Err(BAD);
                    }
                }
                "title" | "p" | "diagnostics" => {}
                _ => out.push(e, f)?,
            }
        }
        Ok(())
    })
}
fn binding<'a>(n: El<'a>, ns: &Namespaces<'a>, vars: &mut Lets<'a>, f: &mut Fuel) -> Result<()> {
    let key = required(n, "name")?;
    f.step(vars.len())?;
    if !ncname(key) || vars.iter().any(|(k, _)| *k == key) {
        return Err(BAD);
    }
    vars.push(
        (key, Program::compile(required(n, "value")?, ns, false, f)?),
        f,
    )?;
    Ok(())
}
impl<'a> Plan<'a> {
    fn compile(files: &'a Closure, phase: &str, f: &mut Fuel) -> Result<Self> {
        let root = files.root();
        if !root.is(SCH, "schema")
            || !matches!(
                root.attr("queryBinding"),
                None | Some("xslt" | "xslt2" | "xpath" | "xpath2")
            )
        {
            return Err(BAD);
        }
        let mut top = List::new();
        expand(files, root, &mut top, f)?;
        let mut ns = Namespaces {
            bindings: List::new(),
            xpath1: matches!(root.attr("queryBinding"), None | Some("xslt" | "xpath")),
        };
        let mut active = List::new();
        let phase = if phase == "#DEFAULT" {
            root.attr("defaultPhase").unwrap_or("#ALL")
        } else {
            phase
        };
        let mut found = phase == "#ALL";
        for &n in top.iter() {
            match n.local() {
                "ns" => {
                    let prefix = required(n, "prefix")?;
                    let uri = required(n, "uri")?;
                    f.step(ns.bindings.len())?;
                    if !ncname(prefix) || ns.bindings.iter().any(|&(p, u)| p == prefix && u != uri)
                    {
                        return Err(BAD);
                    }
                    ns.bindings.push((prefix, uri), f)?;
                }
                "phase" if required(n, "id")? == phase => {
                    if found {
                        return Err(BAD);
                    }
                    found = true;
                    for a in n.children() {
                        if !a.is(SCH, "active") {
                            return Err(BAD);
                        }
                        active.push(required(a, "pattern")?, f)?;
                    }
                }
                "phase" | "pattern" | "let" => {}
                _ => return Err(BAD),
            }
        }
        if !found {
            return Err(BAD);
        }
        for &id in active.iter() {
            f.step(top.len())?;
            if top
                .iter()
                .filter(|n| n.local() == "pattern" && n.attr("id") == Some(id))
                .count()
                != 1
            {
                return Err(BAD);
            }
        }
        let mut plan = Self {
            bindings: List::new(),
            patterns: List::new(),
        };
        for n in top.into_vec() {
            if n.local() == "let" {
                binding(n, &ns, &mut plan.bindings, f)?;
                continue;
            }
            if n.local() != "pattern" {
                continue;
            }
            if n.attr("is-a").is_some() || n.attr("abstract") == Some("true") {
                return Err(BAD);
            }
            f.step(1 + active.len())?;
            if phase != "#ALL" && !active.contains(&n.attr("id").unwrap_or("")) {
                continue;
            }
            let mut pattern = Pattern {
                bindings: List::new(),
                rules: List::new(),
            };
            let mut rules = List::new();
            expand(files, n, &mut rules, f)?;
            for r in rules.into_vec() {
                if r.local() == "let" {
                    binding(r, &ns, &mut pattern.bindings, f)?;
                    continue;
                }
                if r.local() != "rule" {
                    return Err(BAD);
                }
                if r.attr("abstract") == Some("true") {
                    continue;
                }
                let mut rule = Rule {
                    context: Program::compile(required(r, "context")?, &ns, true, f)?,
                    bindings: List::new(),
                    tests: List::new(),
                };
                let mut content = List::new();
                expand(files, r, &mut content, f)?;
                for t in content.into_vec() {
                    if t.local() == "let" {
                        binding(t, &ns, &mut rule.bindings, f)?;
                        continue;
                    }
                    if !matches!(t.local(), "assert" | "report") {
                        return Err(BAD);
                    }
                    rule.tests.push(
                        Test {
                            id: required(t, "id")?,
                            message: t.text().trim(),
                            report: t.local() == "report",
                            severity: level(
                                t.attr("flag").or_else(|| t.attr("role")).unwrap_or("error"),
                            )?,
                            condition: Program::compile(required(t, "test")?, &ns, false, f)?,
                        },
                        f,
                    )?;
                }
                pattern.rules.push(rule, f)?;
            }
            if !pattern.rules.is_empty() {
                plan.patterns.push(pattern, f)?
            }
        }
        if plan.patterns.is_empty() {
            return Err(BAD);
        }
        Ok(plan)
    }
}

fn bind<'a>(
    bindings: &Lets<'a>,
    out: &Findings<'_>,
    node: usize,
    vars: &mut Vars<'a>,
    f: &mut Fuel,
) -> Result<()> {
    for (k, p) in bindings.iter() {
        let v = p.run(out.doc, node, vars, f)?;
        vars.push((k, v), f)?;
    }
    Ok(())
}

pub fn validate(
    files: &Closure,
    phase: &str,
    d: Descriptor<'_>,
    out: &mut Findings<'_>,
    f: &mut Fuel,
) -> Result<()> {
    let plan = Plan::compile(files, phase, f)?;
    let doc = out.doc;
    let mut vars = Vars::new();
    bind(&plan.bindings, out, 0, &mut vars, f)?;
    let schema_scope = vars.len();
    for pattern in plan.patterns.iter() {
        bind(&pattern.bindings, out, 0, &mut vars, f)?;
        let pattern_scope = vars.len();
        let mut selected = List::new();
        selected.try_reserve_exact(doc.nodes.len(), f)?;
        f.step(doc.nodes.len())?;
        for _ in doc.nodes.iter() {
            selected.push(None, f)?
        }
        for rule in pattern.rules.iter() {
            let matches = rule.context.run(doc, 0, &mut vars, f)?;
            for item in matches.iter() {
                let Item::Node(i) = item else { return Err(BAD) };
                selected[*i].get_or_insert(rule);
            }
        }
        for (id, rule) in selected.iter().enumerate() {
            let Some(rule) = rule else { continue };
            bind(&rule.bindings, out, id, &mut vars, f)?;
            for t in rule.tests.iter() {
                if truth(&t.condition.run(doc, id, &mut vars, f)?)? == t.report {
                    out.emit(id, t.id, t.message, d.severity(t.id, t.severity), f)?;
                }
            }
            while vars.len() > pattern_scope {
                vars.pop();
            }
        }
        while vars.len() > schema_scope {
            vars.pop();
        }
    }
    Ok(())
}
