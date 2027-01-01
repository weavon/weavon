use super::{Value, Work, text};

#[test]
fn a_check_with_the_audit_gives_one_json_document() {
    let work = Work::new("both");
    let lint = text(
        &work
            .run(&["lint", "--diagnostics", "json", "both.md"])
            .stdout,
    );
    let audit = text(
        &work
            .run(&["audit", "--to", "plain", "--format", "json", "both.md"])
            .stdout,
    );
    let both = work.run(&[
        "check",
        "--checks",
        "audit,lint",
        "--to",
        "plain",
        "--format",
        "json",
        "both.md",
    ]);
    let both: Value = serde_json::from_slice(&both.stdout).expect("one JSON document");
    let part = |text: &str| serde_json::from_str::<Value>(text).expect("a JSON document");
    assert_eq!(
        both,
        serde_json::json!({
            "schema": "weavon.check",
            "schema_version": "1.0",
            "findings": part(&lint),
            "audit": part(&audit),
        })
    );
    assert_eq!(both["findings"][0]["code"], "W001");
    assert_eq!(both["audit"]["summary"]["dropped"], 2);

    let injection = work.run(&[
        "check",
        "--checks",
        "audit,injection",
        "--to",
        "plain",
        "--format",
        "json",
        "injected.html",
    ]);
    let injection: Value = serde_json::from_slice(&injection.stdout).expect("one JSON document");
    assert_eq!(injection["findings"][0]["code"], "W_SHIELD_INJECTION");
    assert!(injection["audit"]["summary"].is_object(), "{injection}");

    let lint = text(&work.run(&["lint", "both.md"]).stdout);
    let audit = text(&work.run(&["audit", "--to", "plain", "both.md"]).stdout);
    let both = work.run(&[
        "check",
        "--checks",
        "lint,audit",
        "--to",
        "plain",
        "both.md",
    ]);
    assert_eq!(text(&both.stdout), format!("{lint}\n{audit}"));
}

#[test]
fn a_check_with_the_audit_gives_one_sarif_document() {
    let work = Work::new("both-sarif");
    let sarif = |args: &[&str], file: &str| -> Value {
        let out = work.run(&[args, &["--to", "plain", "--format", "sarif", file]].concat());
        serde_json::from_slice(&out.stdout).expect("one JSON document")
    };
    for (checks, file) in [("lint", "both.md"), ("injection", "injected.html")] {
        let both = sarif(&["check", "--checks", &format!("audit,{checks}")], file);
        assert_eq!(both["version"], "2.1.0");
        let runs = both["runs"].as_array().expect("the runs");
        assert_eq!(runs.len(), 2, "{both}");
        let findings = sarif(&["check", "--checks", checks], file);
        assert_eq!(runs[0], findings["runs"][0]);
        let mut audit = runs[1].clone();
        assert_eq!(
            audit
                .as_object_mut()
                .expect("a run")
                .remove("automationDetails"),
            Some(serde_json::json!({"id": "audit/"}))
        );
        assert_eq!(
            audit,
            sarif(&["check", "--checks", "audit"], file)["runs"][0]
        );
    }
}
