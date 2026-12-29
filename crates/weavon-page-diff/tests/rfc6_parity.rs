use weavon_base::Fuel;
use weavon_page_diff::{Error, from_json_verified, to_json};

fn fuel() -> Fuel {
    Fuel::new(32 * 1024 * 1024, 25_000_000, 64)
}

fn base_valid_json() -> String {
    r#"{
  "schema": "weavon.page_diff",
  "schema_version": "1.0",
  "profile": "visual_parity",
  "input": {
    "digest_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
    "page_count": 1,
    "source_id": "candidate.pdf",
    "icc_profile_sha256": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
  },
  "reference": {
    "digest_sha256": "2222222222222222222222222222222222222222222222222222222222222222",
    "page_count": 1,
    "source_id": "reference.pdf",
    "icc_profile_sha256": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
  },
  "tolerance_pt": 0.0,
  "coord_origin": "bottom-left",
  "pages": [
    {
      "page": 1,
      "page_width_pt": 612.0,
      "page_height_pt": 792.0,
      "input_atoms": [
        {
          "atom_id": "a_in_0",
          "kind": "clip",
          "paint_order": 0,
          "bbox_pt": [72.0, 72.0, 540.0, 720.0],
          "clip_rule": "nonzero",
          "path_digest_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        },
        {
          "atom_id": "a_in_1",
          "kind": "glyph_run",
          "paint_order": 1,
          "bbox_pt": [72.0, 680.0, 150.0, 692.0],
          "clip_id": "a_in_0",
          "text": "Heading",
          "font_id": "Arimo-Regular",
          "font_size_pt": 12.0,
          "origin_pt": [72.0, 682.0],
          "advance_pt": 78.0,
          "outline_digest_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
          "glyph_count": 7
        },
        {
          "atom_id": "a_in_2",
          "kind": "vector_path",
          "paint_order": 2,
          "bbox_pt": [72.0, 675.0, 540.0, 676.0],
          "clip_id": "a_in_0",
          "paint_op": "stroke",
          "segment_count": 1,
          "stroke_width_pt": 1.0,
          "path_digest_sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
          "color_space": "DeviceGray"
        },
        {
          "atom_id": "a_in_3",
          "kind": "raster_image",
          "paint_order": 3,
          "bbox_pt": [72.0, 420.0, 312.0, 600.0],
          "clip_id": "a_in_0",
          "pixel_width": 1000,
          "pixel_height": 750,
          "pixel_digest_sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
          "color_space": "ICCBased",
          "effective_dpi": 300.0
        }
      ],
      "reference_atoms": [
        {
          "atom_id": "a_ref_0",
          "kind": "clip",
          "paint_order": 0,
          "bbox_pt": [72.0, 72.0, 540.0, 720.0],
          "clip_rule": "nonzero",
          "path_digest_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        },
        {
          "atom_id": "a_ref_1",
          "kind": "glyph_run",
          "paint_order": 1,
          "bbox_pt": [72.0, 680.0, 150.0, 692.0],
          "clip_id": "a_ref_0",
          "text": "Heading",
          "font_id": "Arimo-Regular",
          "font_size_pt": 12.0,
          "origin_pt": [72.0, 682.0],
          "advance_pt": 78.0,
          "outline_digest_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
          "glyph_count": 7
        },
        {
          "atom_id": "a_ref_2",
          "kind": "vector_path",
          "paint_order": 2,
          "bbox_pt": [72.0, 675.0, 540.0, 676.0],
          "clip_id": "a_ref_0",
          "paint_op": "stroke",
          "segment_count": 1,
          "stroke_width_pt": 1.0,
          "path_digest_sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
          "color_space": "DeviceGray"
        },
        {
          "atom_id": "a_ref_3",
          "kind": "raster_image",
          "paint_order": 3,
          "bbox_pt": [72.0, 420.0, 312.0, 600.0],
          "clip_id": "a_ref_0",
          "pixel_width": 1000,
          "pixel_height": 750,
          "pixel_digest_sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
          "color_space": "ICCBased",
          "effective_dpi": 300.0
        }
      ],
      "ledger": [
        {"kind":"same","atom_kind":"clip","input_atom_id":"a_in_0","reference_atom_id":"a_ref_0","shift_pt":[0.0,0.0],"shift_norm_pt":0.0},
        {"kind":"same","atom_kind":"glyph_run","input_atom_id":"a_in_1","reference_atom_id":"a_ref_1","shift_pt":[0.0,0.0],"shift_norm_pt":0.0},
        {"kind":"same","atom_kind":"vector_path","input_atom_id":"a_in_2","reference_atom_id":"a_ref_2","shift_pt":[0.0,0.0],"shift_norm_pt":0.0},
        {"kind":"same","atom_kind":"raster_image","input_atom_id":"a_in_3","reference_atom_id":"a_ref_3","shift_pt":[0.0,0.0],"shift_norm_pt":0.0}
      ],
      "exact_cover": {
        "input_assignments": [
          {"cover_kind":"explained","atom_id":"a_in_0","role":"clip_boundary","owner_id":"p1/clip0"},
          {"cover_kind":"explained","atom_id":"a_in_1","role":"heading","owner_id":"sec1/h1"},
          {"cover_kind":"explained","atom_id":"a_in_2","role":"table_rule","owner_id":"sec1/r0"},
          {"cover_kind":"explained","atom_id":"a_in_3","role":"artifact","owner_id":"fig1/img0"}
        ],
        "reference_assignments": [
          {"cover_kind":"explained","atom_id":"a_ref_0","role":"clip_boundary","owner_id":"p1/clip0"},
          {"cover_kind":"explained","atom_id":"a_ref_1","role":"heading","owner_id":"sec1/h1"},
          {"cover_kind":"explained","atom_id":"a_ref_2","role":"table_rule","owner_id":"sec1/r0"},
          {"cover_kind":"explained","atom_id":"a_ref_3","role":"artifact","owner_id":"fig1/img0"}
        ]
      },
      "summary": {
        "input_atom_count": 4,
        "reference_atom_count": 4,
        "same_count": 4,
        "moved_count": 0,
        "input_only_count": 0,
        "reference_only_count": 0,
        "max_shift_pt": 0.0
      },
      "raster": {
        "dpi": 300,
        "total_pixels": 400000,
        "different_pixels": 0,
        "max_channel_delta": 0,
        "max_delta_e00": 0.0,
        "plate_mismatches": 0
      }
    }
  ],
  "owner_inventory": {
    "inventory_digest_sha256": "9999999999999999999999999999999999999999999999999999999999999999",
    "inventory_source": "weavon_page_diff_scene_v1",
    "owners": [
      {"owner_id":"p1/clip0","role":"clip_boundary","expected_atoms":2},
      {"owner_id":"sec1/h1","role":"heading","expected_atoms":2},
      {"owner_id":"sec1/r0","role":"table_rule","expected_atoms":2},
      {"owner_id":"fig1/img0","role":"artifact","expected_atoms":2}
    ]
  },
  "redraw_metrics": {
    "total_input_atoms": 4,
    "total_reference_atoms": 4,
    "same_atoms": 4,
    "moved_atoms": 0,
    "input_only_atoms": 0,
    "reference_only_atoms": 0,
    "max_shift_pt": 0.0,
    "matched_atom_share": 1.0,
    "raster_summary": {
      "dpi": 300,
      "total_pixels": 400000,
      "different_pixels": 0,
      "max_channel_delta": 0,
      "max_delta_e00": 0.0,
      "plate_mismatches": 0
    }
  },
  "semantic_scores": {
    "explained_input_atoms": 4,
    "residual_input_atoms": 0,
    "explained_reference_atoms": 4,
    "residual_reference_atoms": 0,
    "explained_share_input": 1.0,
    "explained_share_reference": 1.0
  }
}"#.to_string()
}

fn replace_once(src: &str, needle: &str, replacement: &str) -> String {
    assert!(src.contains(needle), "needle not found: {needle}");
    src.replacen(needle, replacement, 1)
}

fn assert_err(label: &str, json: &str, pred: impl FnOnce(&Error) -> bool) {
    let mut f = fuel();
    let res = from_json_verified(json.as_bytes(), &mut f);
    assert!(
        res.is_err(),
        "negative control '{label}' was unexpectedly accepted"
    );
    if let Err(ref err) = res {
        assert!(
            pred(err),
            "negative control '{label}' failed with unexpected error variant: {err:?}"
        );
    }
}

#[test]
fn base_fixture_and_all_rfc6_spec_markdown_examples_parse_and_roundtrip() -> Result<(), Error> {
    let mut f = fuel();
    let doc = from_json_verified(base_valid_json().as_bytes(), &mut f)?;
    let encoded = to_json(&doc, &mut f)?;
    let reparsed = from_json_verified(encoded.as_bytes(), &mut f)?;
    assert_eq!(doc, reparsed);

    let md = include_str!("rfc6_examples.md");
    let mut block_count = 0usize;
    let mut in_json = false;
    let mut buf = String::new();
    for line in md.lines() {
        if line.trim() == "```json" {
            in_json = true;
            buf.clear();
        } else if in_json && line.trim() == "```" {
            in_json = false;
            let parsed = from_json_verified(buf.as_bytes(), &mut f)?;
            let round = to_json(&parsed, &mut f)?;
            let rep = from_json_verified(round.as_bytes(), &mut f)?;
            assert_eq!(parsed, rep);
            block_count += 1;
        } else if in_json {
            buf.push_str(line);
            buf.push('\n');
        }
    }
    assert!(
        block_count >= 3,
        "expected >= 3 RFC 6 JSON examples, got {block_count}"
    );
    Ok(())
}

#[test]
fn rejects_all_report_28_and_rfc6_negative_controls() {
    let base = base_valid_json();

    let geom_005 = {
        let split_pos = base.find("\"reference_atoms\"").unwrap_or(0);
        let (head, tail) = base.split_at(split_pos);
        let tail = replace_once(
            tail,
            "\"origin_pt\": [72.0, 682.0]",
            "\"origin_pt\": [72.05, 682.0]",
        );
        let tail = replace_once(
            &tail,
            "\"bbox_pt\": [72.0, 680.0, 150.0, 692.0]",
            "\"bbox_pt\": [72.05, 680.0, 150.05, 692.0]",
        );
        format!("{head}{tail}")
    };
    assert_err("geometry-0.05", &geom_005, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let geom_1e6 = {
        let split_pos = base.find("\"reference_atoms\"").unwrap_or(0);
        let (head, tail) = base.split_at(split_pos);
        let tail = replace_once(
            tail,
            "\"origin_pt\": [72.0, 682.0]",
            "\"origin_pt\": [72.000001, 682.0]",
        );
        let tail = replace_once(
            &tail,
            "\"bbox_pt\": [72.0, 680.0, 150.0, 692.0]",
            "\"bbox_pt\": [72.000001, 680.0, 150.000001, 692.0]",
        );
        format!("{head}{tail}")
    };
    assert_err("geometry-1e-06", &geom_1e6, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let content = {
        let split_pos = base.find("\"reference_atoms\"").unwrap_or(0);
        let (head, tail) = base.split_at(split_pos);
        let tail = replace_once(
            tail,
            "\"pixel_digest_sha256\": \"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd\"",
            "\"pixel_digest_sha256\": \"ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff\"",
        );
        format!("{head}{tail}")
    };
    assert_err("content", &content, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let threshold = {
        let s = replace_once(&base, "\"tolerance_pt\": 0.0", "\"tolerance_pt\": 0.05");
        let s = replace_once(
            &s,
            "\"origin_pt\": [72.0, 682.0]",
            "\"origin_pt\": [72.0500000000005, 682.0]",
        );
        let s = replace_once(
            &s,
            "\"bbox_pt\": [72.0, 680.0, 150.0, 692.0]",
            "\"bbox_pt\": [72.0500000000005, 680.0, 150.0500000000005, 692.0]",
        );
        let s = replace_once(
            &s,
            "{\"kind\":\"same\",\"atom_kind\":\"glyph_run\",\"input_atom_id\":\"a_in_1\",\"reference_atom_id\":\"a_ref_1\",\"shift_pt\":[0.0,0.0],\"shift_norm_pt\":0.0}",
            "{\"kind\":\"same\",\"atom_kind\":\"glyph_run\",\"input_atom_id\":\"a_in_1\",\"reference_atom_id\":\"a_ref_1\",\"shift_pt\":[0.0500000000005,0.0],\"shift_norm_pt\":0.0500000000005}",
        );
        s.replace("\"max_shift_pt\": 0.0", "\"max_shift_pt\": 0.0500000000005")
    };
    assert_err("threshold", &threshold, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let wrong_kind = replace_once(
        &base,
        "\"atom_kind\":\"vector_path\"",
        "\"atom_kind\":\"glyph_run\"",
    );
    assert_err("wrong-kind", &wrong_kind, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let omitted = base.replace("\"page_count\": 1", "\"page_count\": 2");
    assert_err("omitted", &omitted, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let phantom = {
        let split_pos = base.find("\"reference\":").unwrap_or(0);
        let (head, tail) = base.split_at(split_pos);
        let tail = replace_once(tail, "\"page_count\": 1", "\"page_count\": 2");
        let tail = replace_once(&tail, "\"page\": 1", "\"page\": 2");
        format!("{head}{tail}")
    };
    assert_err("phantom", &phantom, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let plate = replace_once(&base, "\"plate_mismatches\": 0", "\"plate_mismatches\": 1");
    assert_err("plate", &plate, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let color = replace_once(&base, "\"max_delta_e00\": 0.0", "\"max_delta_e00\": 4.0");
    assert_err("color", &color, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let data = {
        let s = replace_once(
            &base,
            "\"profile\": \"visual_parity\"",
            "\"profile\": \"figure_cover\"",
        );
        replace_once(
            &s,
            "\"explained_share_reference\": 1.0",
            "\"explained_share_reference\": 1.0, \"data_role_explained_atoms\": 8, \"data_role_total_atoms\": 8",
        )
    };
    assert_err("data", &data, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let visual = {
        let s = replace_once(
            &base,
            "\"profile\": \"visual_parity\"",
            "\"profile\": \"figure_cover\"",
        );
        let s = s
            .replace(
                "\"role\":\"clip_boundary\",\"owner_id\":\"p1/clip0\"",
                "\"role\":\"artifact\",\"owner_id\":\"copy\"",
            )
            .replace(
                "\"role\":\"heading\",\"owner_id\":\"sec1/h1\"",
                "\"role\":\"artifact\",\"owner_id\":\"copy\"",
            )
            .replace(
                "\"role\":\"table_rule\",\"owner_id\":\"sec1/r0\"",
                "\"role\":\"artifact\",\"owner_id\":\"copy\"",
            )
            .replace(
                "\"role\":\"artifact\",\"owner_id\":\"fig1/img0\"",
                "\"role\":\"artifact\",\"owner_id\":\"copy\"",
            );
        let s = replace_once(
            &s,
            "\"owners\": [\n      {\"owner_id\":\"p1/clip0\",\"role\":\"clip_boundary\",\"expected_atoms\":2},\n      {\"owner_id\":\"sec1/h1\",\"role\":\"heading\",\"expected_atoms\":2},\n      {\"owner_id\":\"sec1/r0\",\"role\":\"table_rule\",\"expected_atoms\":2},\n      {\"owner_id\":\"fig1/img0\",\"role\":\"artifact\",\"expected_atoms\":2}\n    ]",
            "\"owners\": [{\"owner_id\":\"copy\",\"role\":\"artifact\",\"expected_atoms\":8}]",
        );
        replace_once(
            &s,
            "\"explained_share_reference\": 1.0",
            "\"explained_share_reference\": 1.0, \"data_role_explained_atoms\": 0, \"data_role_total_atoms\": 0",
        )
    };
    assert_err("visual-artifact-only", &visual, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let paths_only = replace_once(
        &base,
        "\"profile\": \"visual_parity\"",
        "\"profile\": \"figure_cover\"",
    );
    assert_err("paths-only", &paths_only, |e| {
        matches!(e, Error::SchemaViolation { .. })
    });

    for tok in ["1e309", "-1e309"] {
        let bad = replace_once(&base, "612.0", tok);
        assert_err(&format!("non-finite-{tok}"), &bad, |e| {
            matches!(e, Error::InvalidNumber { .. })
        });
    }
    for tok in ["NaN", "Infinity", "-Infinity"] {
        let bad = replace_once(&base, "612.0", tok);
        assert_err(&format!("non-finite-{tok}"), &bad, |e| {
            matches!(
                e,
                Error::Json(
                    weavon_base::json::JsonError::Syntax
                        | weavon_base::json::JsonError::InvalidNumber
                )
            )
        });
    }

    let dup_key = replace_once(
        &base,
        "\"tolerance_pt\": 0.0,",
        "\"tolerance_pt\": 0.0, \"tolerance_pt\": 0.0,",
    );
    assert_err("duplicate-json-key", &dup_key, |e| {
        matches!(e, Error::Json(weavon_base::json::JsonError::DuplicateKey))
    });

    for (name, needle, repl) in [
        (
            "input.source_id-LF",
            "\"candidate.pdf\"",
            "\"candidate.pdf\\n\"",
        ),
        (
            "reference.source_id-LF",
            "\"reference.pdf\"",
            "\"reference.pdf\\n\"",
        ),
        ("font_id-LF", "\"Arimo-Regular\"", "\"Arimo-Regular\\n\""),
        (
            "inventory_source-LF",
            "\"weavon_page_diff_scene_v1\"",
            "\"weavon_page_diff_scene_v1\\n\"",
        ),
        ("atom_id-LF", "\"a_in_1\"", "\"a_in_1\\n\""),
        ("owner_id-LF", "\"sec1/h1\"", "\"sec1/h1\\n\""),
    ] {
        let bad = replace_once(&base, needle, repl);
        assert_err(name, &bad, |e| matches!(e, Error::InvalidIdentifier { .. }));
    }

    for key in [
        "verdict",
        "passed",
        "valid",
        "status",
        "combined_score",
        "overall_score",
    ] {
        let at_root = replace_once(
            &base,
            "\"schema_version\": \"1.0\",",
            &format!("\"schema_version\": \"1.0\", \"{key}\": \"pass\","),
        );
        assert_err(&format!("forbidden-root-{key}"), &at_root, |e| {
            matches!(e, Error::ForbiddenKey { .. })
        });

        let nested = replace_once(
            &base,
            "\"source_id\": \"candidate.pdf\",",
            &format!("\"source_id\": \"candidate.pdf\", \"{key}\": true,"),
        );
        assert_err(&format!("forbidden-nested-{key}"), &nested, |e| {
            matches!(e, Error::ForbiddenKey { .. })
        });
    }

    let inv_bbox = replace_once(
        &base,
        "\"bbox_pt\": [72.0, 680.0, 150.0, 692.0]",
        "\"bbox_pt\": [200.0, 680.0, 150.0, 692.0]",
    );
    assert_err("inverted-bbox", &inv_bbox, |e| {
        matches!(e, Error::InvalidGeometry { .. })
    });

    let cyclic_clip = replace_once(
        &base,
        "\"clip_rule\": \"nonzero\",",
        "\"clip_id\": \"a_in_0\", \"clip_rule\": \"nonzero\",",
    );
    assert_err("cyclic-clip", &cyclic_clip, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let forward_clip = replace_once(
        &base,
        "\"clip_rule\": \"nonzero\",",
        "\"clip_id\": \"a_in_2\", \"clip_rule\": \"nonzero\",",
    );
    assert_err("forward-clip", &forward_clip, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let missing_cover = replace_once(
        &base,
        ",\n          {\"cover_kind\":\"explained\",\"atom_id\":\"a_in_3\",\"role\":\"artifact\",\"owner_id\":\"fig1/img0\"}",
        "",
    );
    assert_err("missing-cover", &missing_cover, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let dup_cover = replace_once(
        &base,
        "{\"cover_kind\":\"explained\",\"atom_id\":\"a_in_3\",\"role\":\"artifact\",\"owner_id\":\"fig1/img0\"}",
        "{\"cover_kind\":\"explained\",\"atom_id\":\"a_in_3\",\"role\":\"artifact\",\"owner_id\":\"fig1/img0\"},{\"cover_kind\":\"explained\",\"atom_id\":\"a_in_1\",\"role\":\"heading\",\"owner_id\":\"sec1/h1\"}",
    );
    assert_err("duplicate-cover", &dup_cover, |e| {
        matches!(e, Error::SemanticViolation { .. })
    });

    let fill_with_stroke = replace_once(
        &base,
        "\"paint_op\": \"stroke\"",
        "\"paint_op\": \"fill_nonzero\"",
    );
    assert_err("fill-only-with-stroke-width", &fill_with_stroke, |e| {
        matches!(e, Error::SchemaViolation { .. })
    });

    let stroke_no_width = replace_once(&base, "\"stroke_width_pt\": 1.0,", "");
    assert_err("stroke-missing-width", &stroke_no_width, |e| {
        matches!(e, Error::SchemaViolation { .. })
    });

    let half_data = replace_once(
        &base,
        "\"explained_share_reference\": 1.0",
        "\"explained_share_reference\": 1.0, \"data_role_explained_atoms\": 0",
    );
    assert_err("data-role-dependent-required", &half_data, |e| {
        matches!(e, Error::SchemaViolation { .. })
    });
}
