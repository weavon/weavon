#![forbid(unsafe_code)]
fn main() {
    if std::env::var("TARGET").as_deref() == Ok("wasm32-unknown-unknown") {
        for flag in [
            "--export-table",
            "--max-memory=268435456",
            "-zstack-size=4194304",
        ] {
            println!("cargo:rustc-link-arg-bin=weavon-web-reflow={flag}");
        }
    }
}
