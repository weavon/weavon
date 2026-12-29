```json
{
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
          "bbox_pt": [72.0, 680.0, 198.4, 692.0],
          "clip_id": "a_in_0",
          "text": "Quarterly Revenue",
          "font_id": "Arimo-Bold",
          "font_size_pt": 12.0,
          "origin_pt": [72.0, 682.5],
          "advance_pt": 126.4,
          "outline_digest_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
          "glyph_count": 17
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
          "bbox_pt": [72.0, 680.0, 198.4, 692.0],
          "clip_id": "a_ref_0",
          "text": "Quarterly Revenue",
          "font_id": "Arimo-Bold",
          "font_size_pt": 12.0,
          "origin_pt": [72.0, 682.5],
          "advance_pt": 126.4,
          "outline_digest_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
          "glyph_count": 17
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
        {
          "kind": "same",
          "atom_kind": "clip",
          "input_atom_id": "a_in_0",
          "reference_atom_id": "a_ref_0",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        },
        {
          "kind": "same",
          "atom_kind": "glyph_run",
          "input_atom_id": "a_in_1",
          "reference_atom_id": "a_ref_1",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        },
        {
          "kind": "same",
          "atom_kind": "vector_path",
          "input_atom_id": "a_in_2",
          "reference_atom_id": "a_ref_2",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        },
        {
          "kind": "same",
          "atom_kind": "raster_image",
          "input_atom_id": "a_in_3",
          "reference_atom_id": "a_ref_3",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        }
      ],
      "exact_cover": {
        "input_assignments": [
          { "cover_kind": "explained", "atom_id": "a_in_0", "role": "clip_boundary", "owner_id": "p1/clip0" },
          { "cover_kind": "explained", "atom_id": "a_in_1", "role": "heading", "owner_id": "sec1/title" },
          { "cover_kind": "explained", "atom_id": "a_in_2", "role": "table_rule", "owner_id": "sec1/rule0" },
          { "cover_kind": "explained", "atom_id": "a_in_3", "role": "artifact", "owner_id": "fig1/bitmap0" }
        ],
        "reference_assignments": [
          { "cover_kind": "explained", "atom_id": "a_ref_0", "role": "clip_boundary", "owner_id": "p1/clip0" },
          { "cover_kind": "explained", "atom_id": "a_ref_1", "role": "heading", "owner_id": "sec1/title" },
          { "cover_kind": "explained", "atom_id": "a_ref_2", "role": "table_rule", "owner_id": "sec1/rule0" },
          { "cover_kind": "explained", "atom_id": "a_ref_3", "role": "artifact", "owner_id": "fig1/bitmap0" }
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
        "total_pixels": 8415000,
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
      { "owner_id": "p1/clip0", "role": "clip_boundary", "expected_atoms": 2 },
      { "owner_id": "sec1/title", "role": "heading", "expected_atoms": 2 },
      { "owner_id": "sec1/rule0", "role": "table_rule", "expected_atoms": 2 },
      { "owner_id": "fig1/bitmap0", "role": "artifact", "expected_atoms": 2 }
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
      "total_pixels": 8415000,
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
}
```
```json
{
  "schema": "weavon.page_diff",
  "schema_version": "1.0",
  "profile": "inverse_typeset",
  "input": {
    "digest_sha256": "3333333333333333333333333333333333333333333333333333333333333333",
    "page_count": 1,
    "source_id": "recomposed.pdf"
  },
  "reference": {
    "digest_sha256": "4444444444444444444444444444444444444444444444444444444444444444",
    "page_count": 1,
    "source_id": "word-oracle.pdf"
  },
  "tolerance_pt": 0.02,
  "coord_origin": "top-left",
  "pages": [
    {
      "page": 1,
      "page_width_pt": 612.0,
      "page_height_pt": 792.0,
      "input_atoms": [
        {
          "atom_id": "a_in_0",
          "kind": "glyph_run",
          "paint_order": 0,
          "bbox_pt": [72.0, 90.0, 140.0, 101.0],
          "text": "Section 1",
          "font_id": "Carlito-Regular",
          "font_size_pt": 11.0,
          "origin_pt": [72.0, 99.0],
          "advance_pt": 68.0,
          "outline_digest_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
          "glyph_count": 9
        },
        {
          "atom_id": "a_in_1",
          "kind": "glyph_run",
          "paint_order": 1,
          "bbox_pt": [72.03, 108.04, 212.03, 119.04],
          "text": "Wrapped paragraph line.",
          "font_id": "Carlito-Regular",
          "font_size_pt": 11.0,
          "origin_pt": [72.03, 117.04],
          "advance_pt": 140.0,
          "outline_digest_sha256": "2222222222222222222222222222222222222222222222222222222222222222",
          "glyph_count": 23
        }
      ],
      "reference_atoms": [
        {
          "atom_id": "a_ref_0",
          "kind": "glyph_run",
          "paint_order": 0,
          "bbox_pt": [72.0, 90.0, 140.0, 101.0],
          "text": "Section 1",
          "font_id": "Carlito-Regular",
          "font_size_pt": 11.0,
          "origin_pt": [72.0, 99.0],
          "advance_pt": 68.0,
          "outline_digest_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
          "glyph_count": 9
        },
        {
          "atom_id": "a_ref_1",
          "kind": "glyph_run",
          "paint_order": 1,
          "bbox_pt": [72.0, 108.0, 212.0, 119.0],
          "text": "Wrapped paragraph line.",
          "font_id": "Carlito-Regular",
          "font_size_pt": 11.0,
          "origin_pt": [72.0, 117.0],
          "advance_pt": 140.0,
          "outline_digest_sha256": "2222222222222222222222222222222222222222222222222222222222222222",
          "glyph_count": 23
        },
        {
          "atom_id": "a_ref_2",
          "kind": "glyph_run",
          "paint_order": 2,
          "bbox_pt": [213.0, 106.0, 218.0, 113.0],
          "text": "1",
          "font_id": "Carlito-Regular",
          "font_size_pt": 7.0,
          "origin_pt": [213.0, 112.0],
          "advance_pt": 5.0,
          "outline_digest_sha256": "5555555555555555555555555555555555555555555555555555555555555555",
          "glyph_count": 1
        }
      ],
      "ledger": [
        {
          "kind": "same",
          "atom_kind": "glyph_run",
          "input_atom_id": "a_in_0",
          "reference_atom_id": "a_ref_0",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        },
        {
          "kind": "moved",
          "atom_kind": "glyph_run",
          "input_atom_id": "a_in_1",
          "reference_atom_id": "a_ref_1",
          "shift_pt": [0.03, 0.04],
          "shift_norm_pt": 0.05,
          "rule": "word_layout.anchor_wrap_shift"
        },
        {
          "kind": "reference_only",
          "atom_kind": "glyph_run",
          "reference_atom_id": "a_ref_2",
          "bbox_pt": [213.0, 106.0, 218.0, 113.0],
          "rule": "word_layout.dropped_footnote_mark"
        }
      ],
      "exact_cover": {
        "input_assignments": [
          { "cover_kind": "explained", "atom_id": "a_in_0", "role": "heading", "owner_id": "doc/h1" },
          { "cover_kind": "explained", "atom_id": "a_in_1", "role": "body_text", "owner_id": "doc/p1" }
        ],
        "reference_assignments": [
          { "cover_kind": "explained", "atom_id": "a_ref_0", "role": "heading", "owner_id": "doc/h1" },
          { "cover_kind": "explained", "atom_id": "a_ref_1", "role": "body_text", "owner_id": "doc/p1" },
          { "cover_kind": "residual", "atom_id": "a_ref_2", "residual_reason": "unrecognized_mark" }
        ]
      },
      "summary": {
        "input_atom_count": 2,
        "reference_atom_count": 3,
        "same_count": 1,
        "moved_count": 1,
        "input_only_count": 0,
        "reference_only_count": 1,
        "max_shift_pt": 0.05
      }
    }
  ],
  "owner_inventory": {
    "inventory_digest_sha256": "8888888888888888888888888888888888888888888888888888888888888888",
    "inventory_source": "weavon_inverse_typeset_ir_v1",
    "owners": [
      { "owner_id": "doc/h1", "role": "heading", "expected_atoms": 2 },
      { "owner_id": "doc/p1", "role": "body_text", "expected_atoms": 2 }
    ]
  },
  "redraw_metrics": {
    "total_input_atoms": 2,
    "total_reference_atoms": 3,
    "same_atoms": 1,
    "moved_atoms": 1,
    "input_only_atoms": 0,
    "reference_only_atoms": 1,
    "max_shift_pt": 0.05,
    "matched_atom_share": 0.4
  },
  "semantic_scores": {
    "explained_input_atoms": 2,
    "residual_input_atoms": 0,
    "explained_reference_atoms": 2,
    "residual_reference_atoms": 1,
    "explained_share_input": 1.0,
    "explained_share_reference": 0.666667
  }
}
```
```json
{
  "schema": "weavon.page_diff",
  "schema_version": "1.0",
  "profile": "figure_cover",
  "input": {
    "digest_sha256": "6666666666666666666666666666666666666666666666666666666666666666",
    "page_count": 1,
    "source_id": "rebuilt-chart.pdf"
  },
  "reference": {
    "digest_sha256": "7777777777777777777777777777777777777777777777777777777777777777",
    "page_count": 1,
    "source_id": "source-chart.pdf"
  },
  "tolerance_pt": 0.05,
  "coord_origin": "bottom-left",
  "pages": [
    {
      "page": 1,
      "page_width_pt": 400.0,
      "page_height_pt": 300.0,
      "input_atoms": [
        {
          "atom_id": "a_in_0",
          "kind": "vector_path",
          "paint_order": 0,
          "bbox_pt": [40.0, 80.0, 360.0, 80.5],
          "paint_op": "stroke",
          "segment_count": 1,
          "stroke_width_pt": 0.5,
          "path_digest_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          "color_space": "DeviceGray"
        },
        {
          "atom_id": "a_in_1",
          "kind": "vector_path",
          "paint_order": 1,
          "bbox_pt": [40.0, 40.0, 360.0, 41.0],
          "paint_op": "stroke",
          "segment_count": 1,
          "stroke_width_pt": 1.0,
          "path_digest_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
          "color_space": "DeviceGray"
        },
        {
          "atom_id": "a_in_2",
          "kind": "vector_path",
          "paint_order": 2,
          "bbox_pt": [80.0, 41.0, 120.0, 180.0],
          "paint_op": "fill_nonzero",
          "segment_count": 4,
          "path_digest_sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
          "color_space": "DeviceRGB"
        },
        {
          "atom_id": "a_in_3",
          "kind": "vector_path",
          "paint_order": 3,
          "bbox_pt": [160.0, 41.0, 200.0, 210.0],
          "paint_op": "fill_nonzero",
          "segment_count": 4,
          "path_digest_sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
          "color_space": "DeviceRGB"
        }
      ],
      "reference_atoms": [
        {
          "atom_id": "a_ref_0",
          "kind": "vector_path",
          "paint_order": 0,
          "bbox_pt": [40.0, 80.0, 360.0, 80.5],
          "paint_op": "stroke",
          "segment_count": 1,
          "stroke_width_pt": 0.5,
          "path_digest_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          "color_space": "DeviceGray"
        },
        {
          "atom_id": "a_ref_1",
          "kind": "vector_path",
          "paint_order": 1,
          "bbox_pt": [40.0, 40.0, 360.0, 41.0],
          "paint_op": "stroke",
          "segment_count": 1,
          "stroke_width_pt": 1.0,
          "path_digest_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
          "color_space": "DeviceGray"
        },
        {
          "atom_id": "a_ref_2",
          "kind": "vector_path",
          "paint_order": 2,
          "bbox_pt": [80.0, 41.0, 120.0, 180.0],
          "paint_op": "fill_nonzero",
          "segment_count": 4,
          "path_digest_sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
          "color_space": "DeviceRGB"
        },
        {
          "atom_id": "a_ref_3",
          "kind": "vector_path",
          "paint_order": 3,
          "bbox_pt": [160.0, 41.0, 200.0, 210.0],
          "paint_op": "fill_nonzero",
          "segment_count": 4,
          "path_digest_sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
          "color_space": "DeviceRGB"
        }
      ],
      "ledger": [
        {
          "kind": "same",
          "atom_kind": "vector_path",
          "input_atom_id": "a_in_0",
          "reference_atom_id": "a_ref_0",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        },
        {
          "kind": "same",
          "atom_kind": "vector_path",
          "input_atom_id": "a_in_1",
          "reference_atom_id": "a_ref_1",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        },
        {
          "kind": "same",
          "atom_kind": "vector_path",
          "input_atom_id": "a_in_2",
          "reference_atom_id": "a_ref_2",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        },
        {
          "kind": "same",
          "atom_kind": "vector_path",
          "input_atom_id": "a_in_3",
          "reference_atom_id": "a_ref_3",
          "shift_pt": [0.0, 0.0],
          "shift_norm_pt": 0.0
        }
      ],
      "exact_cover": {
        "input_assignments": [
          { "cover_kind": "explained", "atom_id": "a_in_0", "role": "figure_gridline", "owner_id": "chart1/grid_y1" },
          { "cover_kind": "explained", "atom_id": "a_in_1", "role": "figure_data_series", "owner_id": "chart1/series_q1" },
          { "cover_kind": "residual", "atom_id": "a_in_2", "residual_reason": "unrecognized_mark" },
          { "cover_kind": "residual", "atom_id": "a_in_3", "residual_reason": "unowned_label" }
        ],
        "reference_assignments": [
          { "cover_kind": "explained", "atom_id": "a_ref_0", "role": "figure_gridline", "owner_id": "chart1/grid_y1" },
          { "cover_kind": "explained", "atom_id": "a_ref_1", "role": "figure_data_series", "owner_id": "chart1/series_q1" },
          { "cover_kind": "residual", "atom_id": "a_ref_2", "residual_reason": "unrecognized_mark" },
          { "cover_kind": "residual", "atom_id": "a_ref_3", "residual_reason": "unowned_label" }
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
        "max_channel_delta": 0
      }
    }
  ],
  "owner_inventory": {
    "inventory_digest_sha256": "7777777777777777777777777777777777777777777777777777777777777777",
    "inventory_source": "weavon_refigure_scene_v1",
    "owners": [
      { "owner_id": "chart1/grid_y1", "role": "figure_gridline", "expected_atoms": 2 },
      { "owner_id": "chart1/series_q1", "role": "figure_data_series", "expected_atoms": 2 },
      { "owner_id": "chart1/series_q2", "role": "figure_data_series", "expected_atoms": 4 }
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
      "max_channel_delta": 0
    }
  },
  "semantic_scores": {
    "explained_input_atoms": 2,
    "residual_input_atoms": 2,
    "explained_reference_atoms": 2,
    "residual_reference_atoms": 2,
    "explained_share_input": 0.5,
    "explained_share_reference": 0.5,
    "data_role_explained_atoms": 2,
    "data_role_total_atoms": 6
  }
}
```
