//! Integration tests for `weavon merge` (data-driven batch document generation / mail merge).

#![allow(
    clippy::expect_used,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, from_slice};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "weavon-merge-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&root).expect("create test directory");
        Self(root)
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(path, bytes).expect("write test input");
    }

    fn read_string(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("read utf-8 output")
    }

    fn bytes(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).expect("read output bytes")
    }

    fn command(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .current_dir(&self.0)
            .env_remove("WEAVON_OFFLINE")
            .args(args)
            .output()
            .expect("run weavon")
    }

    fn run(&self, args: &[&str]) -> Vec<u8> {
        let output = self.command(args);
        assert!(
            output.status.success(),
            "{args:?} failed ({:?}):\nstdout: {}\nstderr: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        output.stdout
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Builds a minimal stored (uncompressed) ZIP archive for synthetic XLSX tests.
fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = u32::try_from(out.len()).expect("zip offset fits u32");
        let crc = crc32(data);
        let len = u32::try_from(data.len()).expect("entry len fits u32");
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).expect("name len fits u16");

        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len()).expect("cd offset fits u32");
    let cd_size = u32::try_from(central.len()).expect("cd size fits u32");
    let count = u16::try_from(entries.len()).expect("entry count fits u16");
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Builds a two-sheet XLSX workbook (`Overview` and `Invoices`) with inline
/// string cells so `--sheet` and `--range` can be verified precisely.
fn sample_multi_sheet_xlsx() -> Vec<u8> {
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

    let workbook = r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Overview" sheetId="1" r:id="rId1"/>
    <sheet name="Invoices" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;

    let wb_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
</Relationships>"#;

    let sheet1 = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>note</t></is></c></row>
    <row r="2"><c r="A2" t="inlineStr"><is><t>ignore</t></is></c></row>
  </sheetData>
</worksheet>"#;

    // Sheet 2 ("Invoices") has a banner on row 1, headers on row 2 (B2:D2),
    // and two records on rows 3..4 (B3:D4), plus an extra row 5 outside range.
    let sheet2 = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>Banner</t></is></c></row>
    <row r="2">
      <c r="B2" t="inlineStr"><is><t>id</t></is></c>
      <c r="C2" t="inlineStr"><is><t>client</t></is></c>
      <c r="D2" t="inlineStr"><is><t>amount</t></is></c>
    </row>
    <row r="3">
      <c r="B3" t="inlineStr"><is><t>X-100</t></is></c>
      <c r="C3" t="inlineStr"><is><t>Northwind</t></is></c>
      <c r="D3" t="inlineStr"><is><t>$450</t></is></c>
    </row>
    <row r="4">
      <c r="B4" t="inlineStr"><is><t>X-200</t></is></c>
      <c r="C4" t="inlineStr"><is><t>Contoso</t></is></c>
      <c r="D4" t="inlineStr"><is><t>$920</t></is></c>
    </row>
    <row r="5">
      <c r="B5" t="inlineStr"><is><t>X-999</t></is></c>
      <c r="C5" t="inlineStr"><is><t>Excluded</t></is></c>
      <c r="D5" t="inlineStr"><is><t>$0</t></is></c>
    </row>
  </sheetData>
</worksheet>"#;

    build_stored_zip(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
        ("xl/worksheets/sheet2.xml", sheet2.as_bytes()),
    ])
}

#[test]
fn merge_csv_to_html_docx_and_embedded_pdf_in_parallel() {
    let w = Work::new();
    w.put(
        "letter.md",
        "# Hello {{name}}\n\n\
         {{#if vip}}\n\
         Welcome to the **VIP** tier!\n\
         {{else}}\n\
         Welcome to the standard tier.\n\
         {{/if}}\n\n\
         Account ID: {{id}} ({{date}})\n",
    );
    w.put(
        "customers.csv",
        "id,name,title,author,date,vip\n\
         101,Alice Smith,Statement for Alice,Acme Billing,2026-12-05,true\n\
         102,Bob Jones,Statement for Bob,Acme Billing,2026-12-05,false\n",
    );

    // HTML output in parallel with JSON summary and auto `{{slug}}`
    let html_json = w.run(&[
        "merge",
        "letter.md",
        "--data",
        "customers.csv",
        "--output-dir",
        "out-html",
        "--filename",
        "{{id}}-{{slug}}.html",
        "-s",
        "--jobs",
        "2",
        "--json",
    ]);
    let summary: Value = from_slice(&html_json).expect("JSON summary");
    assert_eq!(summary["rendered"], 2);
    assert_eq!(summary["failed"], 0);
    assert_eq!(summary["dry_run"], false);
    assert_eq!(
        summary["files"][0]["relative"],
        "101-statement-for-alice.html"
    );
    assert_eq!(
        summary["files"][1]["relative"],
        "102-statement-for-bob.html"
    );

    let alice_html = w.read_string("out-html/101-statement-for-alice.html");
    assert!(
        alice_html.contains("<title>Statement for Alice</title>"),
        "{alice_html}"
    );
    assert!(alice_html.contains("Hello Alice Smith"), "{alice_html}");
    assert!(alice_html.contains("<strong>VIP</strong>"), "{alice_html}");
    assert!(!alice_html.contains("standard tier"), "{alice_html}");

    let bob_html = w.read_string("out-html/102-statement-for-bob.html");
    assert!(bob_html.contains("Hello Bob Jones"), "{bob_html}");
    assert!(bob_html.contains("standard tier"), "{bob_html}");
    assert!(!bob_html.contains("VIP"), "{bob_html}");

    // DOCX output in parallel
    w.run(&[
        "merge",
        "letter.md",
        "--data",
        "customers.csv",
        "--output-dir",
        "out-docx",
        "--filename",
        "{{id}}.docx",
        "--jobs",
        "2",
    ]);
    assert!(w.bytes("out-docx/101.docx").starts_with(b"PK\x03\x04"));
    let docx_md = String::from_utf8(w.run(&["extract", "out-docx/101.docx"])).expect("utf-8");
    assert!(docx_md.contains("Hello Alice Smith"), "{docx_md}");
    assert!(docx_md.contains("VIP"), "{docx_md}");

    // Embedded PDF output in parallel with `--sandbox`
    let pdf_json = w.run(&[
        "merge",
        "letter.md",
        "--data",
        "customers.csv",
        "--output-dir",
        "out-pdf",
        "--filename",
        "{{id}}-{{name | slug}}.pdf",
        "--jobs",
        "2",
        "--sandbox",
        "--json",
    ]);
    let pdf_summary: Value = from_slice(&pdf_json).expect("PDF summary");
    assert_eq!(pdf_summary["rendered"], 2);
    let alice_pdf = w.bytes("out-pdf/101-alice-smith.pdf");
    assert!(alice_pdf.starts_with(b"%PDF-"));
    let extracted_pdf: Value =
        from_slice(&w.run(&["extract", "out-pdf/101-alice-smith.pdf", "--format=json"]))
            .expect("extracted PDF JSON");
    let pdf_md = extracted_pdf["markdown"].as_str().unwrap_or_default();
    assert!(pdf_md.contains("Hello Alice Smith"), "{pdf_md}");
    assert!(pdf_md.contains("2026-12-05"), "{pdf_md}");
    let title_meta = extracted_pdf["metadata"]["title"].to_string();
    assert!(
        title_meta.contains("Statement") && title_meta.contains("Alice"),
        "{title_meta}"
    );
    let author_meta = extracted_pdf["metadata"]["author"].to_string();
    assert!(
        author_meta.contains("Acme") && author_meta.contains("Billing"),
        "{author_meta}"
    );
}

#[test]
fn merge_json_nested_objects_loops_conditionals_and_wrapper_defaults() {
    let w = Work::new();
    w.put(
        "invoice.md",
        "# {{company}} Invoice {{id}}\n\n\
         Customer: **{{customer.name}}** ({{customer.city}})\n\n\
         {{#if vip}}\n\
         Priority Support Enabled\n\
         {{/if}}\n\
         {{#unless paid}}\n\
         Status: **DUE**\n\
         {{else}}\n\
         Status: PAID\n\
         {{/unless}}\n\n\
         | Line | Item | Qty | Price |\n\
         |------|------|-----|-------|\n\
         {{#each items}}\n\
         | {{@index}} | {{name}} | {{qty}} | {{../currency}}{{price}} |\n\
         {{/each}}\n\n\
         Tags: {{#each tags}}{{this}}{{#unless @last}}, {{/unless}}{{/each}}\n",
    );
    w.put(
        "invoices.json",
        r#"{
  "company": "Acme Corp",
  "currency": "$",
  "rows": [
    {
      "id": "INV-01",
      "vip": true,
      "paid": false,
      "customer": { "name": "Ada Lovelace", "city": "London" },
      "items": [
        { "name": "Analytical Engine", "qty": 1, "price": "500" },
        { "name": "Punch Cards", "qty": 100, "price": "20" }
      ],
      "tags": ["enterprise", "priority"]
    },
    {
      "id": "INV-02",
      "vip": false,
      "paid": true,
      "customer": { "name": "Grace Hopper", "city": "New York" },
      "items": [
        { "name": "Compiler Manual", "qty": 3, "price": "45" }
      ],
      "tags": ["standard"]
    }
  ]
}"#,
    );

    w.run(&[
        "merge",
        "invoice.md",
        "--data",
        "invoices.json",
        "--output-dir",
        "out",
        "--filename",
        "{{id}}.html",
        "--jobs",
        "2",
    ]);

    let inv1 = w.read_string("out/INV-01.html");
    assert!(inv1.contains("Acme Corp Invoice INV-01"), "{inv1}");
    assert!(inv1.contains("Ada Lovelace"), "{inv1}");
    assert!(inv1.contains("London"), "{inv1}");
    assert!(inv1.contains("Priority Support Enabled"), "{inv1}");
    assert!(inv1.contains("<strong>DUE</strong>"), "{inv1}");
    assert!(
        inv1.contains("<table>"),
        "Markdown table should stay intact:\n{inv1}"
    );
    assert!(
        inv1.contains("Analytical Engine") && inv1.contains("$500"),
        "{inv1}"
    );
    assert!(
        inv1.contains("Punch Cards") && inv1.contains("$20"),
        "{inv1}"
    );
    assert!(inv1.contains("Tags: enterprise, priority"), "{inv1}");

    let inv2 = w.read_string("out/INV-02.html");
    assert!(!inv2.contains("Priority Support Enabled"), "{inv2}");
    assert!(inv2.contains("Status: PAID"), "{inv2}");
    assert!(
        inv2.contains("Compiler Manual") && inv2.contains("$45"),
        "{inv2}"
    );
    assert!(inv2.contains("Tags: standard"), "{inv2}");
}

#[test]
fn merge_tsv_yaml_and_xlsx_with_sheet_and_range() {
    let w = Work::new();

    // TSV -> Markdown
    w.put("note.md", "# {{code}}\n\nRecipient: {{recipient}}\n");
    w.put("notes.tsv", "code\trecipient\nT1\tDana\nT2\tEli\n");
    w.run(&[
        "merge",
        "note.md",
        "--data",
        "notes.tsv",
        "--output-dir",
        "out-tsv",
        "--to",
        "markdown",
    ]);
    assert!(
        w.read_string("out-tsv/row-0.md")
            .contains("Recipient: Dana")
    );
    assert!(w.read_string("out-tsv/row-1.md").contains("Recipient: Eli"));

    // YAML sequence of mappings with nested loop and preserved lexemes
    w.put(
        "release.md",
        "# Release {{version}} ({{code}})\n\n{{#each notes}}\n- {{this}}\n{{/each}}\n",
    );
    w.put(
        "releases.yaml",
        "- code: 001\n  version: 3.10\n  notes:\n    - Fast merge\n    - Safe paths\n",
    );
    w.run(&[
        "merge",
        "release.md",
        "--data",
        "releases.yaml",
        "--output-dir",
        "out-yaml",
        "--filename",
        "{{code}}-v{{version}}.md",
    ]);
    let rel = w.read_string("out-yaml/001-v3.10.md");
    assert!(rel.contains("Release 3.10 (001)"), "{rel}");
    assert!(
        rel.contains("Fast merge") && rel.contains("Safe paths"),
        "{rel}"
    );

    // XLSX with --sheet and --range
    w.put("workbook.xlsx", sample_multi_sheet_xlsx());
    w.put(
        "bill.md",
        "# Bill {{id}}\n\nClient: {{client}} ({{amount}})\n",
    );
    let json = w.run(&[
        "merge",
        "bill.md",
        "--data",
        "workbook.xlsx",
        "--sheet",
        "Invoices",
        "--range",
        "B2:D4",
        "--output-dir",
        "out-xlsx",
        "--filename",
        "{{id}}.html",
        "--json",
    ]);
    let summary: Value = from_slice(&json).expect("XLSX summary");
    assert_eq!(summary["rendered"], 2);
    assert!(!w.0.join("out-xlsx/X-999.html").exists());
    assert!(
        w.read_string("out-xlsx/X-100.html")
            .contains("Northwind ($450)")
    );
    assert!(
        w.read_string("out-xlsx/X-200.html")
            .contains("Contoso ($920)")
    );
}

#[test]
fn merge_rejects_path_traversal_collisions_and_bad_inputs() {
    let w = Work::new();
    w.put("tpl.md", "# Hi {{id}}\n");
    w.put("good.csv", "id,name\n1,Alice\n2,Bob\n");

    // 1. Direct traversal in --filename
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "good.csv",
        "--output-dir",
        "out-dir",
        "--filename",
        "../escape.pdf",
    ]);
    assert!(!out.status.success());
    assert!(!w.0.join("escape.pdf").exists());
    assert!(!w.0.join("out-dir").exists());

    // 2. Malicious row value attempting traversal
    w.put("evil.csv", "id,name\n../../etc/evil,Mallory\n");
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "evil.csv",
        "--output-dir",
        "out-evil",
        "--filename",
        "{{id}}.pdf",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("disallowed") || stderr.contains("escapes"),
        "{stderr}"
    );
    assert!(!w.0.join("out-evil").exists());

    // 3. Absolute path in row value
    w.put("abs.csv", "id\n/etc/passwd\n");
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "abs.csv",
        "--output-dir",
        "out-abs",
        "--filename",
        "{{id}}.html",
    ]);
    assert!(!out.status.success());

    // 4. Duplicate output filename collision
    w.put("dup.csv", "id,name\nSAME,Alice\nSAME,Bob\n");
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "dup.csv",
        "--output-dir",
        "out-dup",
        "--filename",
        "{{id}}.html",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("duplicate output filename"), "{stderr}");
    assert!(!w.0.join("out-dup").exists());

    // 5. Symlink escape inside --output-dir
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = Work::new();
        fs::create_dir_all(w.0.join("out-sym")).expect("create out-sym");
        symlink(&outside.0, w.0.join("out-sym/sub")).expect("create symlink");
        let out = w.command(&[
            "merge",
            "tpl.md",
            "--data",
            "good.csv",
            "--output-dir",
            "out-sym",
            "--filename",
            "sub/{{id}}.html",
        ]);
        assert!(!out.status.success());
        assert!(!outside.0.join("1.html").exists());
    }

    // 6. Dry-run validates and emits plan without creating directory or files
    let dry = w.run(&[
        "merge",
        "tpl.md",
        "--data",
        "good.csv",
        "--output-dir",
        "out-dry",
        "--filename",
        "{{id}}.html",
        "--dry-run",
        "--json",
    ]);
    let dry_json: Value = from_slice(&dry).expect("dry-run json");
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["rendered"], 2);
    assert!(!w.0.join("out-dry").exists());

    // 7. Empty and malformed data diagnostics
    w.put("empty.csv", "");
    assert!(
        !w.command(&[
            "merge",
            "tpl.md",
            "--data",
            "empty.csv",
            "--output-dir",
            "o"
        ])
        .status
        .success()
    );
    w.put("header_only.csv", "id,name\n");
    assert!(
        !w.command(&[
            "merge",
            "tpl.md",
            "--data",
            "header_only.csv",
            "--output-dir",
            "o"
        ])
        .status
        .success()
    );
    w.put("bad.json", "{invalid");
    assert!(
        !w.command(&["merge", "tpl.md", "--data", "bad.json", "--output-dir", "o"])
            .status
            .success()
    );

    // 8. Sandbox blocks external PDF engines
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "good.csv",
        "--output-dir",
        "out-sbx",
        "--filename",
        "{{id}}.pdf",
        "--pdf-engine",
        "xelatex",
        "--sandbox",
    ]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("sandbox"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn merge_custom_pandoc_template_receives_row_variables() {
    let w = Work::new();
    w.put("body.md", "Hello {{name}}.\n");
    w.put("rows.csv", "id,name,department\n1,Clara,Engineering\n");
    w.put(
        "layout.html",
        "<!DOCTYPE html><html><body data-dept=\"$department$\">$body$</body></html>\n",
    );
    w.run(&[
        "merge",
        "body.md",
        "--data",
        "rows.csv",
        "--output-dir",
        "out-tpl",
        "--filename",
        "{{id}}.html",
        "--template",
        "layout.html",
    ]);
    let html = w.read_string("out-tpl/1.html");
    let flat = html.replace('\n', " ");
    assert!(flat.contains("data-dept=\"Engineering\""), "{html}");
    assert!(flat.contains("Hello Clara."), "{html}");

    // Wrapper defaults must also feed layout template variables without being cloned per row.
    w.put(
        "wrapper.json",
        r#"{"department":"Platform","rows":[{"id":"1","name":"Clara"},{"id":"2","name":"Devon","department":"Security"}]}"#,
    );
    w.run(&[
        "merge",
        "body.md",
        "--data",
        "wrapper.json",
        "--output-dir",
        "out-tpl-wrap",
        "--filename",
        "{{id}}.html",
        "--template",
        "layout.html",
    ]);
    let w1 = w.read_string("out-tpl-wrap/1.html").replace('\n', " ");
    assert!(w1.contains("data-dept=\"Platform\""), "{w1}");
    let w2 = w.read_string("out-tpl-wrap/2.html").replace('\n', " ");
    assert!(w2.contains("data-dept=\"Security\""), "{w2}");
}

#[test]
fn compat_mode_treats_merge_as_input_filename() {
    let w = Work::new();
    w.put("merge", "# Plain input file named merge\n");

    let output = w.run(&["--compat=pandoc-3.14", "merge"]);
    let html = String::from_utf8(output).expect("utf-8 html");
    assert!(html.contains("Plain input file named merge"), "{html}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let pandoc_link = w.0.join("pandoc");
        symlink(WEAVON, &pandoc_link).expect("symlink pandoc -> weavon");
        let out = Command::new(&pandoc_link)
            .current_dir(&w.0)
            .arg("merge")
            .output()
            .expect("run pandoc symlink");
        assert!(
            out.status.success(),
            "pandoc merge failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout).expect("utf-8");
        assert!(text.contains("Plain input file named merge"), "{text}");
    }
}

#[test]
fn merge_rejects_unicode_case_collisions_file_dir_conflicts_and_protects_template_and_css() {
    let w = Work::new();
    w.put("tpl.md", "# Hi {{id}}\n");

    // 1a. File-vs-directory prefix conflict (`a` vs `a/b.html`, both orders).
    w.put("prefix1.csv", "path\na\na/b.html\n");
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "prefix1.csv",
        "--output-dir",
        "out-prefix1",
        "--filename",
        "{{path}}",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("conflicts with"), "{stderr}");
    assert!(!w.0.join("out-prefix1").exists());

    w.put("prefix2.csv", "path\na/b.html\na\n");
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "prefix2.csv",
        "--output-dir",
        "out-prefix2",
        "--filename",
        "{{path}}",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("conflicts with"), "{stderr}");
    assert!(!w.0.join("out-prefix2").exists());

    // 1b. Unicode case-folding collision (`É.html` vs `é.html`) on case-insensitive OSes.
    #[cfg(any(target_os = "macos", windows))]
    {
        w.put("unicode_ci.csv", "name\nÉ\né\n");
        let out = w.command(&[
            "merge",
            "tpl.md",
            "--data",
            "unicode_ci.csv",
            "--output-dir",
            "out-uci",
            "--filename",
            "{{name}}.html",
        ]);
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("case-insensitive"), "{stderr}");
        assert!(!w.0.join("out-uci").exists());
    }

    // 2. Protect `--template` and `--css` from being overwritten by a row.
    w.put(
        "out-protect/layout.html",
        "<!DOCTYPE html><html><body>$body$</body></html>\n",
    );
    w.put("out-protect/site.css", "body { color: navy; }\n");
    w.put("hit_tpl.csv", "id\nlayout.html\n");
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "hit_tpl.csv",
        "--output-dir",
        "out-protect",
        "--filename",
        "{{id}}",
        "--template",
        "out-protect/layout.html",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("overwrite an input file"), "{stderr}");
    assert_eq!(
        w.read_string("out-protect/layout.html"),
        "<!DOCTYPE html><html><body>$body$</body></html>\n"
    );

    w.put("hit_css.csv", "id\nsite.css\n");
    let out = w.command(&[
        "merge",
        "tpl.md",
        "--data",
        "hit_css.csv",
        "--output-dir",
        "out-protect",
        "--filename",
        "{{id}}",
        "--css",
        "out-protect/site.css",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("overwrite an input file"), "{stderr}");
    assert_eq!(
        w.read_string("out-protect/site.css"),
        "body { color: navy; }\n"
    );
}

#[test]
fn merge_filters_in_conditionals_csv_col_collision_step_budget_xlsx_booleans_and_sandbox_iframe() {
    let w = Work::new();

    // 6. Filters applied in `#if` and `#unless` conditions.
    w.put(
        "cond.md",
        "{{#if note | trim}}HAS_NOTE:{{note | trim}}{{else}}NO_NOTE{{/if}} \
         {{#unless note | trim}}EMPTY_MARKER{{/unless}}\n",
    );
    w.put("cond.csv", "id,note\n1,\"   \"\n2,\"  Hello  \"\n");
    w.run(&[
        "merge",
        "cond.md",
        "--data",
        "cond.csv",
        "--output-dir",
        "out-cond",
        "--filename",
        "{{id}}.html",
    ]);
    let c1 = w.read_string("out-cond/1.html");
    assert!(
        c1.contains("NO_NOTE") && c1.contains("EMPTY_MARKER"),
        "{c1}"
    );
    assert!(!c1.contains("HAS_NOTE"), "{c1}");
    let c2 = w.read_string("out-cond/2.html");
    assert!(
        c2.contains("HAS_NOTE:Hello") && !c2.contains("EMPTY_MARKER"),
        "{c2}"
    );

    // 7. CSV extra unnamed column must not overwrite explicit `col_3` header.
    w.put("cols.md", "orig={{col_3}} extra={{col_4}}\n");
    w.put("cols.csv", "col_3,name\nPRESERVED,Alice,EXTRA_VAL\n");
    w.run(&[
        "merge",
        "cols.md",
        "--data",
        "cols.csv",
        "--output-dir",
        "out-cols",
        "--filename",
        "row.html",
    ]);
    let cols_html = w.read_string("out-cols/row.html");
    assert!(cols_html.contains("orig=PRESERVED"), "{cols_html}");
    assert!(cols_html.contains("extra=EXTRA_VAL"), "{cols_html}");

    // 4. Nested empty `#each` loops fail fast on render step budget.
    w.put(
        "bomb.md",
        "{{#each items}}{{#each ../items}}{{#each ../../items}}{{/each}}{{/each}}{{/each}}\n",
    );
    let items_list = (0..100)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    w.put("bomb.json", format!(r#"[{{"items":[{items_list}]}}]"#));
    let out = w.command(&[
        "merge",
        "bomb.md",
        "--data",
        "bomb.json",
        "--output-dir",
        "out-bomb",
        "--dry-run",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("step budget"), "{stderr}");

    // 5. XLSX native boolean cells (`t="b"`) evaluate cleanly in `{{#if}}` (FALSE is falsy, not 0.0).
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let workbook = r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Flags" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#;
    let wb_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#;
    let bool_sheet = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>id</t></is></c>
      <c r="B1" t="inlineStr"><is><t>active</t></is></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>yes</t></is></c>
      <c r="B2" t="b"><v>1</v></c>
    </row>
    <row r="3">
      <c r="A3" t="inlineStr"><is><t>no</t></is></c>
      <c r="B3" t="b"><v>0</v></c>
    </row>
  </sheetData>
</worksheet>"#;
    let bool_xlsx = build_stored_zip(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", bool_sheet.as_bytes()),
    ]);
    w.put("bools.xlsx", bool_xlsx);
    w.put(
        "flag.md",
        "{{#if active}}ACTIVE:{{active}}{{else}}INACTIVE:{{active}}{{/if}}\n",
    );
    w.run(&[
        "merge",
        "flag.md",
        "--data",
        "bools.xlsx",
        "--output-dir",
        "out-bools",
        "--filename",
        "{{id}}.html",
    ]);
    let yes_html = w.read_string("out-bools/yes.html");
    assert!(yes_html.contains("ACTIVE:true"), "{yes_html}");
    let no_html = w.read_string("out-bools/no.html");
    assert!(no_html.contains("INACTIVE:false"), "{no_html}");
    assert!(!no_html.contains("0.0"), "{no_html}");

    // 8. `weavon merge --sandbox` sets `is_sandboxed() == true`, blocking data-URI iframe expansion.
    w.put(
        "frame.html",
        "<p>Row {{id}}</p><iframe src=\"data:text/html,%3Cp%3ESECRET_IFRAME%3C%2Fp%3E\"></iframe>\n",
    );
    w.put("one.csv", "id\n1\n");
    w.run(&[
        "merge",
        "frame.html",
        "--from",
        "html",
        "--to",
        "markdown",
        "--data",
        "one.csv",
        "--output-dir",
        "out-frame-open",
        "--filename",
        "{{id}}.md",
    ]);
    let open_md = w.read_string("out-frame-open/1.md");
    assert!(open_md.contains("SECRET_IFRAME"), "{open_md}");

    w.run(&[
        "merge",
        "frame.html",
        "--from",
        "html",
        "--to",
        "markdown",
        "--data",
        "one.csv",
        "--output-dir",
        "out-frame-sbx",
        "--filename",
        "{{id}}.md",
        "--sandbox",
    ]);
    let sbx_md = w.read_string("out-frame-sbx/1.md");
    assert!(sbx_md.contains("Row 1"), "{sbx_md}");
    assert!(!sbx_md.contains("SECRET_IFRAME"), "{sbx_md}");
}

#[test]
fn merge_escapes_fields_keeps_raw_fields_checks_css_and_names_the_generator() {
    let w = Work::new();
    w.put(
        "evil.csv",
        "id,name,note\n1,<script>alert(1)</script>,*x* & [link](https://e.test)\n",
    );

    // 1. `{{field}}` cannot add markup in a Markdown or an HTML template.
    //    `{{{field}}}` inserts the value as it is.
    w.put("letter.md", "Hi {{name}}: {{note}}\n\nRaw: {{{note}}}\n");
    w.put("letter.html", "<p>Hi {{name}}: {{note}}</p>\n");
    for template in ["letter.md", "letter.html"] {
        let out = format!("out-{template}");
        w.run(&[
            "merge",
            template,
            "--data",
            "evil.csv",
            "--output-dir",
            &out,
            "--filename",
            "{{id}}.html",
            "-s",
        ]);
        let html = w.read_string(&format!("{out}/1.html"));
        assert!(!html.contains("<script>"), "{template}: {html}");
        assert!(
            html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "{template}: {html}"
        );
        let greeting = html
            .split("<p>Hi ")
            .nth(1)
            .and_then(|rest| rest.split("</p>").next())
            .unwrap_or_default();
        assert!(
            greeting.contains("*x* &amp;") && greeting.contains("[link](https://e.test)"),
            "{template}: {html}"
        );
        let expected_generator = format!(
            r#"<meta name="generator" content="weavon {}" />"#,
            weavon::WEAVON_VERSION
        );
        assert!(html.contains(&expected_generator), "{template}: {html}");
    }
    let markdown = w.read_string("out-letter.md/1.html");
    assert!(
        markdown.contains("Raw: <em>x</em> &amp; <a href=\"https://e.test\">link</a>"),
        "{markdown}"
    );

    // 2. A missing `--css` file is an error, and nothing is written.
    let missing = w.command(&[
        "merge",
        "letter.md",
        "--data",
        "evil.csv",
        "--output-dir",
        "out-css",
        "--css",
        "missing.css",
    ]);
    assert!(!missing.status.success());
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(
        stderr.contains("--css file 'missing.css' does not exist"),
        "{stderr}"
    );
    assert!(!w.0.join("out-css").exists());
    w.put("site.css", "body { color: navy; }\n");
    w.run(&[
        "merge",
        "letter.md",
        "--data",
        "evil.csv",
        "--output-dir",
        "out-css-ok",
        "--css",
        "site.css",
        "--css",
        "https://cdn.example.test/x.css",
        "--filename",
        "{{id}}.html",
        "-s",
    ]);
    assert!(w.read_string("out-css-ok/1.html").contains("site.css"));
}

#[test]
fn sandbox_blocks_pdf_max_image_bytes_from_dataset_rows() {
    let w = Work::new();
    w.put("doc.md", "Hello.\n");
    w.put("rows.csv", "pdf-max-image-bytes\n0\n");

    // Without --sandbox the row variable reaches the embedded PDF writer and
    // its out-of-range value is rejected.
    let out = w.command(&[
        "merge",
        "doc.md",
        "--data",
        "rows.csv",
        "--output-dir",
        "out-open",
        "--filename",
        "row.pdf",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("pdf-max-image-bytes"), "{stderr}");

    // Under --sandbox the row is untrusted data, so it cannot change a
    // resource limit and the PDF is written.
    w.run(&[
        "merge",
        "doc.md",
        "--data",
        "rows.csv",
        "--output-dir",
        "out-sandbox",
        "--filename",
        "row.pdf",
        "--sandbox",
    ]);
    assert!(w.bytes("out-sandbox/row.pdf").starts_with(b"%PDF-"));
}
