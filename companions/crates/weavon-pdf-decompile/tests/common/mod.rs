pub mod pdf;
use pdf::pdf;

pub struct Case {
    pub name: &'static str,
    pub bytes: Vec<u8>,
    pub expected: Vec<&'static str>,
    pub joins: Vec<(&'static str, &'static str, bool)>,
    pub grid: Vec<Vec<&'static str>>,
}

pub fn cases() -> Vec<Case> {
    let academic = r"BT /F 12 Tf 324 620 Td (Second column starts here with fresh) Tj 0 -15 TD (evidence on the same page.) Tj
    /F 22 Tf 1 0 0 1 42 744 Tm (A study of the northern migration route) Tj
    /F 12 Tf 1 0 0 1 42 680 Tm (Abstract. We compare two coastal routes with observations collected across several years.) Tj
    1 0 0 1 42 620 Tm (The first column contains the complete) Tj 0 -15 TD (account of the trip.) Tj ET";
    let legal = r"BT /F 10 Tf 48 770 Td (Service terms) Tj /F 12 Tf 1 0 0 1 48 655 Tm (The parties agree to these conditions) Tj /F 8 Tf 5 Ts (1) Tj 0 Ts
    /F 12 Tf 1 0 0 1 48 610 Tm (1. Payment terms) Tj 24 -18 Td (\(a\) Pay within thirty days) Tj 24 -18 Td (\225 In cleared funds) Tj -48 -18 Td (2. Termination) Tj
    /F 9 Tf 1 0 0 1 48 90 Tm (1 The schedule applies.) Tj /F 10 Tf 1 0 0 1 290 25 Tm (1) Tj ET 48 110 m 200 110 l S";
    let second = r"BT /F 10 Tf 48 770 Td (Service terms) Tj /F 12 Tf 1 0 0 1 48 660 Tm (The remaining clauses apply.) Tj /F 10 Tf 1 0 0 1 290 25 Tm (2) Tj ET";
    let table = r"BT /F 12 Tf 50 690 Td (Figures in dollars.) Tj
    1 0 0 1 60 630 Tm (Year) Tj 160 0 Td (Sales) Tj 150 0 Td (Costs) Tj
    1 0 0 1 60 600 Tm (First) Tj 160 0 Td (123.45) Tj 150 0 Td (44.00) Tj
    1 0 0 1 60 570 Tm (Second) Tj 166 0 Td (90.50) Tj 150 0 Td (9.40) Tj ET";
    let ruled = format!(
        "{table} 50 560 450 90 re S 200 560 m 200 650 l 350 560 m 350 650 l 50 590 m 500 590 l 50 620 m 500 620 l S"
    );
    let book = r"BT /F 10 Tf 45 770 Td (Field notes) Tj /F 12 Tf 1 0 0 1 45 650 Tm (We read about an extraordinary experi-) Tj 0 -15 TD (ment using a portable and very well-) Tj T* (known instrument.) Tj
    /F 14 Tf 1 0 0 1 100 540 Tm (\223The birds flew north.\224) Tj
    /F 12 Tf 1 0 0 1 45 470 Tm (Blue water) Tj 0 -15 TD (Bright sky) Tj /F 10 Tf 1 0 0 1 45 25 Tm (Coastal records) Tj ET";
    let book2 = r"BT /F 10 Tf 45 770 Td (Field notes) Tj /F 12 Tf 1 0 0 1 45 640 Tm (The experiment used a well-known route.) Tj /F 10 Tf 1 0 0 1 45 25 Tm (Coastal records) Tj ET";
    let technical = r"BT /F 12 Tf 45 690 Td (Set x = 3, then continue.) Tj /C 10 Tf 1 0 0 1 45 635 Tm (let total = 1;) Tj 0 -13 TD (    total += 2;) Tj
    /F 12 Tf 1 0 0 1 170 570 Tm (E = mc) Tj /F 8 Tf 5 Ts (2) Tj 0 Ts ET
    q 80 0 0 50 420 460 cm /Pic Do Q BT /F 12 Tf 45 490 Td (Text beside the figure.) Tj ET";
    let grid = vec![
        vec!["Year", "Sales", "Costs"],
        vec!["First", "123.45", "44.00"],
        vec!["Second", "90.50", "9.40"],
    ];
    let rows = vec![
        "Figures in dollars.",
        "Year\tSales\tCosts\tFirst\t123.45\t44.00\tSecond\t90.50\t9.40",
    ];
    vec![
        Case {
            name: "academic",
            bytes: pdf(&[academic]),
            expected: vec![
                "A study of the northern migration route",
                "Abstract. We compare two coastal routes with observations collected across several years.",
                "The first column contains the complete account of the trip.",
                "Second column starts here with fresh evidence on the same page.",
            ],
            joins: vec![
                ("complete", "account", true),
                ("fresh", "evidence", true),
                ("trip.", "Second column", false),
            ],
            grid: vec![],
        },
        Case {
            name: "legal",
            bytes: pdf(&[legal, second]),
            expected: vec![
                "The parties agree to these conditions1",
                "1. Payment terms",
                "(a) Pay within thirty days",
                "• In cleared funds",
                "2. Termination",
                "1 The schedule applies.",
                "The remaining clauses apply.",
            ],
            joins: vec![
                ("terms", "Pay within", false),
                ("funds", "Termination", false),
            ],
            grid: vec![],
        },
        Case {
            name: "ruled",
            bytes: pdf(&[&ruled]),
            expected: rows.clone(),
            joins: vec![("dollars.", "Year", false)],
            grid: grid.clone(),
        },
        Case {
            name: "financial",
            bytes: pdf(&[table]),
            expected: rows,
            joins: vec![("dollars.", "Year", false)],
            grid,
        },
        Case {
            name: "book",
            bytes: pdf(&[book, book2]),
            expected: vec![
                "We read about an extraordinary experiment using a portable and very well-known instrument.",
                "“The birds flew north.”",
                "Blue water",
                "Bright sky",
                "The experiment used a well-known route.",
            ],
            joins: vec![
                ("experi", "ment using", true),
                ("well-", "known", true),
                ("Blue water", "Bright sky", false),
            ],
            grid: vec![],
        },
        Case {
            name: "technical",
            bytes: pdf(&[technical]),
            expected: vec![
                "Set x = 3, then continue.",
                "let total = 1;",
                "    total += 2;",
                "E = mc2",
                "Text beside the figure.",
                "",
            ],
            joins: vec![
                ("let total", "total +=", false),
                ("E =", "Text beside", false),
            ],
            grid: vec![],
        },
    ]
}
