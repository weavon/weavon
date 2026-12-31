mod support;
use support::Metrics;
use weavon_drawingml::{ChartBoxRole::*, *};

#[test]
fn mf01_circular_arrow_corrupted_at_1_inch() {
    let d = evaluate_shape_xml(
        "<a:prstGeom prst='circularArrow'/>",
        (914_400, 457_200),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    let ops = &d.paths[0].ops;
    assert_eq!(ops[0], PathOp::MoveTo(28_575, 228_600));
    assert!(ops.contains(&PathOp::LineTo(818_626, 121_074)));
    assert!(ops.contains(&PathOp::LineTo(857_250, 228_600)));
    assert!(ops.contains(&PathOp::LineTo(701_813, 121_074)));
}

#[test]
fn mf01_curved_right_arrow_corrupted_at_slide_width() {
    let d = evaluate_shape_xml(
        "<a:prstGeom prst='curvedRightArrow'/>",
        (6_858_000, 4_572_000),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    let tip_y = d.paths[0]
        .ops
        .iter()
        .find_map(|op| match *op {
            PathOp::LineTo(5_715_000, y) => Some(y),
            _ => None,
        })
        .expect("missing arrowhead vertex at x=5715000");
    assert!(
        (tip_y - 2_266_016).abs() <= 500,
        "curvedRightArrow r29 corrupted by w*w clamping: actual={tip_y}, expected=2266016, delta={} EMU",
        (tip_y - 2_266_016).abs()
    );
}

#[test]
fn mf02_date_axis_shared_empty_cat_and_major_time_unit_crash() {
    let mut area_cat = String::new();
    let mut area_val = String::new();
    let mut line_val = String::new();
    for i in 0..84 {
        let serial = 44197 + i * 30;
        area_cat += &format!("<c:pt idx='{i}'><c:v>{serial}</c:v></c:pt>");
        area_val += &format!("<c:pt idx='{i}'><c:v>50</c:v></c:pt>");
        line_val += &format!("<c:pt idx='{i}'><c:v>60</c:v></c:pt>");
    }
    let xml = format!(
        "<c:chartSpace><c:chart><c:plotArea>\
        <c:areaChart><c:grouping val='stacked'/><c:ser>\
            <c:cat><c:numRef><c:numCache><c:ptCount val='84'/>{area_cat}</c:numCache></c:numRef></c:cat>\
            <c:val><c:numRef><c:numCache><c:ptCount val='84'/>{area_val}</c:numCache></c:numRef></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:areaChart>\
        <c:lineChart><c:ser>\
            <c:val><c:numRef><c:numCache><c:ptCount val='84'/>{line_val}</c:numCache></c:numRef></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>\
        <c:dateAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/>\
            <c:baseTimeUnit val='months'/><c:majorUnit val='12'/><c:majorTimeUnit val='months'/>\
        </c:dateAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/></c:valAx>\
        </c:plotArea></c:chart></c:chartSpace>"
    );
    let res = evaluate_chart_xml(
        &xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    );
    assert!(res.is_ok(), "dateAx combo chart failed: {:?}", res.err());
}

#[test]
fn mf02_date_axis_months_unit_treated_as_days() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:lineChart><c:ser>\
            <c:cat><c:numRef><c:numCache><c:ptCount val='2'/>\
                <c:pt idx='0'><c:v>44197</c:v></c:pt><c:pt idx='1'><c:v>46722</c:v></c:pt>\
            </c:numCache></c:numRef></c:cat>\
            <c:val><c:numRef><c:numCache><c:ptCount val='2'/>\
                <c:pt idx='0'><c:v>10</c:v></c:pt><c:pt idx='1'><c:v>20</c:v></c:pt>\
            </c:numCache></c:numRef></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>\
        <c:dateAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/>\
            <c:majorTickMark val='out'/><c:majorUnit val='12'/><c:majorTimeUnit val='months'/>\
        </c:dateAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
        </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let tick_paths = d
        .paths
        .iter()
        .filter(|p| p.ops.len() == 2 && p.fill.is_none())
        .count();
    assert!(
        tick_paths <= 15,
        "dateAx majorUnit=12 months emitted {tick_paths} tick paths instead of <=10 annual ticks"
    );
}

#[test]
fn mf03_quadratic_custom_error_bars_exhaust_default_fuel_bytes() {
    let mut pts = String::new();
    for i in 0..4096 {
        pts += &format!("<c:pt idx='{i}'><c:v>10</c:v></c:pt>");
    }
    let xml = format!(
        "<c:chartSpace><c:chart><c:plotArea>\
        <c:lineChart><c:ser>\
            <c:val><c:numCache><c:ptCount val='4096'/>{pts}</c:numCache></c:val>\
            <c:errBars><c:errValType val='cust'/>\
                <c:minus><c:numCache><c:ptCount val='4096'/>{pts}</c:numCache></c:minus>\
                <c:plus><c:numCache><c:ptCount val='4096'/>{pts}</c:numCache></c:plus>\
            </c:errBars>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
        </c:plotArea></c:chart></c:chartSpace>"
    );
    let res = evaluate_chart_xml(
        &xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    );
    assert!(
        res.is_ok(),
        "valid 4096-point chart with custom errBars failed under default_fuel(): {:?}",
        res.err()
    );
}

#[test]
fn mf03_quadratic_colliding_data_labels_exhaust_default_fuel_steps() {
    let mut xpts = String::new();
    let mut ypts = String::new();
    for i in 0..4096 {
        xpts += &format!("<c:pt idx='{i}'><c:v>5</c:v></c:pt>");
        ypts += &format!("<c:pt idx='{i}'><c:v>5</c:v></c:pt>");
    }
    let xml = format!(
        "<c:chartSpace><c:chart><c:plotArea>\
        <c:scatterChart><c:dLbls><c:showVal val='1'/></c:dLbls><c:ser>\
            <c:xVal><c:numCache><c:ptCount val='4096'/>{xpts}</c:numCache></c:xVal>\
            <c:yVal><c:numCache><c:ptCount val='4096'/>{ypts}</c:numCache></c:yVal>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:scatterChart>\
        <c:valAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:valAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
        </c:plotArea></c:chart></c:chartSpace>"
    );
    let res = evaluate_chart_xml(
        &xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    );
    assert!(
        res.is_ok(),
        "valid 4096-point scatter chart with colliding labels failed under default_fuel(): {:?}",
        res.err()
    );
}

#[test]
fn mf04_chart_tick_lbl_pos_high_escapes_frame_and_nextto_detaches() {
    let xml_high = "<c:chartSpace><c:chart><c:plotArea>\
        <c:lineChart><c:ser>\
            <c:cat><c:strCache><c:pt idx='0'><c:v>Alpha</c:v></c:pt><c:pt idx='1'><c:v>Beta</c:v></c:pt></c:strCache></c:cat>\
            <c:val><c:numCache><c:pt idx='0'><c:v>1</c:v></c:pt><c:pt idx='1'><c:v>2</c:v></c:pt></c:numCache></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:tickLblPos val='high'/><c:crossAx val='2'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml_high,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let lbl = d.chart_boxes.iter().find(|b| b.role == AxisLabel).unwrap();
    assert!(
        lbl.rect_emu[1] >= 0,
        "tickLblPos='high' escaped chart frame at negative y: {:?}",
        lbl.rect_emu
    );
}

#[test]
fn mf04_chart_nextto_detached_on_reversed_val_axis() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:barChart><c:barDir val='col'/><c:ser>\
            <c:cat><c:strCache><c:pt idx='0'><c:v>A</c:v></c:pt></c:strCache></c:cat>\
            <c:val><c:numCache><c:pt idx='0'><c:v>5</c:v></c:pt></c:numCache></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:tickLblPos val='nextTo'/><c:crossAx val='2'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:scaling><c:orientation val='maxMin'/><c:min val='0'/><c:max val='10'/></c:scaling><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let line = d.chart_boxes.iter().find(|b| b.role == AxisLine).unwrap();
    let lbl = d.chart_boxes.iter().find(|b| b.role == AxisLabel).unwrap();
    assert!(
        (lbl.rect_emu[1] - line.rect_emu[1]).abs() < 500_000,
        "tickLblPos='nextTo' detached from reversed axis line: line={:?}, label={:?}",
        line.rect_emu,
        lbl.rect_emu
    );
}

#[test]
fn mf05_chart_missing_values_corrupt_categories_and_scatter_combo() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:barChart><c:barDir val='col'/><c:ser>\
            <c:cat><c:strRef><c:strCache><c:ptCount val='4'/>\
                <c:pt idx='0'><c:v>Q1</c:v></c:pt>\
                <c:pt idx='1'><c:v>Q2</c:v></c:pt>\
                <c:pt idx='2'><c:v>Q3</c:v></c:pt>\
                <c:pt idx='3'><c:v>Q4</c:v></c:pt>\
            </c:strCache></c:strRef></c:cat>\
            <c:val><c:numRef><c:numCache><c:ptCount val='3'/>\
                <c:pt idx='0'><c:v>10</c:v></c:pt>\
                <c:pt idx='1'><c:v>#N/A</c:v></c:pt>\
                <c:pt idx='2'><c:v>30</c:v></c:pt>\
            </c:numCache></c:numRef></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let cats: Vec<_> = d
        .chart_boxes
        .iter()
        .filter(|b| b.role == AxisLabel)
        .filter_map(|b| b.text.as_deref())
        .collect();
    assert_eq!(cats, vec!["Q1", "Q2", "Q3", "Q4"]);
}

#[test]
fn mf05_scatter_before_line_destroys_shared_cat_axis() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:scatterChart><c:ser>\
            <c:xVal><c:numCache><c:pt idx='0'><c:v>1</c:v></c:pt><c:pt idx='1'><c:v>2</c:v></c:pt></c:numCache></c:xVal>\
            <c:yVal><c:numCache><c:pt idx='0'><c:v>5</c:v></c:pt><c:pt idx='1'><c:v>8</c:v></c:pt></c:numCache></c:yVal>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:scatterChart>\
        <c:lineChart><c:ser>\
            <c:cat><c:strCache><c:pt idx='0'><c:v>Jan</c:v></c:pt><c:pt idx='1'><c:v>Feb</c:v></c:pt></c:strCache></c:cat>\
            <c:val><c:numCache><c:pt idx='0'><c:v>4</c:v></c:pt><c:pt idx='1'><c:v>9</c:v></c:pt></c:numCache></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let cats: Vec<_> = d
        .chart_boxes
        .iter()
        .filter(|b| b.role == AxisLabel)
        .filter_map(|b| b.text.as_deref())
        .collect();
    assert_eq!(cats, vec!["Jan", "Feb"]);
}

#[test]
fn mf05_scatter_missing_x_fabricates_point() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:scatterChart><c:ser>\
            <c:xVal><c:numCache><c:ptCount val='2'/><c:pt idx='0'><c:v>10</c:v></c:pt><c:pt idx='1'><c:v>#N/A</c:v></c:pt></c:numCache></c:xVal>\
            <c:yVal><c:numCache><c:ptCount val='2'/><c:pt idx='0'><c:v>5</c:v></c:pt><c:pt idx='1'><c:v>8</c:v></c:pt></c:numCache></c:yVal>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:scatterChart>\
        <c:valAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:valAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let marks = d.chart_boxes.iter().filter(|b| b.role == DataMark).count();
    assert_eq!(marks, 1);
}

#[test]
fn mf06_horizontal_bar_errdir_x_plots_on_category_axis() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:barChart><c:barDir val='bar'/><c:ser>\
            <c:val><c:numCache><c:pt idx='0'><c:v>5</c:v></c:pt><c:pt idx='1'><c:v>8</c:v></c:pt></c:numCache></c:val>\
            <c:errBars><c:errDir val='x'/><c:errBarType val='both'/><c:errValType val='fixedVal'/><c:val val='2'/></c:errBars>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='l'/><c:crossAx val='2'/><c:delete val='1'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='b'/><c:scaling><c:min val='0'/><c:max val='10'/></c:scaling><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let eb = d.chart_boxes.iter().find(|b| b.role == ErrorBar).unwrap();
    assert!(
        eb.rect_emu[2] > eb.rect_emu[3] * 10,
        "horizontal bar errDir='x' drew vertical error bar on category axis: rect={:?}",
        eb.rect_emu
    );
}

#[test]
fn mf07_chart_series_sorting_swaps_omitted_order_and_log_negative_and_stacked_line() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:barChart><c:barDir val='col'/>\
            <c:ser><c:idx val='1'/><c:order val='0'/><c:tx><c:v>First</c:v></c:tx><c:val><c:numCache><c:pt idx='0'><c:v>10</c:v></c:pt></c:numCache></c:val></c:ser>\
            <c:ser><c:tx><c:v>Second</c:v></c:tx><c:val><c:numCache><c:pt idx='0'><c:v>20</c:v></c:pt></c:numCache></c:val></c:ser>\
        <c:axId val='1'/><c:axId val='2'/></c:barChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea><c:legend><c:legendPos val='r'/></c:legend></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let names: Vec<_> = d.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(names, vec!["First", "Second"]);
}

#[test]
fn mf07_log_axis_plots_negative_values_and_percent_zero_and_show_percent() {
    let xml_log = "<c:chartSpace><c:chart><c:plotArea>\
        <c:lineChart><c:ser>\
            <c:val><c:numCache><c:pt idx='0'><c:v>-100</c:v></c:pt><c:pt idx='1'><c:v>-10</c:v></c:pt></c:numCache></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:scaling><c:logBase val='10'/></c:scaling><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml_log,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let marks = d.chart_boxes.iter().filter(|b| b.role == DataMark).count();
    assert_eq!(
        marks, 0,
        "log10 axis fabricated {marks} DataMarks for negative values"
    );
}

#[test]
fn mf07_stacked_line_negative_and_all_zero_percent_and_bar_show_percent() {
    let xml_line = "<c:chartSpace><c:chart><c:plotArea>\
        <c:lineChart><c:grouping val='stacked'/>\
            <c:ser><c:val><c:numCache><c:pt idx='0'><c:v>10</c:v></c:pt></c:numCache></c:val></c:ser>\
            <c:ser><c:val><c:numCache><c:pt idx='0'><c:v>-4</c:v></c:pt></c:numCache></c:val></c:ser>\
        <c:axId val='1'/><c:axId val='2'/></c:lineChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:scaling><c:min val='-10'/><c:max val='10'/></c:scaling><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml_line,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let plot = d.chart_boxes.iter().find(|b| b.role == PlotArea).unwrap();
    let marks: Vec<_> = d
        .chart_boxes
        .iter()
        .filter(|b| b.role == DataMark)
        .collect();
    let s1_center_y = marks[1].rect_emu[1] + marks[1].rect_emu[3] / 2;
    let plot_mid_y = plot.rect_emu[1] + plot.rect_emu[3] / 2;
    assert!(
        s1_center_y < plot_mid_y,
        "stacked lineChart put 10 + (-4) at -4 below zero: s1_center_y={s1_center_y}, plot_mid_y={plot_mid_y}"
    );
}

#[test]
fn mf08_smartart_cache_misses_deleted_node() {
    let cache = "<dsp:drawing><dsp:spTree>\
        <dsp:sp><dsp:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='100000' cy='100000'/></a:xfrm><a:prstGeom prst='rect'/></dsp:spPr><dsp:txBody><a:p><a:r><a:t>Keep</a:t></a:r></a:p></dsp:txBody></dsp:sp>\
        <dsp:sp><dsp:spPr><a:xfrm><a:off x='200000' y='0'/><a:ext cx='100000' cy='100000'/></a:xfrm><a:prstGeom prst='rect'/></dsp:spPr><dsp:txBody><a:p><a:r><a:t>Deleted</a:t></a:r></a:p></dsp:txBody></dsp:sp>\
    </dsp:spTree></dsp:drawing>";
    let data = "<dgm:dataModel><dgm:ptLst><dgm:pt modelId='1'><dgm:t><a:p><a:r><a:t>Keep</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:ptLst></dgm:dataModel>";
    let layout =
        "<dgm:layoutDef><dgm:layoutNode><dgm:alg type='lin'/></dgm:layoutNode></dgm:layoutDef>";
    let d = evaluate_smartart(
        "data.xml",
        data,
        layout,
        Some(cache),
        (5_400_000, 3_600_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    assert!(
        !d.used_smartart_cache && d.labels.len() == 1,
        "stale cache accepted after node deletion: used_smartart_cache={}, labels={:?}",
        d.used_smartart_cache,
        d.labels.iter().map(|l| &l.text).collect::<Vec<_>>()
    );
}

#[test]
fn mf09_smartart_multi_parent_cycle_bypass() {
    let data = "<dgm:dataModel><dgm:ptLst>\
        <dgm:pt modelId='a'><dgm:t><a:p><a:r><a:t>A</a:t></a:r></a:p></dgm:t></dgm:pt>\
        <dgm:pt modelId='b'><dgm:t><a:p><a:r><a:t>B</a:t></a:r></a:p></dgm:t></dgm:pt>\
        <dgm:pt modelId='c'><dgm:t><a:p><a:r><a:t>C</a:t></a:r></a:p></dgm:t></dgm:pt>\
    </dgm:ptLst><dgm:cxnLst>\
        <dgm:cxn srcId='a' destId='b' type='parOf'/>\
        <dgm:cxn srcId='b' destId='a' type='parOf'/>\
        <dgm:cxn srcId='c' destId='a' type='parOf'/>\
    </dgm:cxnLst></dgm:dataModel>";
    let layout = "<dgm:layoutDef><dgm:layoutNode><dgm:alg type='hierRoot'/></dgm:layoutNode></dgm:layoutDef>";
    let res = evaluate_smartart(
        "data.xml",
        data,
        layout,
        None,
        (5_400_000, 3_600_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    );
    assert!(
        matches!(res, Err(DrawingError::InvalidGeometry(_))),
        "cyclic cxnLst (a->b, b->a, c->a) accepted instead of rejected: paths={}",
        res.unwrap().paths.len()
    );
}

#[test]
fn mf10_word_txbx_dropped_and_group_label_rotation_lost() {
    let wps = "<wps:wsp><wps:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='1000000' cy='500000'/></a:xfrm><a:prstGeom prst='rect'/></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>WordBox</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp>";
    let d = evaluate_shape_xml(
        wps,
        (1_000_000, 500_000),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    assert!(
        d.labels.iter().any(|l| l.text == "WordBox"),
        "Word <wps:txbx> text dropped: labels={:?}",
        d.labels
    );
}

#[test]
fn mf10_group_rotation_lost_on_child_label() {
    let grp = "<p:grpSp><p:grpSpPr><a:xfrm rot='5400000'><a:off x='0' y='0'/><a:ext cx='100000' cy='100000'/><a:chOff x='0' y='0'/><a:chExt cx='100000' cy='100000'/></a:xfrm></p:grpSpPr><p:sp><p:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='100000' cy='100000'/></a:xfrm><a:prstGeom prst='rect'/></p:spPr><p:txBody><a:p><a:r><a:t>Rotated</a:t></a:r></a:p></p:txBody></p:sp></p:grpSp>";
    let d = evaluate_shape_xml(
        grp,
        (100_000, 100_000),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    assert_eq!(d.labels[0].rotation_60k, 5_400_000);
}

#[test]
fn mf11_wrap_poly_empty_on_collapsed_multipath() {
    let collapsed = evaluate_shape_xml(
        "<a:prstGeom prst='cube'/>",
        (0, 0),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    assert!(
        !collapsed.wrap_polygon_21600.is_empty(),
        "hull() returned empty wrap_polygon_21600 for collapsed multi-path preset 'cube'"
    );
}

#[test]
fn mf11_wrap_poly_outer_drops_concave_bridging_edge() {
    let xml = "<a:custGeom><a:pathLst><a:path>\
        <a:moveTo><a:pt x='0' y='0'/></a:moveTo>\
        <a:lnTo><a:pt x='21600' y='0'/></a:lnTo>\
        <a:lnTo><a:pt x='21600' y='5400'/></a:lnTo>\
        <a:lnTo><a:pt x='5400' y='5400'/></a:lnTo>\
        <a:lnTo><a:pt x='5400' y='16200'/></a:lnTo>\
        <a:lnTo><a:pt x='21600' y='16200'/></a:lnTo>\
        <a:lnTo><a:pt x='21600' y='21600'/></a:lnTo>\
        <a:lnTo><a:pt x='0' y='21600'/></a:lnTo>\
        <a:close/>\
        <a:moveTo><a:pt x='18000' y='2000'/></a:moveTo>\
        <a:lnTo><a:pt x='20000' y='2000'/></a:lnTo>\
        <a:lnTo><a:pt x='19000' y='19600'/></a:lnTo>\
        <a:close/>\
    </a:path></a:pathLst></a:custGeom>";
    let d = evaluate_shape_xml(
        xml,
        (21_600, 21_600),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    assert!(
        !d.wrap_polygon_21600.contains(&(5400, 5400)),
        "outer() dropped bridging contour across concave mouth: poly={:?}",
        &*d.wrap_polygon_21600
    );
}

#[test]
fn mf11_wrap_poly_moveto_less_path_merges_disjoint_shapes() {
    let xml = "<a:custGeom><a:pathLst>\
        <a:path><a:lnTo><a:pt x='1000' y='0'/></a:lnTo><a:lnTo><a:pt x='1000' y='1000'/></a:lnTo><a:close/></a:path>\
        <a:path><a:moveTo><a:pt x='9000' y='9000'/></a:moveTo><a:lnTo><a:pt x='10000' y='9000'/></a:lnTo><a:lnTo><a:pt x='10000' y='10000'/></a:lnTo><a:close/></a:path>\
    </a:pathLst></a:custGeom>";
    let d = evaluate_shape_xml(
        xml,
        (10_000, 10_000),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    assert!(
        !d.wrap_polygon_21600.contains(&(19440, 19440)),
        "MoveTo-less first path left starts.len()==1, skipping hull and emitting self-crossing jump polygon: {:?}",
        &*d.wrap_polygon_21600
    );
}

#[test]
fn mf12_xml_comment_truncation_mc_alternate_and_duplicate_ns_attrs() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:barChart><c:barDir val='col'/><c:ser>\
            <c:val><c:numCache><c:pt idx='0'><c:v>10<!-- split -->0</c:v></c:pt></c:numCache></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:scaling><c:min val='0'/><c:max val='100'/></c:scaling><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let plot = d.chart_boxes.iter().find(|b| b.role == PlotArea).unwrap();
    let mark = d.chart_boxes.iter().find(|b| b.role == DataMark).unwrap();
    assert!(
        (mark.rect_emu[3] - plot.rect_emu[3]).abs() <= 10,
        "XML comment truncated <c:v>10<!-- split -->0</c:v> to 10: bar_h={}, plot_h={}",
        mark.rect_emu[3],
        plot.rect_emu[3]
    );
}

#[test]
fn mf12_mc_alternate_content_duplicates_shapes() {
    let xml = "<mc:AlternateContent xmlns:mc='http://schemas.openxmlformats.org/markup-compatibility/2006'>\
        <mc:Choice Requires='a14'><a:sp><a:spPr><a:prstGeom prst='rect'/></a:spPr></a:sp></mc:Choice>\
        <mc:Fallback><a:sp><a:spPr><a:prstGeom prst='rect'/></a:spPr></a:sp></mc:Fallback>\
    </mc:AlternateContent>";
    let d = evaluate_shape_xml(
        xml,
        (100_000, 100_000),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    assert_eq!(d.paths.len(), 1);
}

#[test]
fn mf12_duplicate_expanded_namespace_attributes_accepted() {
    let xml = "<a:prstGeom xmlns:x='urn:dup' xmlns:y='urn:dup' x:foo='1' y:foo='2' prst='rect'/>";
    let res = evaluate_shape_xml(
        xml,
        (1000, 1000),
        &ThemePalette::default(),
        &mut default_fuel(),
    );
    assert!(
        res.is_err(),
        "duplicate XML namespace expanded attribute accepted"
    );
}

#[test]
fn mf13_strict_percent_src_rect_and_sysclr_without_last_clr() {
    let uv = transform::crop_uv(
        "<a:srcRect l='25%' t='10%' r='25%' b='10%'/>",
        &mut default_fuel(),
    )
    .unwrap();
    assert_eq!(uv, [25_000, 10_000, 75_000, 90_000]);
}

#[test]
fn mf13_sysclr_without_last_clr_fails() {
    let res =
        ThemePalette::default().resolve_xml("<a:sysClr val='windowText'/>", &mut default_fuel());
    assert!(
        res.is_ok(),
        "valid <a:sysClr val='windowText'/> failed: {res:?}"
    );
}

#[test]
fn dr01_cat2_zero_and_arc_swang_gt_360() {
    let g = guides::Guides::new((10_000, 0)).unwrap();
    let val = g
        .formula("cat2 5000 0 0", &mut default_fuel())
        .unwrap()
        .rounded();
    assert_eq!(val, 5000);
}

#[test]
fn dr01_arc_sweep_gt_360_wrong_endpoint() {
    let xml = "<a:custGeom><a:pathLst><a:path>\
        <a:moveTo><a:pt x='2000' y='1000'/></a:moveTo>\
        <a:arcTo wR='1000' hR='1000' stAng='0' swAng='32400000'/>\
    </a:path></a:pathLst></a:custGeom>";
    let d = evaluate_shape_xml(
        xml,
        (2000, 2000),
        &ThemePalette::default(),
        &mut default_fuel(),
    )
    .unwrap();
    let last = *d.paths[0].ops.last().unwrap();
    assert!(
        matches!(last, PathOp::CubicTo(_, _, _, _, x, y) if x.abs() <= 5 && (y - 1000).abs() <= 5),
        "arcTo swAng=540deg landed at wrong endpoint: {last:?}"
    );
}

#[test]
fn dr02_percent_stacked_all_zero_and_bar_show_percent() {
    let xml_zero = "<c:chartSpace><c:chart><c:plotArea>\
        <c:barChart><c:barDir val='col'/><c:grouping val='percentStacked'/>\
            <c:ser><c:val><c:numCache><c:pt idx='0'><c:v>0</c:v></c:pt></c:numCache></c:val></c:ser>\
            <c:ser><c:val><c:numCache><c:pt idx='0'><c:v>0</c:v></c:pt></c:numCache></c:val></c:ser>\
        <c:axId val='1'/><c:axId val='2'/></c:barChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml_zero,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let ticks: Vec<_> = d
        .chart_boxes
        .iter()
        .filter(|b| b.role == AxisLabel)
        .filter_map(|b| b.text.as_deref())
        .collect();
    assert!(
        ticks.contains(&"100%"),
        "all-zero percentStacked ticks={ticks:?}"
    );
}

#[test]
fn dr02_non_percent_bar_show_percent_formats_5000_percent() {
    let xml = "<c:chartSpace><c:chart><c:plotArea>\
        <c:barChart><c:barDir val='col'/><c:dLbls><c:showPercent val='1'/></c:dLbls><c:ser>\
            <c:val><c:numCache><c:pt idx='0'><c:v>50</c:v></c:pt></c:numCache></c:val>\
        </c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>\
        <c:catAx><c:axId val='1'/><c:axPos val='b'/><c:crossAx val='2'/><c:delete val='1'/></c:catAx>\
        <c:valAx><c:axId val='2'/><c:axPos val='l'/><c:crossAx val='1'/><c:delete val='1'/></c:valAx>\
    </c:plotArea></c:chart></c:chartSpace>";
    let d = evaluate_chart_xml(
        xml,
        (10_000_000, 5_000_000),
        &ThemePalette::default(),
        &mut Metrics,
        &mut default_fuel(),
    )
    .unwrap();
    let dlbl = d
        .chart_boxes
        .iter()
        .find(|b| b.role == DataLabel)
        .and_then(|b| b.text.as_deref());
    assert_ne!(dlbl, Some("5000%"));
}
