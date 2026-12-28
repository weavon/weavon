use weavon_ast::Inline;
use weavon_plugin_kit::doc::{concat, push_words, words};
use weavon_plugin_kit::json::JsonValue;
use weavon_plugin_kit::work::{Kept, push};
use weavon_plugin_sdk::{Failure, Output};

use crate::Rows;
use crate::page::{
    Page, cell, code, code_cell, extend, extend_facts, join, meta, push_fact, text_cell, web_link,
};
use crate::schema::{Schemas, entries, entries_without_extensions, reference_name, shown, text};

fn contact(info: JsonValue<'_>) -> Vec<Inline> {
    let Some(contact) = info.lookup("contact") else {
        return Vec::new();
    };
    let email = text(contact, "email");
    let address = if email.is_empty() {
        String::new()
    } else {
        concat(&["mailto:", email])
    };
    let parts = [
        web_link(text(contact, "name"), text(contact, "url")),
        web_link(email, &address),
    ];
    join(parts.into_iter().filter(|part| !part.is_empty()), ", ")
}

fn licence(info: JsonValue<'_>) -> Vec<Inline> {
    info.lookup("license").map_or_else(Vec::new, |licence| {
        web_link(text(licence, "name"), text(licence, "url"))
    })
}

pub(crate) fn external_docs(value: JsonValue<'_>) -> Vec<Inline> {
    value.lookup("externalDocs").map_or_else(Vec::new, |docs| {
        web_link(text(docs, "description"), text(docs, "url"))
    })
}

pub(crate) fn start<'a>(
    root: JsonValue<'_>,
    (key, specification): (&str, &str),
    output: &'a mut Output,
) -> Result<Page<'a>, Failure> {
    let info = root.lookup("info").ok_or(Failure::Malformed)?;
    let version = info.lookup("version").map(shown).unwrap_or_default();
    let title = info.lookup("title").map(shown).unwrap_or_default();
    let mut page = Page::start(output, meta(&[("title", &title), ("version", &version)]))?;
    page.para(words(text(info, "summary")))?;
    page.describe(text(info, "description"), 0)?;
    let specification_version = root.lookup(key).map(shown).unwrap_or_default();
    let docs = [external_docs(root), external_docs(info)];
    page.facts(vec![
        ("Version", words(&version)),
        (specification, words(&specification_version)),
        ("Contact", contact(info)),
        ("Licence", licence(info)),
        (
            "Terms of service",
            web_link("", text(info, "termsOfService")),
        ),
        (
            "Documentation",
            join(docs.into_iter().filter(|d| !d.is_empty()), ", "),
        ),
    ])?;
    Ok(page)
}

pub(crate) fn authorization(security: JsonValue<'_>) -> Vec<Inline> {
    let choices = security.items().map(|requirement| {
        let schemes = requirement.entries().map(|(name, scopes)| {
            if name == "$ref" {
                return vec![code(&reference_name(&shown(scopes)))];
            }
            let mut scheme = vec![code(name)];
            let scopes = scopes.items().map(|scope| vec![code(&shown(scope))]);
            let mut scopes = scopes.peekable();
            if scopes.peek().is_some() {
                push_words(&mut scheme, " with ");
                extend(&mut scheme, join(scopes, ", "));
            }
            scheme
        });
        let schemes = join(schemes, " and ");
        if schemes.is_empty() {
            words("none")
        } else {
            schemes
        }
    });
    let mut choices = join(choices, ", or ");
    if choices.is_empty() {
        choices = words("none");
    }
    let mut line = words("Authorization");
    extend_facts(&mut line, choices);
    push_words(&mut line, ".");
    line
}

pub(crate) fn write_security_schemes<'t>(
    page: &mut Page<'_>,
    schemas: &Schemas<'t>,
    root: JsonValue<'t>,
) -> Result<(), Failure> {
    let mut rows = Rows::default();
    let components = root.lookup("components");
    for (name, scheme) in components
        .into_iter()
        .flat_map(|components| entries(components, "securitySchemes"))
    {
        let scheme = schemas.resolve(scheme);
        let mut details = Kept::new(Vec::new());
        for (key, label) in [
            ("scheme", "Scheme"),
            ("bearerFormat", "Bearer format"),
            ("in", "In"),
            ("name", "Name"),
            ("openIdConnectUrl", "OpenID Connect URL"),
        ] {
            let value = text(scheme, key);
            if !value.is_empty() {
                push_fact(&mut details, label, value);
            }
        }
        for (flow, value) in entries_without_extensions(scheme, "flows") {
            push_fact(&mut details, "Flow", flow);
            for (key, label) in [
                ("authorizationUrl", "Authorization URL"),
                ("tokenUrl", "Token URL"),
                ("refreshUrl", "Refresh URL"),
            ] {
                let address = text(value, key);
                if !address.is_empty() {
                    push_fact(&mut details, label, address);
                }
            }
            for (scope, description) in entries(value, "scopes") {
                let mut fact = words("Scope");
                fact.extend([Inline::Space, code(scope)]);
                let description = shown(description);
                if !description.is_empty() {
                    push_words(&mut fact, " (");
                    push_words(&mut fact, &description);
                    push_words(&mut fact, ")");
                }
                push_words(&mut fact, ".");
                extend_facts(&mut details, fact);
            }
        }
        let description = page.description(text(scheme, "description"), Vec::new())?;
        let row = [
            code_cell(name),
            text_cell(text(scheme, "type")),
            cell(Kept::into_inner(details)),
            description,
        ];
        push(&mut rows, row)?;
    }
    if rows.is_empty() {
        return Ok(());
    }
    page.section(1, "Authentication")?;
    page.table(["Name", "Type", "Details", "Description"], rows)
}
