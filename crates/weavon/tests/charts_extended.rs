//! Tests of the `x_charts` types and options beyond bar, line, scatter and
//! area (LIM-032), and a byte pin of the four original types.

#![cfg(feature = "format-markdown")]
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use weavon::charts::{ChartOptions, render_chart_svg};
use weavon::shared::sha256_hex;
use weavon::Context;

fn render(spec: &str) -> Result<String, String> {
    render_chart_svg(spec, &ChartOptions::default(), &mut Context::pure())
}

/// Specs of the four original chart types. Their SVG bytes must not change.
const ORIGINAL: &[&str] = &[
    "type: bar\ntitle: Quarterly Net Income\nx_label: Quarter\ny_label: USD (M)\nlabels: [Q1, Q2, Q3, Q4]\nseries:\n  - name: \"2025\"\n    values: [12, -5, 18, 24]\n  - name: \"2026\"\n    values: [16, 4, -8, 31]\n",
    "{\"type\": \"line\", \"title\": \"Latency\", \"x_label\": \"Build\", \"y_label\": \"ms\", \"labels\": [\"v1\", \"v2\", \"v3\", \"v4\"], \"series\": [{\"name\": \"p50\", \"values\": [12.5, 11.0, 9.8, 8.4]}, {\"name\": \"p99\", \"values\": [48.2, 44.0, 39.5, 31.0]}]}",
    "type: scatter\ntitle: Height vs Weight\nx_label: Height (cm)\ny_label: Weight (kg)\nseries:\n  - name: Group A\n    points: [[160, 58], [170, 68], [180, 77]]\n  - name: Group B\n    points:\n      - { x: 165, y: 63 }\n      - { x: 175, y: 74 }\n",
    "type: area\ntitle: Active Users\nlabels: [Jan, Feb, Mar, Apr]\nseries:\n  - name: Free\n    values: [120, 180, 240, 310]\n  - name: Pro\n    values: [40, 65, 95, 140]\n",
    "type: bar\ntitle: Languages\ndata:\n  Rust: 42\n  Python: 35\n  Go: 21\n",
    "type: line\nx: month\ny: [rev, cost]\ndata:\n  - { month: Jan, rev: 100, cost: 60 }\n  - { month: Feb, rev: 130, cost: 72 }\n",
    "type: bar\ntitle: Quarterly revenue and cost\nx_label: Quarter\ny_label: USD (millions)\ndata:\n  - quarter: Q1\n    revenue: 12\n    cost: 8\n  - quarter: Q2\n    revenue: 19\n    cost: 11\n  - quarter: Q3\n    revenue: 15\n    cost: 9\n",
    "type: line\ntitle: Monthly active users\nlabels: [Jan, Feb, Mar, Apr]\nseries:\n  - name: Web\n    color: \"#2563eb\"\n    values: [120, 145, 168, 192]\n  - name: Mobile\n    color: \"#16a34a\"\n    values: [80, 110, 140, 175]\n",
    "type: bar\ntitle: \"<script>alert(1)</script> {expr}\"\nlabels: [\"A & B\", \"<img src=x>\"]\nseries:\n  - name: \"S1\"\n    color: \"#ff0000\\\" onload=\\\"alert(1)\"\n    values: [10, 20]\n",
    "type: line\nx: [1, 2, 3, 4, 5]\ny: [0.0001, 0.0003, 0.0002, 0.0005, 0.0004]\nlegend: true\ngrid: false\n",
    "type: area\nwidth: 900\nheight: 300\nseries:\n  - name: Big\n    values: [1200000000, 2500000000, 1800000000]\n  - name: Small\n    values: [-300000000, 100000000, 400000000]\n",
    "type: scatter\nx: [-5, 0, 5, 10]\ny: [3, -2, 8, 1]\nname: Solo\ncolor: red\n",
    "type: bar\ndata: [[\"a\", 1], [\"b\", 2], [\"c\", -3]]\nlegend: false\n",
    "type: line\nseries:\n  - name: Long\n    values: [1, 3, 2, 5, 4, 6, 5, 7, 6, 8, 7, 9, 8, 10, 9, 11, 10, 12, 11, 13, 12, 14, 13, 15, 14, 16, 15, 17, 16, 18, 17, 19, 18, 20, 19, 21, 20, 22, 21, 23, 22, 24, 23, 25, 24, 26, 25, 27, 26, 28, 27, 29, 28, 30, 29, 31, 30, 32, 31, 33, 32, 34, 33, 35, 34, 36]\n",
    "type: bar\nlabels: [Jan, Feb, Mar]\nseries:\n  A: [1, 2, 3]\n  B: [4, 5, 6]\n  C: [7, 8, 9]\n",
];

/// The SHA-256 of each [`ORIGINAL`] SVG, recorded before the new types.
const ORIGINAL_SHA256: &[&str] = &[
    "7a93bb788516d8dc3859e675ba8750a1403dd625bb7a02aca94150b63b78e4cf",
    "49071b5292ae94782487cd3928bacd1c0acc3a5333e6789c2ee45bad584dd6ee",
    "df45a7df8a2b8c4137086f5042435a59e4da0388648be127158ef00f9e36d947",
    "51dff7877fdc734c32d0b853470079f4a628b69d5c34950e72e2367685784748",
    "86ac2bca4632119b8165771ae825ff056b09a457fa4c1ac5e7b4198265ac83b3",
    "9d0b2983827bf1f62d22576e4cb713ec90783fa4fb7530744f82031a6923dae9",
    "953facd0165493e37c387dc28e7c3f21780e023b680e57087c69bb0668b1eb41",
    "3951c4b1e04c919d35815ffea1e12ddf92dbc90a88ecc8924fc72e8655e927ec",
    "3a8071c14584f603afb31a69dfde8d1c1047d2862901e219fef9672841bd8679",
    "9112aac2085e20c36fc6c8291d5b9a8b15679903dc0ada92db750cee6b27eda8",
    "cff44ef20ad3c709f99ed64afa579bd80bb38504bd1d96c0ad0938fc2811401b",
    "b27ac5b82aad744e323af8d32e016642a9b92078d678a4213eee5bb99817b95d",
    "61da5656f8210645e1060287921ca8612bd01ef941f6d49251580d90d790d7f8",
    "9460773ad0ecbcf39d114628500f3af8e90e3c8be9a7e4ac78d4655faba6d04d",
    "c843793b6ef36228e07736b5b319b9c28f262c04e88c2116b9e23e0f92ad19de",
];

#[test]
fn original_chart_types_keep_their_bytes() {
    let actual: Vec<String> = ORIGINAL
        .iter()
        .map(|spec| sha256_hex(render(spec).unwrap().as_bytes()))
        .collect();
    assert_eq!(actual, ORIGINAL_SHA256, "{actual:#?}");
}
