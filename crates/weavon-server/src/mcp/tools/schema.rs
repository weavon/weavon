pub(super) fn help(name: &str) -> (&'static str, &'static str) {
    match name {
        "find" => (
            cold!(
                r#"{"type":"object","properties":{"matches":{"type":"array"},"truncated":{"type":"boolean"},"skipped":{"type":"array"},"revision":{"type":"object"},"untrusted":{"type":"boolean"}}}"#
            ),
            cold!(r#"{"query":"price","path":"."}"#),
        ),
        "inspect" => (
            cold!(
                r#"{"type":"object","properties":{"format":{"type":"string"},"blocks":{"type":"integer"},"metadata":{"type":"array"},"outline":{"type":"array"},"parts":{"type":"array"},"tree":{"type":"array"},"revision":{"type":"object"},"untrusted":{"type":"boolean"}}}"#
            ),
            cold!(r#"{"path":"a.md"}"#),
        ),
        "read" => (
            cold!(
                r#"{"type":"object","properties":{"text":{"type":"string"},"tokens":{"type":"integer"},"truncated":{"type":"boolean"},"address":{"type":"string"},"warnings":{"type":"array"},"revision":{"type":"object"},"mime_type":{"type":"string"},"untrusted":{"type":"boolean"}}}"#
            ),
            cold!(r#"{"path":"a.md","at":"h4.2"}"#),
        ),
        "edit" => (
            cold!(
                r#"{"type":"object","properties":{"old_sha256":{"type":"string"},"new_sha256":{"type":"string"},"output_path":{"type":"string"},"in_place":{"type":"boolean"},"dry_run":{"type":"boolean"},"changes":{"type":"array"},"undo_path":{"type":"string"},"status":{"type":"string"},"questions":{"type":"array"},"untrusted":{"type":"boolean"}}}"#
            ),
            cold!(r#"{"path":"a.md","ops":[{"op":"text","old":"30","new":"45"}],"dry_run":true}"#),
        ),
        "check" => (
            cold!(
                r#"{"type":"object","properties":{"findings":{"type":"array"},"audit":{"type":"object"},"signer":{"type":"string"},"mime_type":{"type":"string"},"revision":{"type":"object"},"untrusted":{"type":"boolean"}}}"#
            ),
            cold!(r#"{"path":"a.md","op":"lint"}"#),
        ),
        "convert" => (
            cold!(
                r#"{"type":"object","properties":{"text":{"type":"string"},"untrusted":{"type":"boolean"}}}"#
            ),
            cold!(r#"{"input":"Hello","to":"html"}"#),
        ),
        "diff" => (
            cold!(
                r#"{"type":"object","properties":{"text":{"type":"string"},"mime_type":{"type":"string"},"base64":{"type":"string"},"untrusted":{"type":"boolean"}}}"#
            ),
            cold!(r#"{"paths":["a.md","b.md"]}"#),
        ),
        _ => (
            cold!(
                r#"{"type":"object","properties":{"actions":{"type":"array"},"tool":{"type":"object"},"outputSchema":{"type":"object"},"example":{"type":"object"},"untrusted":{"type":"boolean"}}}"#
            ),
            cold!(r#"{"op":"edit"}"#),
        ),
    }
}
