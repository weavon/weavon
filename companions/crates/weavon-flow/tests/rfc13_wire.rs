use weavon_base::fuel::Fuel;
use weavon_flow::{LayoutDocument, WireError};

fn wire_fuel() -> Fuel {
    Fuel::new(8 * 1024 * 1024, 5_000_000, 128)
}

const EXAMPLE_1_BOOK_INCREMENTAL: &str = r#"{
  "schema": "weavon.layout",
  "schema_version": "1.0",
  "layout_id": "lay_0123456789abcdef0123456789abcdef",
  "producer": "weavon-book 0.4.0",
  "engine_version": "0.4.0",
  "policy_id": "book.two_table_exact_v1",
  "profile": "book_incremental",
  "chooser_kind": "optimize",
  "freshness": "exact",
  "revision_id": "book-rev-42",
  "generation": 42,
  "source_digest_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
  "frame_digest_sha256": "2222222222222222222222222222222222222222222222222222222222222222",
  "timing": {
    "edit_class": "local_edit",
    "elapsed_ms": 6.4,
    "deadline_ms": 16.0
  },
  "page_count": 12,
  "pages": [
    {
      "page": 9,
      "width_sp": 40108032,
      "height_sp": 51904512,
      "line_count": 41,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 9,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 10,
        "waiting_note_lines": 2,
        "note_tail_state": "split_continued",
        "waiting_floats": { "top": 1, "bottom": 0, "page": 0, "margin": 0 },
        "verso_slack_sp": 131072
      }
    },
    {
      "page": 10,
      "width_sp": 40108032,
      "height_sp": 51904512,
      "line_count": 39,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 10,
        "waiting_note_lines": 2,
        "note_tail_state": "split_continued",
        "waiting_floats": { "top": 1, "bottom": 0, "page": 0, "margin": 0 },
        "verso_slack_sp": 131072
      },
      "boundary_out": {
        "page": 11,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    }
  ],
  "book_state": {
    "islands": [
      {
        "island_id": "isl_ch01",
        "chapter_ref": "Chapter 1",
        "forced_break_before": true,
        "page_key": {
          "kind": "class",
          "side": "recto",
          "digits": 1
        },
        "entry_boundary": {
          "page": 1,
          "waiting_note_lines": 0,
          "note_tail_state": "none",
          "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
        },
        "exit_boundary": {
          "page": 9,
          "waiting_note_lines": 0,
          "note_tail_state": "none",
          "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
        },
        "state_rows": [
          {
            "row_id": "srow_ch01_main",
            "window_min_sp": 0,
            "window_max_sp": 262144,
            "least_outside_sp": 524288,
            "best_cost": { "num": "14", "den": "1" },
            "tie_break_offsets": [42, 85, 128]
          }
        ]
      },
      {
        "island_id": "isl_ch02",
        "chapter_ref": "Chapter 2",
        "forced_break_before": true,
        "page_key": {
          "kind": "exact",
          "page": 9
        },
        "entry_boundary": {
          "page": 9,
          "waiting_note_lines": 0,
          "note_tail_state": "none",
          "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
        },
        "exit_boundary": {
          "page": 13,
          "waiting_note_lines": 0,
          "note_tail_state": "none",
          "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
        },
        "state_rows": [
          {
            "row_id": "srow_ch02_digit10",
            "cut_id": "wcut_p10",
            "window_min_sp": 65536,
            "window_max_sp": 393216,
            "least_outside_sp": 655360,
            "best_cost": { "num": "23", "den": "1" },
            "tie_break_offsets": [164, 205, 248]
          }
        ]
      }
    ],
    "width_cuts": [
      {
        "cut_id": "wcut_p10",
        "cut_page": 10,
        "digit_count_before": 1,
        "digit_count_after": 2,
        "affected_measure_sp": 327680,
        "reversible_on_undo": true
      }
    ],
    "cold_parity_digest_sha256": "3333333333333333333333333333333333333333333333333333333333333333"
  },
  "optimum_certificate_digest_sha256": "4444444444444444444444444444444444444444444444444444444444444444"
}"#;

const EXAMPLE_2_WORD_REPLAY: &str = r#"{
  "schema": "weavon.layout",
  "schema_version": "1.0",
  "layout_id": "lay_fedcba9876543210",
  "producer": "weavon-word-layout 0.4.0",
  "engine_version": "0.4.0",
  "policy_id": "word.compat_replay_365_v1",
  "profile": "word_replay",
  "chooser_kind": "replay",
  "freshness": "exact",
  "revision_id": "docx-replay-07",
  "generation": 7,
  "source_digest_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "frame_digest_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "timing": {
    "edit_class": "cold_full",
    "elapsed_ms": 11.8
  },
  "page_count": 2,
  "pages": [
    {
      "page": 1,
      "width_sp": 40108032,
      "height_sp": 51904512,
      "line_count": 46,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 1,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 2,
        "waiting_note_lines": 1,
        "note_tail_state": "deferred_overflow",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 1 }
      }
    },
    {
      "page": 2,
      "width_sp": 40108032,
      "height_sp": 51904512,
      "line_count": 22,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 2,
        "waiting_note_lines": 1,
        "note_tail_state": "deferred_overflow",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 1 }
      },
      "boundary_out": {
        "page": 3,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    }
  ],
  "word_replay_config": {
    "compat_version": "word_365",
    "compat_flags": [
      "w.use_printer_metrics",
      "w.do_not_break_wrapped_tables",
      "w.balance_single_byte_double_byte_width"
    ],
    "anchor_resolution_policy": "word_single_pass_replay",
    "font_metrics_digest_sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
    "anchored_drawing_count": 3
  }
}"#;

const EXAMPLE_3_FIT_RTL_TOO_FULL: &str = r#"{
  "schema": "weavon.layout",
  "schema_version": "1.0",
  "layout_id": "lay_1122334455667788",
  "producer": "weavon-layout-fit 0.4.0",
  "engine_version": "0.4.0",
  "policy_id": "fit.joint_wording_rtl_v1",
  "profile": "multilingual_fit",
  "chooser_kind": "optimize",
  "freshness": "exact",
  "revision_id": "ar-brief-03",
  "generation": 3,
  "source_digest_sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
  "frame_digest_sha256": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
  "timing": {
    "edit_class": "global_style",
    "elapsed_ms": 84.5,
    "deadline_ms": 250.0
  },
  "page_count": 5,
  "pages": [
    {
      "page": 1,
      "width_sp": 39011904,
      "height_sp": 55174848,
      "line_count": 44,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 1,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 2,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    }
  ],
  "fit_contract": {
    "target_page_count": 4,
    "script_direction": "rtl",
    "mirror_spreads": true,
    "cjk_kinsoku_mode": "none",
    "micro_typography_bounds": {
      "hz_scale_min_pct": 97.0,
      "hz_scale_max_pct": 103.0,
      "tracking_min_em": -0.02,
      "tracking_max_em": 0.02,
      "leading_min_pct": 94.0,
      "leading_max_pct": 106.0
    },
    "wording_candidates": [
      {
        "slot_id": "slot_exec_summary",
        "candidate_id": "cand_ar_full",
        "chosen": false,
        "width_delta_sp": 0,
        "source_authority": "caller_supplied",
        "text_digest_sha256": "1111111111111111111111111111111111111111111111111111111111111111"
      },
      {
        "slot_id": "slot_exec_summary",
        "candidate_id": "cand_ar_concise",
        "chosen": true,
        "width_delta_sp": -4587520,
        "source_authority": "caller_supplied",
        "text_digest_sha256": "2222222222222222222222222222222222222222222222222222222222222222"
      }
    ],
    "fit_outcome": {
      "kind": "too_full",
      "minimum_achievable_pages": 5,
      "required_reduction_sp": 1966080,
      "infeasibility_certificate_digest_sha256": "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
    }
  }
}"#;

const EXAMPLE_4_FIT_CJK_FEASIBLE: &str = r#"{
  "schema": "weavon.layout",
  "schema_version": "1.0",
  "layout_id": "lay_aabbccddeeff0011",
  "producer": "weavon-layout-fit 0.4.0",
  "engine_version": "0.4.0",
  "policy_id": "fit.joint_wording_cjk_v1",
  "profile": "multilingual_fit",
  "chooser_kind": "optimize",
  "freshness": "exact",
  "revision_id": "ja-spec-09",
  "generation": 9,
  "source_digest_sha256": "5555555555555555555555555555555555555555555555555555555555555555",
  "frame_digest_sha256": "6666666666666666666666666666666666666666666666666666666666666666",
  "timing": {
    "edit_class": "jump",
    "elapsed_ms": 9.2,
    "deadline_ms": 16.0
  },
  "page_count": 2,
  "pages": [
    {
      "page": 1,
      "width_sp": 39011904,
      "height_sp": 55174848,
      "line_count": 38,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 1,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 2,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    },
    {
      "page": 2,
      "width_sp": 39011904,
      "height_sp": 55174848,
      "line_count": 34,
      "overflow_boxes": 0,
      "boundary_in": {
        "page": 2,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      },
      "boundary_out": {
        "page": 3,
        "waiting_note_lines": 0,
        "note_tail_state": "none",
        "waiting_floats": { "top": 0, "bottom": 0, "page": 0, "margin": 0 }
      }
    }
  ],
  "fit_contract": {
    "target_page_count": 2,
    "script_direction": "ltr",
    "mirror_spreads": false,
    "cjk_kinsoku_mode": "strict",
    "micro_typography_bounds": {
      "hz_scale_min_pct": 98.0,
      "hz_scale_max_pct": 102.0,
      "tracking_min_em": -0.01,
      "tracking_max_em": 0.01,
      "leading_min_pct": 95.0,
      "leading_max_pct": 105.0
    },
    "wording_candidates": [
      {
        "slot_id": "slot_caption_1",
        "candidate_id": "cand_ja_base",
        "chosen": false,
        "width_delta_sp": 0,
        "source_authority": "caller_supplied"
      },
      {
        "slot_id": "slot_caption_1",
        "candidate_id": "cand_ja_short",
        "chosen": true,
        "width_delta_sp": -1966080,
        "source_authority": "caller_supplied"
      }
    ],
    "fit_outcome": {
      "kind": "feasible",
      "achieved_pages": 2,
      "overflow_boxes": 0,
      "cost_certificate_digest_sha256": "7777777777777777777777777777777777777777777777777777777777777777"
    }
  },
  "optimum_certificate_digest_sha256": "7777777777777777777777777777777777777777777777777777777777777777"
}"#;

#[test]
fn round_trip_all_four_rfc13_examples() -> Result<(), String> {
    for (idx, raw) in [
        EXAMPLE_1_BOOK_INCREMENTAL,
        EXAMPLE_2_WORD_REPLAY,
        EXAMPLE_3_FIT_RTL_TOO_FULL,
        EXAMPLE_4_FIT_CJK_FEASIBLE,
    ]
    .iter()
    .enumerate()
    {
        let mut fuel = wire_fuel();
        let doc = LayoutDocument::from_json_verified(raw, &mut fuel)
            .map_err(|e| format!("RFC 13 example {} failed verification: {e}", idx + 1))?;
        let canonical = doc
            .to_json(&mut fuel)
            .map_err(|e| format!("RFC 13 example {} failed to_json: {e}", idx + 1))?;
        let reparsed = LayoutDocument::from_json_verified(&canonical, &mut fuel)
            .map_err(|e| format!("RFC 13 example {} failed re-parse: {e}", idx + 1))?;
        assert_eq!(doc, reparsed);
        let canonical2 = reparsed
            .to_json(&mut fuel)
            .map_err(|e| format!("RFC 13 example {} failed second to_json: {e}", idx + 1))?;
        assert_eq!(canonical, canonical2);
    }
    Ok(())
}

#[test]
fn reject_planted_invalid_rfc13_documents() {
    let cases: Vec<(&str, String)> = vec![
        (
            "visible_exact_freshness",
            EXAMPLE_1_BOOK_INCREMENTAL
                .replace(r#""freshness": "exact""#, r#""freshness": "visible_exact""#),
        ),
        (
            "VisibleExact_freshness",
            EXAMPLE_1_BOOK_INCREMENTAL
                .replace(r#""freshness": "exact""#, r#""freshness": "VisibleExact""#),
        ),
        (
            "forbidden_verdict_key",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#""generation": 42,"#,
                r#""generation": 42, "verdict": "ok","#,
            ),
        ),
        (
            "forbidden_nested_parity_only_cache",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#""width_cuts": ["#,
                r#""parity_only_cache": true, "width_cuts": ["#,
            ),
        ),
        (
            "wrong_chooser_for_word_replay",
            EXAMPLE_2_WORD_REPLAY.replace(
                r#""chooser_kind": "replay""#,
                r#""chooser_kind": "optimize""#,
            ),
        ),
        (
            "wrong_chooser_for_book_incremental",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#""chooser_kind": "optimize""#,
                r#""chooser_kind": "replay""#,
            ),
        ),
        (
            "missing_digits_in_page_key_class",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(r#""digits": 1"#, r#""side": "recto""#),
        ),
        (
            "class_key_crossing_digit_border",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#""kind": "exact",
          "page": 9"#,
                r#""kind": "class",
          "side": "recto",
          "digits": 1"#,
            ),
        ),
        (
            "non_reversible_width_cut",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#""reversible_on_undo": true"#,
                r#""reversible_on_undo": false"#,
            ),
        ),
        (
            "tampered_local_deadline",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(r#""deadline_ms": 16.0"#, r#""deadline_ms": 20.0"#),
        ),
        (
            "tampered_global_deadline",
            EXAMPLE_3_FIT_RTL_TOO_FULL.replace(r#""deadline_ms": 250.0"#, r#""deadline_ms": 16.0"#),
        ),
        (
            "trailing_newline_layout_id",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#""layout_id": "lay_0123456789abcdef0123456789abcdef""#,
                r#""layout_id": "lay_0123456789abcdef0123456789abcdef\n""#,
            ),
        ),
        (
            "trailing_newline_producer",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#""producer": "weavon-book 0.4.0""#,
                r#""producer": "weavon-book 0.4.0\n""#,
            ),
        ),
        (
            "non_finite_1e309",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(r#""elapsed_ms": 6.4"#, r#""elapsed_ms": 1e309"#),
        ),
        (
            "unreduced_rational_best_cost",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#"{ "num": "14", "den": "1" }"#,
                r#"{ "num": "28", "den": "2" }"#,
            ),
        ),
        (
            "negative_zero_rational",
            EXAMPLE_1_BOOK_INCREMENTAL.replace(
                r#"{ "num": "14", "den": "1" }"#,
                r#"{ "num": "-0", "den": "1" }"#,
            ),
        ),
        (
            "rtl_without_mirror_spreads",
            EXAMPLE_3_FIT_RTL_TOO_FULL
                .replace(r#""mirror_spreads": true"#, r#""mirror_spreads": false"#),
        ),
        (
            "too_full_with_pending_freshness",
            EXAMPLE_3_FIT_RTL_TOO_FULL
                .replace(r#""freshness": "exact""#, r#""freshness": "pending""#),
        ),
        (
            "model_generated_wording_authority",
            EXAMPLE_4_FIT_CJK_FEASIBLE.replace(
                r#""source_authority": "caller_supplied""#,
                r#""source_authority": "model_generated""#,
            ),
        ),
        (
            "multiple_chosen_per_slot",
            EXAMPLE_4_FIT_CJK_FEASIBLE.replace(r#""chosen": false"#, r#""chosen": true"#),
        ),
        (
            "word_replay_forbids_optical_policy",
            EXAMPLE_2_WORD_REPLAY.replace(
                r#""anchor_resolution_policy": "word_single_pass_replay""#,
                r#""anchor_resolution_policy": "optical_fixed_point""#,
            ),
        ),
        (
            "duplicate_json_keys",
            EXAMPLE_2_WORD_REPLAY.replace(
                r#""generation": 7,"#,
                r#""generation": 7, "generation": 7,"#,
            ),
        ),
    ];

    for (name, mutated) in cases {
        let mut fuel = wire_fuel();
        let res = LayoutDocument::from_json_verified(&mutated, &mut fuel);
        assert!(
            res.is_err(),
            "planted invalid RFC 13 case {name:?} unexpectedly passed!"
        );
    }

    let mut tiny_fuel = Fuel::new(64, 100, 8);
    let err = LayoutDocument::from_json_verified(EXAMPLE_1_BOOK_INCREMENTAL, &mut tiny_fuel);
    assert!(matches!(err, Err(WireError::Budget(_))));
}
