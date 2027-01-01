use super::*;
use weavon_ast::OrderedMap;
use weavon_core::shared::sha256_hex;

#[test]
fn item1_ruby_overhangs_kana_up_to_half_ruby_size_and_not_kanji() {
    // Compare `<ruby>東京<rt>とうきょう</rt></ruby>` next to hiragana `の`
    // (must overhang so step `京->の` equals ~11.0pt) vs between kanji `大` and `都`
    // (must NOT overhang kanji, leaving extra clearance around base).
    let all_chars = "的です。は東京とうきょうの出版社しゅっぱんしゃ大都一ひとつながいルビ";
    let mut host = PureHost::default();
    host.files.insert(
        "/fonts/jp.ttf".into(),
        build_synthetic_cjk_ttf(all_chars, false),
    );
    let doc = Pandoc {
        meta: Meta(OrderedMap::from([
            ("lang".into(), MetaValue::MetaString("ja-JP".into())),
            ("fontsize".into(), MetaValue::MetaString("11pt".into())),
            (
                "CJKmainfont".into(),
                MetaValue::MetaString("/fonts/jp.ttf".into()),
            ),
        ])),
        blocks: vec![
            Block::Para(vec![
                Inline::Str("的です。".into()),
                html_inline("<ruby>"),
                Inline::Str("東京".into()),
                html_inline("<rt>"),
                Inline::Str("とうきょう".into()),
                html_inline("</rt></ruby>"),
                Inline::Str("の".into()),
                html_inline("<ruby>"),
                Inline::Str("出版社".into()),
                html_inline("<rt>"),
                Inline::Str("しゅっぱんしゃ".into()),
                html_inline("</rt></ruby>"),
                Inline::Str("では".into()),
            ]),
            Block::Para(vec![
                Inline::Str("大".into()),
                html_inline("<ruby>"),
                Inline::Str("一".into()),
                html_inline("<rt>"),
                Inline::Str("ひとつ".into()),
                html_inline("</rt></ruby>"),
                Inline::Str("都".into()),
            ]),
            Block::Para(vec![
                Inline::Str("の".into()),
                html_inline("<ruby>"),
                Inline::Str("一".into()),
                html_inline("<rt>"),
                Inline::Str("ながいルビ".into()),
                html_inline("</rt></ruby>"),
                Inline::Str("の".into()),
            ]),
        ],
    };
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    ctx.set_source_date_epoch(Some(1_700_000_000));
    let opts = EmbeddedPdfOptions {
        font_size_pt: 11.0,
        ..EmbeddedPdfOptions::default()
    };
    let pdf = write_embedded_pdf(&doc, &opts, &mut ctx).unwrap();
    let pages = inspect_pdf_pages(&pdf);
    let body_lines: Vec<&VisualLine> = pages[0]
        .0
        .iter()
        .filter(|l| l.glyphs.iter().any(|g| (g.font_size - 11.0).abs() < 0.5))
        .collect();
    assert_eq!(body_lines.len(), 3, "expected 3 body lines");

    // Paragraph 1: `京 -> の` step must equal natural 11.0pt (full 0.55pt overhang absorbed by `の`).
    let l0 = body_lines[0];
    let kyo = l0.glyphs.iter().find(|g| g.text == "京").expect("京");
    let no = l0.glyphs.iter().find(|g| g.text == "の").expect("の");
    let step_kyo_no = no.x - kyo.x;
    assert!(
        (step_kyo_no - 11.0).abs() < 0.15,
        "ruby on 東京 must overhang adjacent kana の (step={step_kyo_no:.2}pt, expected 11.00pt)"
    );

    // Paragraph 2: `大` and `都` are kanji -> NO overhang (`ruby_width=3*4.62=13.86 > 11.0`,
    // excess 1.43pt on each side so `大->一` and `一->都` are > 12.0pt).
    let l1 = body_lines[1];
    let dai = l1.glyphs.iter().find(|g| g.text == "大").expect("大");
    let ichi = l1.glyphs.iter().find(|g| g.text == "一").expect("一");
    let to = l1.glyphs.iter().find(|g| g.text == "都").expect("都");
    assert!(
        ichi.x - dai.x > 12.0 && to.x - ichi.x > 12.0,
        "ruby must NOT overhang adjacent kanji (大->一={:.2}pt, 一->都={:.2}pt)",
        ichi.x - dai.x,
        to.x - ichi.x
    );

    // Paragraph 3: long ruby `ながいルビ` (5*4.62=23.1pt on 11pt base, half_excess=6.05pt)
    // capped at `0.5 * ruby_size = 2.31pt` overhang on each adjacent kana `の`.
    let l2 = body_lines[2];
    let no_left = &l2.glyphs[0];
    let ichi2 = l2.glyphs.iter().find(|g| g.text == "一").expect("一");
    let expected_step = 11.0 + (6.05 - 2.31); // 14.74pt
    assert!(
        ((ichi2.x - no_left.x) - expected_step).abs() < 0.35,
        "ruby overhang must cap at 0.5*ruby_size (got {:.2}pt, expected ~{expected_step:.2}pt)",
        ichi2.x - no_left.x
    );
}

#[test]
fn item3_cjk_justification_spreads_slack_evenly_without_punctuation_holes() {
    let text = "是一片硬质铺地，缺少树荫、座椅和可供停留的边界，然而我们也必须看到许多城市的广场只是一片硬质铺地。";
    let mut host = PureHost::default();
    host.files
        .insert("/fonts/sc.ttf".into(), build_synthetic_cjk_ttf(text, false));
    let doc = Pandoc {
        meta: Meta(OrderedMap::from([
            ("lang".into(), MetaValue::MetaString("zh-CN".into())),
            ("fontsize".into(), MetaValue::MetaString("11pt".into())),
            ("columns".into(), MetaValue::MetaString("2".into())),
            (
                "CJKmainfont".into(),
                MetaValue::MetaString("/fonts/sc.ttf".into()),
            ),
        ])),
        blocks: vec![Block::Para(vec![Inline::Str(text.into())])],
    };
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    ctx.set_source_date_epoch(Some(1_700_000_000));
    let opts = EmbeddedPdfOptions {
        font_size_pt: 11.0,
        css: Some("body { text-align: justify; }".into()),
        ..EmbeddedPdfOptions::default()
    };
    let pdf = write_embedded_pdf(&doc, &opts, &mut ctx).unwrap();
    let pages = inspect_pdf_pages(&pdf);
    let line0 = &pages[0].0[0];
    let mut punct_extra = Vec::new();
    let mut han_extra = Vec::new();
    for pair in line0.glyphs.windows(2) {
        let step = pair[1].x - pair[0].x;
        let extra = step - 11.0;
        if matches!(pair[0].text.as_str(), "，" | "、" | "。") {
            punct_extra.push(extra);
        } else {
            han_extra.push(extra);
        }
    }
    assert!(!punct_extra.is_empty() && !han_extra.is_empty());
    let max_punct = punct_extra.iter().copied().fold(0.0f64, f64::max);
    let max_han = han_extra.iter().copied().fold(0.0f64, f64::max);
    assert!(
        (max_punct - max_han).abs() < 0.35,
        "slack must spread evenly like xeCJK instead of dumping into punctuation (punct_extra={max_punct:.2}pt vs han_extra={max_han:.2}pt)"
    );
}

// ---------------------------------------------------------------------------
// Gap 6: Four original complex real-world documents (zh-CN, zh-TW, ja-JP, ko-KR)
// ---------------------------------------------------------------------------

#[test]
fn gap6_complex_cjk_documents_zh_cn_zh_tw_ja_jp_ko_kr_real_and_synthetic() {
    // 1. Simplified Chinese business report with dense merged-column financial table
    let sc_doc = Pandoc {
        meta: Meta(OrderedMap::from([
            ("title".into(), MetaValue::MetaString("2026年度云原生文档平台经营分析报告".into())),
            ("lang".into(), MetaValue::MetaString("zh-CN".into())),
            ("fontsize".into(), MetaValue::MetaString("10pt".into())),
        ])),
        blocks: vec![
            Block::header(1, Attr::default(), vec![Inline::Str("一、季度经营综述".into())]),
            Block::Para(vec![
                Inline::Str("2026年第一季度，核心SaaS产品在亚太与欧洲市场实现稳健增长，年度经常性收入（ARR）达到".into()),
                Inline::Strong(vec![Inline::Str("4.28亿元".into())]),
                Inline::Str("，同比增长23.6%。通过将排版内核升级至Weavon0.3.0与Rust原生字体管线，PDF生成延迟由142ms降至18ms，复杂中文财务报表无需切换横向纸张即可在A4竖版版心中完整呈现。".into()),
            ]),
            Block::header(2, Attr::default(), vec![Inline::Str("1.1 分区域多维财务指标（竖版跨列表格）".into())]),
            Block::Table(Box::new(Table {
                attr: Attr::default(),
                caption: Caption::default(),
                col_specs: vec![ColSpec { align: Alignment::AlignDefault, width: ColWidth::ColWidthDefault }; 10].into(),
                head: TableHead {
                    attr: Attr::default(),
                    rows: vec![
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                mk_cell("区域", 1, 2, Alignment::AlignLeft),
                                mk_cell("2025年实绩", 3, 1, Alignment::AlignCenter),
                                mk_cell("2026年Q1实绩", 3, 1, Alignment::AlignCenter),
                                mk_cell("同比变动", 2, 1, Alignment::AlignCenter),
                                mk_cell("评级", 1, 2, Alignment::AlignCenter),
                            ],
                        },
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                mk_cell("营收", 1, 1, Alignment::AlignRight),
                                mk_cell("毛利", 1, 1, Alignment::AlignRight),
                                mk_cell("留存", 1, 1, Alignment::AlignRight),
                                mk_cell("营收", 1, 1, Alignment::AlignRight),
                                mk_cell("毛利", 1, 1, Alignment::AlignRight),
                                mk_cell("留存", 1, 1, Alignment::AlignRight),
                                mk_cell("增速", 1, 1, Alignment::AlignRight),
                                mk_cell("基点", 1, 1, Alignment::AlignRight),
                            ],
                        },
                    ],
                },
                bodies: vec![TableBody {
                    body: vec![
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                mk_cell("华东区", 1, 1, Alignment::AlignLeft),
                                mk_cell("112.4", 1, 1, Alignment::AlignRight),
                                mk_cell("64.2%", 1, 1, Alignment::AlignRight),
                                mk_cell("114%", 1, 1, Alignment::AlignRight),
                                mk_cell("138.9", 1, 1, Alignment::AlignRight),
                                mk_cell("66.1%", 1, 1, Alignment::AlignRight),
                                mk_cell("118%", 1, 1, Alignment::AlignRight),
                                mk_cell("+23.6%", 1, 1, Alignment::AlignRight),
                                mk_cell("+190", 1, 1, Alignment::AlignRight),
                                mk_cell("A+", 1, 1, Alignment::AlignCenter),
                            ],
                        },
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                mk_cell("华南区", 1, 1, Alignment::AlignLeft),
                                mk_cell("89.5", 1, 1, Alignment::AlignRight),
                                mk_cell("61.8%", 1, 1, Alignment::AlignRight),
                                mk_cell("109%", 1, 1, Alignment::AlignRight),
                                mk_cell("108.3", 1, 1, Alignment::AlignRight),
                                mk_cell("63.4%", 1, 1, Alignment::AlignRight),
                                mk_cell("112%", 1, 1, Alignment::AlignRight),
                                mk_cell("+21.0%", 1, 1, Alignment::AlignRight),
                                mk_cell("+160", 1, 1, Alignment::AlignRight),
                                mk_cell("A", 1, 1, Alignment::AlignCenter),
                            ],
                        },
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                mk_cell("附注", 2, 1, Alignment::AlignLeft),
                                mk_cell("统计口径涵盖Enterprise与Team版本订阅收入（单位：百万元），汇率按2026年3月31日中间价折算。", 8, 1, Alignment::AlignLeft),
                            ],
                        },
                    ],
                    ..TableBody::default()
                }],
                foot: TableFoot::default(),
            })),
        ],
    };

    // 2. Traditional Chinese academic paper with mixed English, citations, footnotes, math
    let tc_doc = Pandoc {
        meta: Meta(OrderedMap::from([
            ("title".into(), MetaValue::MetaString("多語系動態規劃斷行與微排版演算法研究".into())),
            ("lang".into(), MetaValue::MetaString("zh-TW".into())),
            ("fontsize".into(), MetaValue::MetaString("10pt".into())),
        ])),
        blocks: vec![
            Block::header(1, Attr::default(), vec![Inline::Str("一、緒論與研究動機".into())]),
            Block::Para(vec![
                Inline::Str("在現代學術出版流程中，繁體中文論文經常同時包含長英文術語如internationalization、microtypographic與electroencephalography，以及行內數學公式".into()),
                Inline::Math(MathType::InlineMath, "D(i, j) = (l + b)^2 + p^2".into()),
                Inline::Str("與參考文獻引用（參見Knuth與Plass於1981年之經典論文）".into()),
                Inline::Note(vec![Block::Para(vec![Inline::Str("註解一：Knuth–Plass演算法透過動態規劃最小化整段壞度平方和，避免貪心斷行造成局部疏密失衡。".into())])]),
                Inline::Str("。為兼顧中文居中標點視覺平衡與西文連字斷詞，本文提出分層彈性膠水模型。".into()),
            ]),
            Block::Para(vec![Inline::Math(
                MathType::DisplayMath,
                "\\Delta_{\\text{line}} = \\sum_{k=1}^{m} \\left(w_k + g_k(r)\\right) - W_{\\text{measure}}".into(),
            )]),
            Block::Para(vec![
                Inline::Str("實驗結果顯示，針對".into()),
                Inline::span(
                    Attr::new("", vec![], vec![("style".into(), "text-emphasis: filled dot".into())]),
                    vec![Inline::Str("關鍵指標".into())],
                ),
                Inline::Str("之行寬誤差收斂於0.1pt以內，且無任何行首禁則違規。".into()),
            ]),
        ],
    };

    // 3. Japanese punctuation-pressure, ruby, emphasis marks, and nested brackets
    let ja_doc = Pandoc {
        meta: Meta(OrderedMap::from([
            ("title".into(), MetaValue::MetaString("日本語組版における約物詰処理と禁則検証".into())),
            ("lang".into(), MetaValue::MetaString("ja-JP".into())),
            ("fontsize".into(), MetaValue::MetaString("10pt".into())),
        ])),
        blocks: vec![
            Block::header(1, Attr::default(), vec![Inline::Str("1. 連続約物・ルビ・圏点の総合試験".into())]),
            Block::Para(vec![
                Inline::Str("「日本語の組版では、（『連続する括弧類』）、読点・句点の圧縮処理が不可欠である。」と専門書は述べる。さらに——二倍ダーシや……二倍三点リーダーは行末で絶対に分割してはならず、".into()),
                html_inline("<ruby>"),
                Inline::Str("禁則処理".into()),
                html_inline("<rp>"),
                Inline::Str("（".into()),
                html_inline("</rp>"),
                html_inline("<rt>"),
                Inline::Str("きんそくしょり".into()),
                html_inline("</rt>"),
                html_inline("<rp>"),
                Inline::Str("）".into()),
                html_inline("</rp>"),
                html_inline("</ruby>"),
                Inline::Str("および".into()),
                Inline::span(
                    Attr::new("", vec![], vec![("style".into(), "text-emphasis: filled sesame".into())]),
                    vec![Inline::Str("圏点強調".into())],
                ),
                Inline::Str("はJLReq仕様に準拠する。小書き仮名「っゃゅょァィゥェォ」や踊り字「々」も各々適切に配置され、Rust2026年版エンジンとの混植間隔も0.25emに保たれる。".into()),
            ]),
            Block::Para(vec![Inline::Str(
                "（「『第一節』」）、（「『第二節』」）、「引用甲」「引用乙」の連続箇所では、半角圧縮によって生まれた余白が均等割付の第一優先伸縮幅として機能する。".into(),
            )]),
        ],
    };

    // 4. Korean technical brief (Hangul + attached particles + word-break: keep-all)
    let ko_doc = Pandoc {
        meta: Meta(OrderedMap::from([
            ("title".into(), MetaValue::MetaString("한글 조판 및 혼합 스크립트 기술 보고서".into())),
            ("lang".into(), MetaValue::MetaString("ko-KR".into())),
            ("fontsize".into(), MetaValue::MetaString("10pt".into())),
        ])),
        blocks: vec![
            Block::header(1, Attr::default(), vec![Inline::Str("1. 한글 어절 유지 및 조사 결합 규칙".into())]),
            Block::Para(vec![Inline::Str(
                "Weavon은 2026년에 공개된 고성능 문서 변환 엔진으로, PDF를 생성할 때 한글과 영문 또는 숫자 사이에 불필요한 공백을 삽입하지 않습니다. 이는 KLReq 및 CSS Text Level 4 권고안에 정확히 부합하며, 어절 사이 공백을 우선 조절하여 균일한 양쪽 정렬을 유지합니다.".into(),
            )]),
            Block::Para(vec![Inline::Str(
                "특히 「따옴표」와 （괄호） 주변의 행두·행말 금칙 규칙을 준수하여, 어색한 줄바꿈 없이 가독성 높은 기술 문서를 출력합니다.".into(),
            )]),
        ],
    };

    // 5. Ultra-wide 16-column merged portrait table (banner + four 4-column groups)
    let wide_doc = Pandoc {
        meta: Meta(OrderedMap::from([
            (
                "title".into(),
                MetaValue::MetaString("2026年度十六列竖版跨列财务明细表".into()),
            ),
            ("lang".into(), MetaValue::MetaString("zh-CN".into())),
            ("fontsize".into(), MetaValue::MetaString("10pt".into())),
        ])),
        blocks: vec![
            Block::header(
                1,
                Attr::default(),
                vec![Inline::Str("一、竖版十六列跨列分带报表验证".into())],
            ),
            Block::Para(vec![Inline::Str(
                "本节验证超过单页宽度的十六列跨列表格在竖版页面中自动按跨列分组安全分带、重复总标题并完整保留全部列数据。".into(),
            )]),
            Block::Table(Box::new(Table {
                attr: Attr::default(),
                caption: Caption::default(),
                col_specs: vec![
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault,
                    };
                    16
                ].into(),
                head: TableHead {
                    attr: Attr::default(),
                    rows: vec![
                        Row {
                            attr: Attr::default(),
                            cells: vec![mk_cell(
                                "2026财年全集团分季度分区域业绩总表（单位：百万元）",
                                16,
                                1,
                                Alignment::AlignCenter,
                            )],
                        },
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                mk_cell("第一季度（Q1）", 4, 1, Alignment::AlignCenter),
                                mk_cell("第二季度（Q2）", 4, 1, Alignment::AlignCenter),
                                mk_cell("第三季度（Q3）", 4, 1, Alignment::AlignCenter),
                                mk_cell("第四季度（Q4）", 4, 1, Alignment::AlignCenter),
                            ],
                        },
                        Row {
                            attr: Attr::default(),
                            cells: [
                                "华东", "华南", "华北", "西南", "华东", "华南", "华北", "西南",
                                "华东", "华南", "华北", "西南", "华东", "华南", "华北", "西南",
                            ]
                            .into_iter()
                            .map(|lbl| mk_cell(lbl, 1, 1, Alignment::AlignRight))
                            .collect(),
                        },
                    ],
                },
                bodies: vec![TableBody {
                    body: vec![
                        Row {
                            attr: Attr::default(),
                            cells: (1..=16)
                                .map(|i| {
                                    mk_cell(
                                        &format!("{:.1}", 100.0 + f64::from(i) * 4.5),
                                        1,
                                        1,
                                        Alignment::AlignRight,
                                    )
                                })
                                .collect(),
                        },
                        Row {
                            attr: Attr::default(),
                            cells: (1..=16)
                                .map(|i| {
                                    mk_cell(
                                        &format!("+{:.1}%", 12.0 + f64::from(i) * 0.6),
                                        1,
                                        1,
                                        Alignment::AlignRight,
                                    )
                                })
                                .collect(),
                        },
                    ],
                    ..TableBody::default()
                }],
                foot: TableFoot::default(),
            })),
        ],
    };

    // Run each document with paired real system fonts (sans+sans or serif+serif)
    // when present, otherwise synthetic TTF.
    type ComplexCase<'a> = (
        &'a str,
        &'a Pandoc,
        Option<&'a [&'a str]>,
        &'a [&'a str],
        bool,
        Option<&'a str>,
    );
    let cases: [ComplexCase<'_>; 5] = [
        (
            "zh_cn_business_report.pdf",
            &sc_doc,
            None, // Default sans Arimo paired with sans CJK Heiti
            &[
                "/System/Library/Fonts/STHeiti Medium.ttc",
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            ],
            false,
            Some("body { text-align: justify; }"),
        ),
        (
            "zh_tw_academic_paper.pdf",
            &tc_doc,
            Some(&[
                "/System/Library/Fonts/Times.ttc",
                "/System/Library/Fonts/Supplemental/Georgia.ttf",
            ]), // Serif Latin paired with serif CJK Songti TC (Regular + Bold)
            &[
                "/System/Library/Fonts/Supplemental/Songti.ttc",
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
            ],
            true,
            Some("body { text-align: justify; }"),
        ),
        (
            "ja_jp_punctuation_pressure.pdf",
            &ja_doc,
            Some(&[
                "/System/Library/Fonts/Times.ttc",
                "/System/Library/Fonts/Supplemental/Georgia.ttf",
            ]), // Serif Latin paired with serif CJK Hiragino Mincho ProN (W3 + W6)
            &[
                "/System/Library/Fonts/ヒラギノ明朝 ProN.ttc",
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
            ],
            false,
            Some("body { text-align: justify; } p { text-indent: 1em; }"),
        ),
        (
            "ko_kr_technical_brief.pdf",
            &ko_doc,
            None, // Default sans Arimo paired with sans CJK Apple SD Gothic Neo (Regular + Bold)
            &[
                "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                "/System/Library/Fonts/Supplemental/AppleGothic.ttf",
            ],
            false,
            Some("body { text-align: justify; word-break: keep-all; }"),
        ),
        (
            "portrait_wide_merged_table.pdf",
            &wide_doc,
            None, // Default sans Arimo paired with sans CJK Heiti
            &[
                "/System/Library/Fonts/STHeiti Medium.ttc",
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
            ],
            false,
            Some("body { text-align: justify; }"),
        ),
    ];

    for (filename, document, latin_candidates, font_candidates, centered_tc, css) in cases {
        let mut host = PureHost::default();
        let mut d = document.clone();
        if let Some(latin_paths) = latin_candidates
            && let Some(latin_bytes) = find_system_font(latin_paths)
        {
            host.files
                .insert("/fonts/latin_real.ttc".into(), latin_bytes);
            d.meta.0.insert(
                "mainfont".into(),
                MetaValue::MetaString("/fonts/latin_real.ttc".into()),
            );
        }
        let using_real_font = if let Some(bytes) = find_system_font(font_candidates) {
            host.files.insert("/fonts/cjk_real.ttc".into(), bytes);
            d.meta.0.insert(
                "CJKmainfont".into(),
                MetaValue::MetaString("/fonts/cjk_real.ttc".into()),
            );
            true
        } else {
            // Collect all text in doc for synthetic fallback on minimal CI hosts.
            let all_txt = format!("{document:?}");
            host.files.insert(
                "/fonts/cjk_synth.ttf".into(),
                build_synthetic_cjk_ttf(&all_txt, centered_tc),
            );
            d.meta.0.insert(
                "CJKmainfont".into(),
                MetaValue::MetaString("/fonts/cjk_synth.ttf".into()),
            );
            false
        };
        let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
        ctx.set_source_date_epoch(Some(1_700_000_000));
        let opts = EmbeddedPdfOptions {
            font_size_pt: 10.0,
            margin_pt: 72.0,
            css: css.map(str::to_owned),
            ..EmbeddedPdfOptions::default()
        };
        let pdf = write_embedded_pdf(&d, &opts, &mut ctx).unwrap();
        maybe_dump_pdf(filename, &pdf);

        // Verify valid readable PDF, zero missing-glyph warnings, zero kinsoku violations, zero margin overflow!
        let missing = ctx
            .diagnostics()
            .iter()
            .filter(|diag| diag.code == "W_PDF_GLYPH_MISSING")
            .count();
        assert_eq!(
            missing,
            0,
            "{filename} (real_font={using_real_font}) had missing glyphs: {:?}",
            ctx.diagnostics()
        );
        let parsed = read_pdf(&pdf, &ReaderOptions::default(), &mut Context::pure()).unwrap();
        assert!(!parsed.blocks.is_empty(), "{filename} extracted empty");

        let pages = inspect_pdf_pages(&pdf);
        assert!(!pages.is_empty());
        assert_no_kinsoku_violations(&pages, filename);
        for (p_idx, (lines, rects)) in pages.iter().enumerate() {
            for r in rects {
                assert!(
                    r.x >= 70.0 && r.x + r.w <= 542.0,
                    "{filename} page {} grid rect overflow: {r:?}",
                    p_idx + 1
                );
            }
            for line in lines {
                for g in &line.glyphs {
                    assert!(
                        g.x >= 60.0 && g.x + g.width_pt <= 550.0,
                        "{filename} page {} glyph {:?} out of bounds: x={:.2}, w={:.2}",
                        p_idx + 1,
                        g.text,
                        g.x,
                        g.width_pt
                    );
                }
            }
        }
        // PDF/A-2u and PDF/UA-1 compliance (skip FontNotSubset CFF check if macOS Hiragino CFF was loaded)
        let is_cff_unsubset = ctx
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_FONT_NOT_SUBSET");
        if !is_cff_unsubset {
            let a2u = check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u);
            assert!(a2u.passed, "{filename} PDF/A-2u failed: {a2u:?}");
            let ua1 = check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1);
            assert!(ua1.passed, "{filename} PDF/UA-1 failed: {ua1:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// Non-CJK Latin byte-for-byte invariance & 100,000-CJK-char bounded timing
// ---------------------------------------------------------------------------

#[test]
fn non_cjk_latin_documents_are_byte_identical_and_100k_cjk_is_bounded() {
    let make_ctx = || {
        let mut ctx = Context::new(Box::new(PureHost::default())).with_compat(CompatMode::Native);
        ctx.set_source_date_epoch(Some(1_700_000_000));
        ctx
    };

    let prose = Pandoc {
        meta: Meta::default(),
        blocks: vec![
            Block::header(1, Attr::default(), words("Typographic Baseline")),
            Block::Para(words(
                "\u{201C}Typography exists to honor content,\u{201D} wrote Robert Bringhurst in his celebrated guide to the elements of typographic style and proportion across printed pages. Optimal internationalization algorithms prevent extraordinarily loose justification rivers across narrow columns.",
            )),
            Block::Para(words(
                "In olden times when wishing still helped one, there lived a king whose daughters were all beautiful, and the youngest was so extraordinary that the sun itself wondered whenever it shone upon her face.",
            )),
        ],
    };
    let mut endnotes = Meta::default();
    endnotes
        .0
        .insert("pdf-notes".into(), MetaValue::MetaString("endnotes".into()));
    let academic = Pandoc {
        meta: endnotes,
        blocks: vec![
            Block::header(1, Attr::default(), words("Academic Methods")),
            Block::Para(vec![
                Inline::Str("Consider".into()),
                Inline::Space,
                Inline::Math(MathType::InlineMath, "E = mc^2".into()),
                Inline::Space,
                Inline::Str("and".into()),
                Inline::Space,
                Inline::Code(Box::new((Attr::default(), "cargo test".into()))),
                Inline::Note(vec![Block::Para(words(
                    "A standard footnote for verification.",
                ))]),
                Inline::Str(".".into()),
            ]),
            Block::Para(vec![Inline::Math(
                MathType::DisplayMath,
                "\\int_0^1 x^2\\,dx = \\frac{1}{3}".into(),
            )]),
            Block::BlockQuote(vec![Block::Para(words(
                "Quoted prose with em-dash\u{2014}and ellipsis\u{2026}to verify punctuation invariance.",
            ))]),
            Block::BulletList(vec![
                vec![Block::Plain(words(
                    "First item with hyphenation-ready international terminology.",
                ))],
                vec![Block::Plain(words(
                    "Second item with simple numbers 12345 and ASCII symbols (a, b).",
                ))],
            ]),
        ],
    };
    let mut two_col_meta = Meta::default();
    two_col_meta
        .0
        .insert("columns".into(), MetaValue::MetaString("2".into()));
    let two_col = Pandoc {
        meta: two_col_meta,
        blocks: vec![
            Block::header(1, Attr::default(), words("Quarterly Dispatch")),
            Block::Para(words(
                "Multi-column layout verifies that hyphenation, optical margin protrusion, horizontal glyph expansion, and line breaking remain byte-for-byte identical for Latin prose across narrow column measures.",
            )),
            Block::Para(words(
                "Repeated verification guarantees zero silent regressions in existing Latin-script documents whenever CJK typesetting capabilities expand.",
            )),
        ],
    };
    let mk_latin_cell = |s: &str| Cell {
        content: vec![Block::Plain(words(s))],
        ..Cell::default()
    };
    let with_table = Pandoc {
        meta: Meta::default(),
        blocks: vec![
            Block::header(1, Attr::default(), words("Financial Summary")),
            Block::Para(words("Quarterly performance overview in portrait layout.")),
            Block::Table(Box::new(Table {
                attr: Attr::default(),
                caption: Caption::default(),
                col_specs: vec![
                    ColSpec {
                        align: Alignment::AlignLeft,
                        width: ColWidth::ColWidthDefault,
                    },
                    ColSpec {
                        align: Alignment::AlignRight,
                        width: ColWidth::ColWidthDefault,
                    },
                    ColSpec {
                        align: Alignment::AlignRight,
                        width: ColWidth::ColWidthDefault,
                    },
                ]
                .into(),
                head: TableHead {
                    attr: Attr::default(),
                    rows: vec![Row {
                        attr: Attr::default(),
                        cells: vec![
                            mk_latin_cell("Metric"),
                            mk_latin_cell("Q1"),
                            mk_latin_cell("Q2"),
                        ],
                    }],
                },
                bodies: vec![TableBody {
                    body: vec![
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                mk_latin_cell("Revenue"),
                                mk_latin_cell("120.5"),
                                mk_latin_cell("138.2"),
                            ],
                        },
                        Row {
                            attr: Attr::default(),
                            cells: vec![
                                mk_latin_cell("Margin"),
                                mk_latin_cell("24.1%"),
                                mk_latin_cell("26.4%"),
                            ],
                        },
                    ],
                    ..TableBody::default()
                }],
                foot: TableFoot::default(),
            })),
        ],
    };

    let baseline_dir = std::env::var("WEAVON_LATIN_BASELINE_DIR").unwrap_or_default();
    let expected_hashes = [
        (
            "latin_prose",
            prose,
            "06a77becaa29ab92108ba64ae541c441a0216a773ac9da7e46561c063688ef67",
        ),
        (
            "latin_academic",
            academic,
            "95a29fb7ea4a09310b136f5420a7f5d0a95399ad687cc0486086e4cd06947da4",
        ),
        (
            "latin_two_col",
            two_col,
            "b16dec90752b4169385ba79cb368d238d35ffca521e813399697521694d03e23",
        ),
        (
            "latin_table",
            with_table,
            "c4d5d63bddbf88b46b2ec5dd1e31317a0b2bc9a8e72d1eae74b7725740837ca6",
        ),
    ];
    for (name, doc, expected_sha256) in expected_hashes {
        let pdf1 =
            write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut make_ctx()).unwrap();
        let pdf2 =
            write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut make_ctx()).unwrap();
        assert_eq!(pdf1, pdf2, "{name} must be byte-deterministic");
        let actual_sha256 = sha256_hex(&pdf1);
        assert_eq!(
            actual_sha256,
            expected_sha256,
            "{name} diverged from recorded main Latin baseline SHA-256 (len={})",
            pdf1.len()
        );
        if !baseline_dir.is_empty() {
            let base_path = Path::new(&baseline_dir).join(format!("{name}.pdf"));
            let baseline = std::fs::read(&base_path)
                .unwrap_or_else(|e| panic!("failed reading {}: {e}", base_path.display()));
            assert_eq!(
                pdf1.len(),
                baseline.len(),
                "{name} byte length changed: after={} vs baseline={}",
                pdf1.len(),
                baseline.len()
            );
            assert_eq!(
                pdf1, baseline,
                "{name} bytes changed from pre-CJK baseline!"
            );
            eprintln!("LATIN BYTE-IDENTICAL: {name} ({} bytes)", pdf1.len());
        }
    }

    // 100,000-CJK-character paragraph bounded-time check.
    let unit =
        "中文排版系统测试一段非常长的段落用于测量性能边界和线性时间保证，确保没有任何二次方退化。";
    let mut big = String::with_capacity(100_000 * 3 + 256);
    while big.chars().count() < 100_000 {
        big.push_str(unit);
    }
    let big_100k: String = big.chars().take(100_000).collect();
    assert_eq!(big_100k.chars().count(), 100_000);

    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    let mut host = PureHost::default();
    if let Some(bytes) = find_system_font(&["/System/Library/Fonts/STHeiti Medium.ttc"]) {
        host.files.insert("/fonts/heiti.ttc".into(), bytes);
        meta.0.insert(
            "CJKmainfont".into(),
            MetaValue::MetaString("/fonts/heiti.ttc".into()),
        );
    } else {
        host.files.insert(
            "/fonts/synth.ttf".into(),
            build_synthetic_cjk_ttf(unit, false),
        );
        meta.0.insert(
            "CJKmainfont".into(),
            MetaValue::MetaString("/fonts/synth.ttf".into()),
        );
    }
    let cjk_doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![Inline::Str(big_100k.into())])],
    };
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    ctx.set_source_date_epoch(Some(1_700_000_000));
    let opts = EmbeddedPdfOptions {
        max_pages: 500,
        ..EmbeddedPdfOptions::default()
    };
    let t0 = Instant::now();
    let pdf = write_embedded_pdf(&cjk_doc, &opts, &mut ctx).unwrap();
    let elapsed = t0.elapsed();
    eprintln!(
        "AFTER 100k CJK: {:.3}s ({} bytes, diags={:?})",
        elapsed.as_secs_f64(),
        pdf.len(),
        ctx.diagnostics()
            .iter()
            .map(|d| &d.code)
            .collect::<Vec<_>>()
    );
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            elapsed.as_secs_f64() < 30.0,
            "100,000-CJK-character paragraph took too long: {:.3}s",
            elapsed.as_secs_f64()
        );
    }
}

#[test]
fn item4_cjk_latin_runs_hyphenate_without_loose_han_lines_or_bare_digit_breaks() {
    let zh_tw = "重要：以下資料僅供學術研究參考，不構成任何投資建議。超長識別碼：TaiwanSemiconductorManufacturingCompanyLimitedAdvancedPackagingCoWoS2024Roadmap 不應溢出版面。";
    let zh_cn = "注意：以下配置项对性能影响很大，请务必在生产环境中谨慎调整。超长标识符示例：VeryLongIdentifierWithoutAnyBreakOpportunityThatExceedsTheLineWidthForSureXYZ1234567890 以及 https://example.com/a/very/long/path/that/does/not/contain/spaces/at/all/index.html 均不应溢出版心。";
    let corpus = format!("{zh_tw}{zh_cn}");

    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-TW".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("11pt".into()));
    meta.0.insert(
        "geometry".into(),
        MetaValue::MetaString("margin=72pt".into()),
    );
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(words(zh_tw)), Block::Para(words(zh_cn))],
    };
    let (pdf, _) =
        render_with_synth_font(&doc, &corpus, false, Some("body { text-align: justify; }"));
    let pages = inspect_pdf_pages(&pdf);
    let lines = &pages[0].0;

    // 1. No glyph overflows the 540pt right margin.
    for line in lines {
        for g in &line.glyphs {
            assert!(
                g.x + g.width_pt <= 543.0,
                "line overflowed right margin ({:.2}pt): {:?}",
                g.x + g.width_pt,
                line.text()
            );
        }
    }

    // 2. First line of zh-TW paragraph must hyphenate into `TaiwanSemiconductor...`
    //    so Han inter-character gaps stay tight (<= 1.2pt, was 3.77pt).
    let tw_line1 = lines
        .iter()
        .find(|l| l.text().contains("重要") && l.text().contains("超長識別碼"))
        .expect("zh-TW line 1");
    let tw_text = tw_line1.text();
    assert!(
        tw_text.contains("Taiwan") && tw_text.ends_with('-'),
        "expected zh-TW line 1 to hyphenate into the Latin identifier, got: {tw_text:?}"
    );
    let mut max_han_gap = 0.0f64;
    for pair in tw_line1.glyphs.windows(2) {
        let a = pair[0].text.chars().next().unwrap_or(' ');
        let b = pair[1].text.chars().next().unwrap_or(' ');
        if ('\u{4E00}'..='\u{9FFF}').contains(&a) && ('\u{4E00}'..='\u{9FFF}').contains(&b) {
            let gap = pair[1].x - (pair[0].x + pair[0].width_pt);
            max_han_gap = max_han_gap.max(gap);
        }
    }
    assert!(
        max_han_gap <= 1.2,
        "zh-TW line 1 Han gap too loose ({max_han_gap:.2}pt): {tw_text:?}"
    );

    // 3. Digit tail `1234567890` must stay unbroken on one line (never `1234567 | 890`).
    assert!(
        lines.iter().any(|l| l.text().contains("1234567890")),
        "digit sequence 1234567890 was split across lines: {:?}",
        lines.iter().map(VisualLine::text).collect::<Vec<_>>()
    );

    // 4. URL must break at `/` (UAX #14) without inserting a fake hyphen.
    let url_lines: Vec<String> = lines
        .iter()
        .map(VisualLine::text)
        .filter(|t| t.contains("https://") || t.contains("index.html"))
        .collect();
    assert!(
        !url_lines.is_empty(),
        "expected URL lines in output: {:?}",
        lines.iter().map(VisualLine::text).collect::<Vec<_>>()
    );
    for ul in &url_lines {
        if ul.contains("https://example.com/") && !ul.contains("index.html") {
            let trimmed = ul.trim_end();
            assert!(
                trimmed.ends_with('/'),
                "URL line broke without UAX #14 slash boundary: {trimmed:?}"
            );
        }
    }
}

#[test]
fn item5_korean_justification_uses_word_spaces_and_caps_syllable_spacing() {
    let ko_prose = "한국어 조판은 띄어쓰기를 기본으로 한다는 점에서 중국어나 일본어와 다르다. 한글 맞춤법 제2항은 문장의 각 단어는 띄어 씀을 원칙으로 한다고 규정하고 있다. 그러나 실제 출판 현장에서는 단어 단위 줄바꿈과 음절 단위 줄바꿈 중 어느 것을 택할지를 두고 의견이 갈린다.";
    let ko_long = "주의: 이 문서는 가로쓰기를 전제로 한다. 아주 긴 단어: Electroencephalographically_Measured_Response_Without_Breaks_2024 는 판면 밖으로 나가면 안 된다.";
    let ko_unbreakable = "주의: 이 문서는 가로쓰기를 전제로 한다. 아주 긴 단어: ";
    let ko_tail = " 는 판면 밖으로 나가면 안 된다.";
    let corpus = format!("{ko_prose}{ko_long}{ko_unbreakable}{ko_tail}");

    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ko-KR".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("11pt".into()));
    meta.0.insert(
        "geometry".into(),
        MetaValue::MetaString("margin=72pt".into()),
    );
    let mut unbreakable_para = words(ko_unbreakable);
    // An unbreakable wide inline math box forces an abnormally short Korean line
    // before it, exercising the KLReq §2.6 / xeCJK overflow fallback.
    unbreakable_para.push(Inline::Math(
        MathType::InlineMath,
        "A + B + C + D + E + F + G + H + I + J + K + L + M + N + O + P".into(),
    ));
    unbreakable_para.extend(words(ko_tail));

    let doc = Pandoc {
        meta,
        blocks: vec![
            Block::Para(words(ko_prose)),
            Block::Para(words(ko_long)),
            Block::Para(unbreakable_para),
        ],
    };
    let (pdf, _) =
        render_with_synth_font(&doc, &corpus, false, Some("body { text-align: justify; }"));
    let pages = inspect_pdf_pages(&pdf);
    let lines = &pages[0].0;

    let mut max_hangul_gap = 0.0f64;
    let mut checked_pairs = 0usize;
    for line in lines {
        for g in &line.glyphs {
            assert!(
                g.x + g.width_pt <= 543.0,
                "Korean line overflowed right margin ({:.2}pt): {:?}",
                g.x + g.width_pt,
                line.text()
            );
        }
        // Check intra-word Hangul syllable pairs (adjacent glyphs whose source
        // had no space between them, i.e., gap < 1.5pt OR in a known word).
        for pair in line.glyphs.windows(2) {
            let a = pair[0].text.chars().next().unwrap_or(' ');
            let b = pair[1].text.chars().next().unwrap_or(' ');
            if ('\u{AC00}'..='\u{D7AF}').contains(&a) && ('\u{AC00}'..='\u{D7AF}').contains(&b) {
                let mut ab = String::new();
                ab.push(a);
                ab.push(b);
                if corpus.contains(&ab) && !corpus.contains(&format!("{a} {b}")) {
                    let gap = pair[1].x - (pair[0].x + pair[0].width_pt);
                    max_hangul_gap = max_hangul_gap.max(gap);
                    checked_pairs += 1;
                    assert!(
                        gap <= 0.40,
                        "intra-word Hangul syllables {ab:?} letter-spaced by {gap:.2}pt (cap 0.33pt) on line {:?}",
                        line.text()
                    );
                }
            }
        }
    }
    assert!(checked_pairs >= 20, "expected >=20 intra-word Hangul pairs");

    // Normal justified Korean prose line 1 must still hit the 540pt right margin via word spaces.
    let first_prose = lines
        .iter()
        .find(|l| l.text().contains("한국어") && l.text().contains("띄어쓰기"))
        .expect("Korean prose line 1");
    let last = first_prose.glyphs.last().unwrap();
    let right_edge = last.x + last.width_pt;
    assert!(
        (right_edge - 540.0).abs() <= 1.0,
        "justified Korean line 1 did not reach right margin: {right_edge:.2}pt (max_hangul_gap={max_hangul_gap:.2}pt)"
    );
}

#[test]
fn item10_cjk_paragraph_avoids_single_character_widow_last_line() {
    // Exact blockquote sentence from zhcn2 in a 2-column layout where naive
    // breaking leaves `件。1` alone on the final line.
    let quote = "好的公共空间不是被设计出来的，而是被使用出来的。设计师能做的，是为使用创造条件。";
    let note_body = "引自扬·盖尔。";
    let corpus = format!("{quote}{note_body}");

    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("11pt".into()));
    meta.0.insert(
        "geometry".into(),
        MetaValue::MetaString("margin=72pt".into()),
    );
    meta.0
        .insert("columns".into(), MetaValue::MetaString("2".into()));
    let mut inlines = vec![Inline::Str(quote.into())];
    inlines.push(Inline::Note(vec![Block::Para(vec![Inline::Str(
        note_body.into(),
    )])]));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::BlockQuote(vec![Block::Para(inlines)])],
    };
    let (pdf, _) =
        render_with_synth_font(&doc, &corpus, false, Some("body { text-align: justify; }"));
    let pages = inspect_pdf_pages(&pdf);
    let quote_lines: Vec<String> = pages[0]
        .0
        .iter()
        .map(VisualLine::text)
        .filter(|t| t.contains('好') || t.contains('设') || t.contains('件'))
        .collect();
    assert!(
        quote_lines.len() >= 2,
        "expected multi-line blockquote, got: {quote_lines:?}"
    );
    let last_line = quote_lines.last().unwrap();
    let content_chars = last_line
        .chars()
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
        .count();
    assert!(
        content_chars >= 2,
        "CJK blockquote ended with a 1-character widow last line: {last_line:?} (all={quote_lines:?})"
    );
}

#[test]
fn item12_narrow_table_cells_do_not_break_numbers() {
    let corpus = "モデル基準提案差分（二列結合）";
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("11pt".into()));
    meta.0.insert(
        "geometry".into(),
        MetaValue::MetaString("margin=72pt".into()),
    );
    meta.0
        .insert("columns".into(), MetaValue::MetaString("2".into()));

    let table = Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignLeft,
                width: ColWidth::ColWidth(0.125),
            },
            ColSpec {
                align: Alignment::AlignLeft,
                width: ColWidth::ColWidth(0.1389),
            },
            ColSpec {
                align: Alignment::AlignLeft,
                width: ColWidth::ColWidth(0.125),
            },
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![
                    mk_cell("モデル", 1, 1, Alignment::AlignLeft),
                    mk_cell("AUC", 1, 1, Alignment::AlignLeft),
                    mk_cell("F1", 1, 1, Alignment::AlignLeft),
                ],
            }],
        },
        bodies: vec![TableBody {
            body: vec![
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        mk_cell("基準", 1, 1, Alignment::AlignLeft),
                        mk_cell("0.871", 1, 1, Alignment::AlignLeft),
                        mk_cell("0.802", 1, 1, Alignment::AlignLeft),
                    ],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        mk_cell("提案", 1, 1, Alignment::AlignLeft),
                        mk_cell("0.923", 1, 1, Alignment::AlignLeft),
                        mk_cell("0.857", 1, 1, Alignment::AlignLeft),
                    ],
                },
                Row {
                    attr: Attr::default(),
                    cells: vec![
                        mk_cell("差分（二列結合）", 2, 1, Alignment::AlignLeft),
                        mk_cell("+0.055", 1, 1, Alignment::AlignLeft),
                    ],
                },
            ],
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    };

    let doc = Pandoc {
        meta,
        blocks: vec![Block::Table(Box::new(table))],
    };
    let (pdf, _) = render_with_synth_font(&doc, corpus, false, None);
    let pages = inspect_pdf_pages(&pdf);
    let line_texts: Vec<String> = pages[0].0.iter().map(VisualLine::text).collect();
    for num in ["0.871", "0.802", "0.923", "0.857", "+0.055"] {
        assert!(
            line_texts.iter().any(|t| t.contains(num)),
            "numeric cell value {num:?} was split across lines: {line_texts:?}"
        );
    }
}

#[test]
fn item7_bracket_compression_uses_gpos_and_em_box_across_default_fonts() {
    // Regression for Item 7: nested brackets `（「（例）」` must step by 0.50 em
    // (5.50 pt at 11 pt) per JLReq §3.1.4 regardless of centered glyph ink
    // bounds (such as Arial Unicode MS where `（` ink spans 0.382..0.619 em).
    let sample = "前（「（例）」後。";
    // Malgun Gothic, the Windows default for `ko`, has narrow proportional
    // corner brackets and no `halt` or `palt` data, so the em-box rule takes
    // 0.50 em only next to a full-width bracket.
    const PROPORTIONAL_BRACKET_FONTS: &[&str] = &["MalgunGothic"];

    let check_steps = |label: &str, pdf: &[u8], em: f64| {
        let pages = inspect_pdf_pages(pdf);
        let line = pages[0]
            .0
            .iter()
            .find(|l| l.text().contains("例"))
            .unwrap_or_else(|| panic!("{label}: line containing 例 not found"));
        let seq: Vec<char> = line
            .glyphs
            .iter()
            .filter_map(|g| g.text.chars().next())
            .collect();
        let glyphs: Vec<&PlacedGlyph> = line.glyphs.iter().filter(|g| !g.text.is_empty()).collect();
        let pos = seq
            .windows(6)
            .position(|w| w == ['（', '「', '（', '例', '）', '」'])
            .unwrap_or_else(|| panic!("{label}: expected （「（例）」 in {seq:?}"));
        let x = |i: usize| glyphs[pos + i].x;
        let d0 = x(1) - x(0);
        let d1 = x(2) - x(1);
        let d2 = x(3) - x(2);
        let d3 = x(4) - x(3);
        let d4 = x(5) - x(4);
        let font = &glyphs[pos + 1].base_font;
        let targets = if PROPORTIONAL_BRACKET_FONTS
            .iter()
            .any(|name| font.contains(name))
        {
            let width = |i: usize| glyphs[pos + i].width_pt;
            for corner in [1, 5] {
                assert!(
                    width(corner) < 0.75 * em,
                    "{label}: {font} has a full-width corner bracket ({:.2}pt)",
                    width(corner)
                );
            }
            [
                width(0),
                width(1) - 0.5 * em,
                width(2),
                width(3),
                width(4) - 0.5 * em,
            ]
        } else {
            [0.5 * em, 0.5 * em, em, em, 0.5 * em]
        };
        for (pair, step, target) in [
            ("（->「", d0, targets[0]),
            ("「->（", d1, targets[1]),
            ("（->例", d2, targets[2]),
            ("例->）", d3, targets[3]),
            ("）->」", d4, targets[4]),
        ] {
            assert!(
                (step - target).abs() <= 0.25,
                "{label}: {pair} step {step:.2}pt != {target:.2}pt (all steps: {d0:.2}, {d1:.2}, {d2:.2}, {d3:.2}, {d4:.2})"
            );
        }
    };

    // 1. Synthetic CJK font (no GPOS; centered ink in glyf, testing em-box fallback).
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
    meta.0
        .insert("fontsize".into(), MetaValue::MetaString("10pt".into()));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![Inline::Str(sample.into())])],
    };
    let (pdf_synth, _) = render_with_synth_font(&doc, sample, false, None);
    check_steps("synthetic_centered_ink", &pdf_synth, 10.0);

    // 2. Real Arial Unicode MS if installed (previously gave 8.71, 9.43, 9.86 pt).
    let arial_path = "/System/Library/Fonts/Supplemental/Arial Unicode.ttf";
    if let Ok(bytes) = std::fs::read(arial_path) {
        let mut host = PureHost::default();
        host.files.insert("/fonts/arial_uni.ttf".into(), bytes);
        let mut m = Meta::default();
        m.0.insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
        m.0.insert("fontsize".into(), MetaValue::MetaString("11pt".into()));
        m.0.insert(
            "CJKmainfont".into(),
            MetaValue::MetaString("/fonts/arial_uni.ttf".into()),
        );
        let d = Pandoc {
            meta: m,
            blocks: vec![Block::Para(vec![Inline::Str(sample.into())])],
        };
        let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
        ctx.set_source_date_epoch(Some(1_700_000_000));
        let pdf = write_embedded_pdf(&d, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        check_steps("ArialUnicodeMS", &pdf, 11.0);
    }

    // 3. Default CLI system font selection (no CJKmainfont option) for each CJK language.
    for lang in ["ja", "zh-CN", "zh-TW", "ko"] {
        let mut m = Meta::default();
        m.0.insert("lang".into(), MetaValue::MetaString(lang.into()));
        m.0.insert("fontsize".into(), MetaValue::MetaString("11pt".into()));
        let d = Pandoc {
            meta: m,
            blocks: vec![Block::Para(vec![Inline::Str(sample.into())])],
        };
        let mut ctx = Context::new(Box::new(NativeHost)).with_compat(CompatMode::Native);
        ctx.set_allow_missing_pdf_glyphs(true);
        ctx.set_source_date_epoch(Some(1_700_000_000));
        let pdf = write_embedded_pdf(&d, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        let missing = ctx
            .diagnostics()
            .iter()
            .any(|diag| diag.code == "W_PDF_GLYPH_MISSING");
        if !missing {
            check_steps(&format!("default_{lang}"), &pdf, 11.0);
        }
    }
}

#[test]
fn item11_cjk_emphasis_is_upright_and_bold_uses_real_bold_face() {
    // 1. CJK emphasis (`*横組み*`) must stay upright (no synthetic 12° slant,
    //    no `-Oblique` CJK font name), matching xeCJK, while Latin `*italic*`
    //    in the same document still uses synthetic oblique.
    let corpus = "重要横組み";
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![
            Inline::Strong(vec![Inline::Str("重要".into())]),
            Inline::Emph(vec![Inline::Str("横組み".into())]),
            Inline::Space,
            Inline::Emph(vec![Inline::Str("Latin".into())]),
        ])],
    };
    let (pdf, _) = render_with_synth_font(&doc, corpus, false, None);
    let raw_latin1 = String::from_utf8_lossy(&pdf);
    assert!(
        raw_latin1.contains("Arimo-Regular-Oblique"),
        "Latin emphasis should still emit Arimo-Regular-Oblique"
    );
    assert!(
        !raw_latin1.contains("SyntheticCJK-Oblique"),
        "CJK emphasis must not emit synthetic oblique font variant"
    );

    // Inspect decompressed streams: CJK font `/F7` must never appear under a
    // skewed `1 0 0.2125` text matrix.
    let streams = page_content_streams(&inflate_pdf_objects(&pdf));
    for stream in &streams {
        for line in stream.lines() {
            if line.contains("/F7 ") {
                assert!(
                    !line.contains("0.2125") && !line.contains("0.21 "),
                    "CJK glyph run received synthetic italic skew: {line}"
                );
            }
        }
    }

    // 2. When the system has a real bold companion (macOS Hiragino Sans W3/W6
    //    or Songti Regular/Bold), CJK strong uses the real bold face with zero
    //    synthetic `2 Tr` stroke.
    if !super::system_page::has_japanese_font() {
        return;
    }
    let mut ja_meta = Meta::default();
    ja_meta
        .0
        .insert("lang".into(), MetaValue::MetaString("ja".into()));
    let ja_doc = Pandoc {
        meta: ja_meta,
        blocks: vec![Block::Para(vec![
            Inline::Strong(vec![Inline::Str("重要".into())]),
            Inline::Emph(vec![Inline::Str("横組み".into())]),
        ])],
    };
    let mut ctx = Context::new(Box::new(NativeHost)).with_compat(CompatMode::Native);
    ctx.set_source_date_epoch(Some(1_700_000_000));
    let ja_pdf = write_embedded_pdf(&ja_doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let ja_raw = String::from_utf8_lossy(&ja_pdf);
    assert!(
        !ja_raw.contains("HiraKakuProN-W3-Oblique") && !ja_raw.contains("HiraMinProN-W3-Oblique"),
        "real Japanese CJK font must not emit synthetic -Oblique variant"
    );
    if ja_raw.contains("HiraKakuProN-W3") {
        assert!(
            ja_raw.contains("HiraKakuProN-W6"),
            "Hiragino Sans W3 must pair with real bold HiraKakuProN-W6"
        );
        for stream in page_content_streams(&inflate_pdf_objects(&ja_pdf)) {
            assert!(
                !stream.contains("2 Tr"),
                "Hiragino Sans bold must use real W6 face, not synthetic 2 Tr"
            );
        }
    }
}

#[test]
fn item13_endnotes_heading_uses_translated_term_from_terms_tsv() {
    for (lang, expected, body) in [
        ("ja-JP", "注記", "本文です。"),
        ("zh-CN", "注", "正文内容。"),
        ("zh-TW", "註", "正文內容。"),
        ("ko-KR", "참고", "본문 내용입니다."),
        ("en", "Notes", "Body text."),
    ] {
        let corpus = format!("{expected}{body}");
        let mut meta = Meta::default();
        meta.0
            .insert("lang".into(), MetaValue::MetaString(lang.into()));
        meta.0
            .insert("pdf-notes".into(), MetaValue::MetaString("endnotes".into()));
        let doc = Pandoc {
            meta,
            blocks: vec![Block::Para(vec![
                Inline::Str(body.into()),
                Inline::Note(vec![Block::Para(vec![Inline::Str(body.into())])]),
            ])],
        };
        let (pdf, _) = render_with_synth_font(&doc, &corpus, false, None);
        let pages = inspect_pdf_pages(&pdf);
        let lines: Vec<String> = pages[0].0.iter().map(VisualLine::text).collect();
        assert!(
            lines.iter().any(|t| t.trim() == expected),
            "{lang}: expected notes heading {expected:?}, got lines: {lines:?}"
        );
        if lang != "en" {
            assert!(
                !lines.iter().any(|t| t.trim() == "Notes"),
                "{lang}: English 'Notes' heading should not appear: {lines:?}"
            );
        }
    }
}

#[test]
fn the_reported_cjk_note_sits_at_the_foot_of_its_page() {
    let mut compliance = Meta::default();
    compliance
        .0
        .insert("title".into(), MetaValue::MetaString("Report".into()));
    compliance
        .0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    for meta in [Meta::default(), compliance] {
        let doc = Pandoc {
            meta,
            blocks: vec![Block::Para(vec![
                Inline::Str("正文".into()),
                Inline::Note(vec![Block::Para(vec![Inline::Str("脚注内容".into())])]),
            ])],
        };
        let (pdf, _) = render_with_synth_font(&doc, "正文脚注内容注", false, None);
        let pages = inspect_pdf_pages(&pdf);
        assert_eq!(pages.len(), 1);
        let lines = &pages[0].0;
        let texts: Vec<String> = lines.iter().map(VisualLine::text).collect();
        let body = lines
            .iter()
            .find(|line| line.text().contains("正文"))
            .unwrap();
        let note = lines
            .iter()
            .find(|line| line.text().contains("脚注内容"))
            .unwrap();
        assert!(note.y < body.y, "{texts:?}");
        assert!(
            note.y > 72.0 && note.y - 72.0 < 8.5 * 1.4,
            "the note ends at the bottom margin: {}",
            note.y
        );
        assert!(
            !texts
                .iter()
                .any(|text| matches!(text.trim(), "Notes" | "注")),
            "no end section: {texts:?}"
        );
    }
}

#[test]
fn item6_mutation_killers_prove_indivisible_pairs_emphasis_coords_and_kanjiskip_stretch() {
    // 1. Indivisible pairs (`——`, `……`) must never split across a line boundary.
    //    Kills mutation: `is_indivisible_pair` returning `false`.
    let dash_breaks = weavon_font::line_break_opportunities("甲——乙");
    let mid_dash = "甲—".len();
    assert!(
        !dash_breaks.iter().any(|b| b.offset == mid_dash),
        "UAX #14 must forbid breaking inside ——: {dash_breaks:?}"
    );
    let ellip_breaks = weavon_font::line_break_opportunities("甲……乙");
    let mid_ellip = "甲…".len();
    assert!(
        !ellip_breaks.iter().any(|b| b.offset == mid_ellip),
        "UAX #14 must forbid breaking inside ……: {ellip_breaks:?}"
    );
    // Place `——` and `……` directly across the 46.8-em Letter content width
    // (468pt = 46.8 chars at 10pt): 45 Han chars + `——` places the first `—` at
    // char 46 (460pt, fits) and the second `—` at char 47 (470pt, overflows),
    // so breaking inside `——` would split them if `is_indivisible_pair` failed.
    let prefix45 = "一二三四五六七八九十甲乙丙丁戊己庚辛壬癸子丑寅卯辰巳午未申酉戌亥天地玄黄宇宙洪荒日月盈昃辰";
    assert_eq!(prefix45.chars().count(), 45);
    let dash_para = format!("{prefix45}——戊己庚辛壬癸一二三四五六七八九十");
    let ellip_para = format!("{prefix45}……戊己庚辛壬癸一二三四五六七八九十");
    let corpus1 = format!("{dash_para}{ellip_para}");
    let mut m1 = Meta::default();
    m1.0.insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    let d1 = Pandoc {
        meta: m1,
        blocks: vec![
            Block::Para(vec![Inline::Str(dash_para.into())]),
            Block::Para(vec![Inline::Str(ellip_para.into())]),
        ],
    };
    let (pdf1, _) =
        render_with_synth_font(&d1, &corpus1, false, Some("body { text-align: left; }"));
    let pages1 = inspect_pdf_pages(&pdf1);
    for line in &pages1[0].0 {
        let t = line.text();
        assert!(
            !t.ends_with('—') || t.ends_with("——"),
            "indivisible pair —— was split at end of line: {t:?}"
        );
        assert!(
            !t.starts_with('—') || t.starts_with("——"),
            "indivisible pair —— was split at start of line: {t:?}"
        );
        assert!(
            !t.ends_with('…') || t.ends_with("……"),
            "indivisible pair …… was split at end of line: {t:?}"
        );
        assert!(
            !t.starts_with('…') || t.starts_with("……"),
            "indivisible pair …… was split at start of line: {t:?}"
        );
    }

    // 2. Emphasis marks must sit directly over each emphasized glyph (within
    //    [baseline + 0.85*size, baseline + 1.15*size]).
    //    Kills mutation: moving emphasis marks by 0.6 em.
    let emph_text = "強調語句";
    let mut m2 = Meta::default();
    m2.0.insert("lang".into(), MetaValue::MetaString("ja-JP".into()));
    let mut span_attr = Attr::default();
    span_attr
        .attributes
        .push(("style".into(), "text-emphasis: filled dot".into()));
    let d2 = Pandoc {
        meta: m2,
        blocks: vec![Block::Para(vec![Inline::Span(Box::new((
            span_attr,
            vec![Inline::Str(emph_text.into())],
        )))])],
    };
    let (pdf2, _) = render_with_synth_font(&d2, emph_text, false, None);
    let pages2 = inspect_pdf_pages(&pdf2);
    let emph_line = &pages2[0].0[0];
    assert_eq!(emph_line.glyphs.len(), 4);
    let baseline = emph_line.y;
    let size = emph_line.glyphs[0].font_size;
    let mut mark_coords: Vec<(f64, f64)> = Vec::new();
    for stream in page_content_streams(&inflate_pdf_objects(&pdf2)) {
        for raw_line in stream.lines() {
            let line = raw_line.trim();
            if line.starts_with("q ")
                && line.contains(" c ")
                && line.ends_with('Q')
                && let Some((before_m, _)) = line.split_once(" m ")
            {
                let nums: Vec<f64> = before_m
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f64>().ok())
                    .collect();
                if nums.len() >= 2 {
                    let mx = nums[nums.len() - 2];
                    let my = nums[nums.len() - 1];
                    mark_coords.push((mx, my));
                }
            }
        }
    }
    assert_eq!(
        mark_coords.len(),
        4,
        "expected 4 emphasis dot vector paths, got {mark_coords:?}"
    );
    for (g, &(mx, my)) in emph_line.glyphs.iter().zip(&mark_coords) {
        let dy = my - baseline;
        assert!(
            dy >= size * 0.85 && dy <= size * 1.15,
            "emphasis mark y offset {dy:.2}pt outside [0.85em, 1.15em] (size={size}): baseline={baseline:.2}, my={my:.2}"
        );
        let glyph_cx = g.x + g.width_pt * 0.5;
        assert!(
            (mx - (glyph_cx + size * 0.095)).abs() <= 1.2,
            "emphasis mark x={mx:.2} not aligned with glyph {:?} center {glyph_cx:.2}",
            g.text
        );
    }

    // 3. Kanjiskip inter-character stretch must justify a punctuation-free,
    //    space-free Han paragraph to exact measure (content width 163.0pt at
    //    10pt: 17 chars = 170pt exceeds max shrink+Tz of 6.6pt, so line 1 must
    //    hold 16 chars = 160pt and stretch +3.0pt across 15 kanjiskip gaps).
    //    Kills mutation: setting kanjiskip stretch to 0.
    let pure_han =
        "现代中文排版引擎在处理连续汉字段落时应当通过汉字之间的弹性间距实现平稳均匀的两端对齐";
    let mut m3 = Meta::default();
    m3.0.insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    m3.0.insert(
        "CJKmainfont".into(),
        MetaValue::MetaString("/fonts/synth.ttf".into()),
    );
    let d3 = Pandoc {
        meta: m3,
        blocks: vec![Block::Para(vec![Inline::Str(pure_han.into())])],
    };
    let mut host3 = PureHost::default();
    host3.files.insert(
        "/fonts/synth.ttf".into(),
        build_synthetic_cjk_ttf(pure_han, false),
    );
    let mut ctx3 = Context::new(Box::new(host3)).with_compat(CompatMode::Native);
    ctx3.set_source_date_epoch(Some(1_700_000_000));
    let opts3 = EmbeddedPdfOptions {
        font_size_pt: 10.0,
        margin_pt: 224.5,
        css: Some("body { text-align: justify; }".to_owned()),
        ..EmbeddedPdfOptions::default()
    };
    let pdf3 = write_embedded_pdf(&d3, &opts3, &mut ctx3).unwrap();
    let pages3 = inspect_pdf_pages(&pdf3);
    assert!(pages3[0].0.len() >= 2, "expected multi-line Han paragraph");
    let l1 = &pages3[0].0[0];
    let last_g = l1.glyphs.last().unwrap();
    let right_edge = last_g.x + last_g.width_pt;
    assert!(
        (right_edge - 387.5).abs() <= 0.6,
        "spaceless punctuation-free Han line did not justify via kanjiskip stretch: right_edge={right_edge:.2}pt (want 387.5pt)"
    );
    let step = l1.glyphs[1].x - l1.glyphs[0].x;
    assert!(
        step > 10.10 && step < 10.40,
        "expected kanjiskip-stretched step ~10.20pt, got {step:.2}pt"
    );
    for g in &l1.glyphs {
        assert!(
            (g.tz - 100.0).abs() < 0.01,
            "kanjiskip line distorted Tz={}",
            g.tz
        );
    }
}

#[test]
fn item9_default_no_option_font_selection_for_all_four_cjk_languages() {
    // Test exactly what a CLI user gets with NO font options (`CJKmainfont` /
    // `mainfont` omitted) for `ja`, `zh-CN`, `zh-TW`, and `ko`.
    if !super::system_page::system_fonts_enabled() {
        return;
    }
    let has_macos_hiragino = Path::new("/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc").is_file()
        || Path::new("/System/Library/Fonts/ヒラギノ明朝 ProN.ttc").is_file();
    let has_linux_noto = [
        "/usr/share/fonts/opentype/noto",
        "/usr/share/fonts/truetype/noto",
        "/usr/share/fonts/noto-cjk",
        "/usr/share/fonts/google-noto-cjk",
    ]
    .iter()
    .any(|dir| {
        ["NotoSansCJK-Regular.ttc", "NotoSerifCJK-Regular.ttc"]
            .iter()
            .any(|file| Path::new(dir).join(file).is_file())
    });

    for (lang, sample) in [
        ("ja", "日本語の組版と改行処理を確認します。"),
        ("zh-CN", "简体中文排版与两端对齐测试。"),
        ("zh-TW", "繁體中文排版與標點壓縮測試。"),
        ("ko", "한국어 조판과 띄어쓰기 검증입니다."),
    ] {
        let mut meta = Meta::default();
        meta.0
            .insert("lang".into(), MetaValue::MetaString(lang.into()));
        let doc = Pandoc {
            meta,
            blocks: vec![Block::Para(vec![Inline::Str(sample.into())])],
        };
        let mut ctx = Context::new(Box::new(NativeHost)).with_compat(CompatMode::Native);
        ctx.set_allow_missing_pdf_glyphs(true);
        ctx.set_source_date_epoch(Some(1_700_000_000));
        let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        let raw = String::from_utf8_lossy(&pdf);
        let missing = ctx
            .diagnostics()
            .iter()
            .filter(|d| d.code == "W_PDF_GLYPH_MISSING")
            .count();

        if lang == "ja" && has_macos_hiragino {
            assert_eq!(missing, 0, "ja default font had missing glyphs");
            assert!(
                raw.contains("HiraKakuProN") || raw.contains("HiraMinProN"),
                "on macOS with Hiragino installed, `ja` default must select a Japanese Hiragino font, not Arial Unicode MS"
            );
            assert!(
                !raw.contains("ArialUnicodeMS"),
                "`ja` default must not fall back to ArialUnicodeMS when Hiragino is installed"
            );
        }
        let mac_font = match lang {
            "ko" => "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            "ja" => "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            _ => "/System/Library/Fonts/STHeiti Medium.ttc",
        };
        if Path::new(mac_font).is_file() || has_linux_noto {
            assert_eq!(
                missing,
                0,
                "{lang}: default no-option font selection left missing glyphs: {:?}",
                ctx.diagnostics()
            );
        }
    }
}

#[test]
fn item8_cjk_justified_streams_use_tc_and_coalesced_hex_without_per_char_tj_bloat() {
    let para = "现代中文排版引擎在处理没有空格的连续汉字段落时应当通过汉字之间的可伸缩弹性间距实现平稳均匀的两端对齐。"
        .repeat(20);
    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![Inline::Str(para.clone().into())])],
    };
    let (pdf, _) =
        render_with_synth_font(&doc, &para, false, Some("body { text-align: justify; }"));
    let streams = page_content_streams(&inflate_pdf_objects(&pdf));
    let combined = streams.join("\n");
    assert!(
        combined.contains(" Tc "),
        "expected justified CJK lines to use compact PDF `Tc` character spacing"
    );
    assert!(
        combined.contains(" 0 Tc ET"),
        "expected `Tc` to reset cleanly to `0 Tc` before `ET`"
    );
    let pages = inspect_pdf_pages(&pdf);
    let lines = &pages[0].0;
    assert!(lines.len() >= 10);
    for (idx, line) in lines[..lines.len() - 1].iter().enumerate() {
        let last = line.glyphs.last().unwrap();
        let ch = last.text.chars().next().unwrap_or(' ');
        let right = if is_close_or_stop_punct(ch) {
            last.x + last.width_pt * 0.5
        } else {
            last.x + last.width_pt
        };
        assert!(
            (right - 540.0).abs() <= 0.6,
            "Tc-encoded justified line {idx} missed right margin: {right:.2}pt"
        );
    }
}
