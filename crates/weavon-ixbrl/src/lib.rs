#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
//! Checks the numbers of an Inline XBRL filing against the calculations that
//! the filer declared.
//!
//! The crate reads the `ix:nonFraction` facts of a filing and the arcs of its
//! XBRL 2.1 calculation linkbase. It never looks for equations between numbers.
//! Each equation comes from an arc of the linkbase, and each number in it has
//! the same entity, period, dimensions and unit.
//!
//! - A relation is proven when the stated total is inside the interval that the
//!   `decimals` attributes permit.
//! - A total outside that interval is a [`TruthFinding::Discrepancy`].
//! - A calculation with a missing or unclear part is a
//!   [`TruthFinding::Abstained`]. It makes no claim about the filing.
//!
//! ```
//! use weavon_ixbrl::{Calculations, Document, Filing, NumberGraph, Status};
//!
//! let page = br#"<html xmlns="http://www.w3.org/1999/xhtml"
//!     xmlns:ix="http://www.xbrl.org/2013/inlineXBRL"
//!     xmlns:xbrli="http://www.xbrl.org/2003/instance"
//!     xmlns:iso4217="http://www.xbrl.org/2003/iso4217"
//!     xmlns:ex="http://example.com/2025"><body>
//!   <ix:header><ix:resources>
//!     <xbrli:context id="fy25">
//!       <xbrli:entity><xbrli:identifier scheme="http://example.com">1</xbrli:identifier></xbrli:entity>
//!       <xbrli:period>
//!         <xbrli:startDate>2025-01-01</xbrli:startDate><xbrli:endDate>2025-12-31</xbrli:endDate>
//!       </xbrli:period>
//!     </xbrli:context>
//!     <xbrli:unit id="usd"><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unit>
//!   </ix:resources></ix:header>
//!   <p>Sales <ix:nonFraction name="ex:Sales" contextRef="fy25" unitRef="usd" scale="6" decimals="-6">900</ix:nonFraction>
//!   less cost <ix:nonFraction name="ex:Cost" contextRef="fy25" unitRef="usd" scale="6" decimals="-6">600</ix:nonFraction>
//!   is <ix:nonFraction name="ex:Profit" contextRef="fy25" unitRef="usd" scale="6" decimals="-6">305</ix:nonFraction></p>
//! </body></html>"#;
//! let linkbase = br##"<link:linkbase xmlns:link="http://www.xbrl.org/2003/linkbase"
//!     xmlns:xlink="http://www.w3.org/1999/xlink">
//!   <link:calculationLink xlink:role="http://example.com/role/Income">
//!     <link:loc xlink:href="ex.xsd#ex_Profit" xlink:label="profit"/>
//!     <link:loc xlink:href="ex.xsd#ex_Sales" xlink:label="sales"/>
//!     <link:loc xlink:href="ex.xsd#ex_Cost" xlink:label="cost"/>
//!     <link:calculationArc xlink:from="profit" xlink:to="sales" weight="1.0" order="1"/>
//!     <link:calculationArc xlink:from="profit" xlink:to="cost" weight="-1.0" order="2"/>
//!   </link:calculationLink>
//! </link:linkbase>"##;
//!
//! let filing = Filing::read(&[Document::new("annual.htm", page)?])?;
//! let calculations = Calculations::read(&[Document::new("ex_cal.xml", linkbase)?])?;
//! let graph = NumberGraph::check(&filing, &calculations)?;
//!
//! let Status::Discrepancy { expected, residual } = &graph.relations()[0].status else {
//!     unreachable!("900 - 600 is not 305");
//! };
//! assert_eq!(expected.to_string(), "300,000,000");
//! assert_eq!(residual.to_string(), "5,000,000");
//! # Ok::<(), weavon_ixbrl::Error>(())
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod aspect;
mod calc_linkbase;
mod decimal;
mod document;
mod emit;
mod error;
mod evaluate;
mod ixbrl;
mod json;
mod name;
mod sha256;
mod transform;
mod xml;

pub use aspect::{Context, Date, Dimensions, Entity, Member, Period, Unit};
pub use calc_linkbase::{Calculation, Calculations, ConceptRef, Defect, Part};
pub use decimal::Decimal;
pub use document::{Document, Revision};
pub use error::{Error, ErrorKind};
pub use evaluate::{Cause, Input, NumberGraph, Obstacle, Relation, Status, TruthFinding, Unbound};
pub use ixbrl::{
    Accuracy, Fact, Filing, Number, Place, RejectedFact, Rejection, SignConvention, Unreadable,
};
pub use name::Name;
