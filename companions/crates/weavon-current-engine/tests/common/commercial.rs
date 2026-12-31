//! A supply agreement with three amendments that build on each other. The
//! text is made for these tests. The wording of the clauses follows the forms
//! that real supply and distribution amendments use.

use weavon_current_engine::{
    Amendment, AmendmentNumber, Baseline, Citation, Consolidation, Extent, Instruction, Removal,
    consolidate,
};

use super::{
    add, amendment, base, chosen, date, numbered, quote, redesignate, remove, replace_attachment,
    revise, revise_part,
};

pub(crate) const AGREEMENT: &str = "\
SUPPLY AGREEMENT
This Supply Agreement is between Alder Devices (\"Buyer\") and Birch Components (\"Supplier\").
1. DEFINITIONS
1.1 \"Product\" means each item in Exhibit A.
1.2 \"Business Day\" means a day on which banks are open in Zurich.
2. SUPPLY
2.1 Orders. The Buyer places each order in writing.
2.2 Delivery. The Supplier delivers within 30 days after it receives an order.
(a) Each delivery has a packing list.
(b) Partial deliveries are not permitted.
(c) The Supplier bears the cost of a late delivery.
3. PRICE
3.1 Prices. The prices are in Exhibit B.
3.2 Payment. The Buyer pays each invoice within 30 days after it receives it.
4. TERM
4.1 Term. This Agreement ends on December 31, 2024.
4.2 Termination. Either party can end this Agreement for a material breach.
IN WITNESS WHEREOF, the parties signed this Agreement.
EXHIBIT A
Products
(1) Valve V-10
(2) Pump P-20
EXHIBIT B
Price List
2.1 Discounts. An order of 1,000 units or more has a discount of 5%.
2.2 Currency. All prices are in Swiss francs.
SCHEDULE 1
Contacts
Buyer: purchasing office
";

pub(crate) const CONSOLIDATED: &str = "\
SUPPLY AGREEMENT
This Supply Agreement is between Alder Devices (\"Buyer\") and Birch Components (\"Supplier\").
1. DEFINITIONS
1.1 \"Product\" means each item in Exhibit A.
1.2 \"Business Day\" means a day on which banks are open in Zurich.
2. SUPPLY
2.1 Orders. The Buyer places each order in writing or by email.
2.2 Delivery. The Supplier delivers within 20 Business Days after it receives an order.
(a) Each delivery has a packing list.
(b) The Supplier bears the cost of a late delivery.
2.3 Forecast. The Buyer sends a forecast each quarter.
(a) The forecast covers 12 months.
(b) The forecast is not an order.
3. PRICE
3.1 Prices. The prices are in Exhibit B-1.
3.2 Payment. The Buyer pays each invoice within 45 days after it receives it.
3a. TAXES
Each price is without value added tax.
4. TERM
4.1 Term. This Agreement ends on December 31, 2030.
4.2 Termination. Either party can end this Agreement for a material breach.
IN WITNESS WHEREOF, the parties signed this Agreement.
EXHIBIT A
Products
(1) Valve V-10
(2) Pump P-20
(3) Filter F-30
EXHIBIT B-1
Price List from 2026
2.1 Discounts. An order of 500 units or more has a discount of 8%.
2.2 Currency. All prices are in euros.
EXHIBIT C
Quality Plan
1. Tests. The Supplier tests each lot.
SCHEDULE 1
Contacts
Buyer: purchasing office
";

pub(crate) fn agreement() -> Baseline {
    base("agreement.txt", AGREEMENT)
}

pub(crate) fn first() -> Amendment {
    let instructions = vec![
        quote(
            "In Section 3.2, \"30 days\" is replaced with \"45 days\".",
            "Section 3.2",
            "30 days",
            "45 days",
        ),
        revise(
            "Section 4.1 of the Agreement is deleted in its entirety and replaced with the following:",
            "Section 4.1 of the Agreement",
            "4.1 Term. This Agreement ends on December 31, 2027.",
        ),
    ];
    numbered(1, amendment("amendment-1.txt", "2024-11-01", instructions))
}

pub(crate) fn second() -> Amendment {
    let instructions = vec![
        revise(
            "Section 4.1 (as amended by Amendment No. 1) is deleted in its entirety and replaced with the following:",
            "Section 4.1",
            "4.1 Term. This Agreement ends on December 31, 2030.",
        ),
        remove(
            "Section 2.2(b) is deleted in its entirety.",
            "Section 2.2(b)",
            Removal::Delete,
        ),
        redesignate(
            "Section 2.2(c) is renumbered as Section 2.2(b).",
            "Section 2.2(c)",
            "Section 2.2(b)",
        ),
        add(
            "The following is added as a new Section 2.3 of the Agreement:",
            "Section 2.3 of the Agreement",
            "2.3 Forecast. The Buyer sends a forecast each quarter.\n\
             (a) The forecast covers 12 months.\n\
             (b) The forecast is not an order.",
        ),
        add(
            "The following is added as a new Section 3a:",
            "Section 3a",
            "3a. TAXES\nEach price is without value added tax.",
        ),
    ];
    let amendment = numbered(2, amendment("amendment-2.txt", "2025-06-30", instructions));
    Amendment {
        cites: AmendmentNumber::new(1)
            .map(Citation::Number)
            .into_iter()
            .collect(),
        ..amendment
    }
}

pub(crate) fn third(which: Option<&str>) -> Amendment {
    let orders = revise(
        "Section 2.1 is replaced with the following:",
        "Section 2.1",
        "2.1 Orders. The Buyer places each order in writing or by email.",
    );
    let delivery =
        "The first paragraph of Section 2.2 of the Agreement is replaced with the following:";
    let clause = "In Section 3.1, \"Exhibit B\" is replaced with \"Exhibit B-1\".";
    let instructions: Vec<Instruction> = vec![
        which.map_or(orders.clone(), |which| chosen(orders, which)),
        revise_part(
            delivery,
            "Section 2.2 of the Agreement",
            Extent::IntroductoryText,
            "2.2 Delivery. The Supplier delivers within 20 Business Days after it receives an order.",
        ),
        quote(clause, "Section 3.1", "Exhibit B", "Exhibit B-1"),
        replace_attachment(
            "Exhibit B is deleted and replaced with Exhibit B-1, which is attached.",
            "Exhibit B",
            "EXHIBIT B-1\nPrice List from 2026\n\
             2.1 Discounts. An order of 500 units or more has a discount of 8%.\n\
             2.2 Currency. All prices are in euros.",
        ),
        add(
            "The following item is added to Exhibit A:",
            "paragraph (3) of Exhibit A",
            "(3) Filter F-30",
        ),
        add(
            "A new Exhibit C is added:",
            "Exhibit C",
            "EXHIBIT C\nQuality Plan\n1. Tests. The Supplier tests each lot.",
        ),
    ];
    numbered(3, amendment("amendment-3.txt", "2026-02-01", instructions))
}

pub(crate) fn consolidated(amendments: &[Amendment]) -> Consolidation {
    consolidate(&agreement(), amendments, date("2026-12-31"))
}
