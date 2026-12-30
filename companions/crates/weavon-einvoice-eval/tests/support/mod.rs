use weavon_base::{Fuel, hash::Sha256};
use weavon_companion_ipc::records::{
    InvoiceDescriptor, InvoiceMeta, Record, RecordLimits, encode_records,
};
use weavon_einvoice_eval::{
    Descriptor, Edition, Request, Stage, Syntax,
    descriptor::{CBC, RAM},
};

const XS: &str = "http://www.w3.org/2001/XMLSchema";
const SCH: &str = "http://purl.oclc.org/dsdl/schematron";
const CAC: &str = "urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2";
const STAGES: &[Stage<'static>] = &[
    Stage::Xsd("schema/main.xsd"),
    Stage::Schematron {
        member: "rules/main.sch",
        phase: "invoice",
    },
];

pub struct Sample {
    pub xml: String,
    pub xmp: Option<String>,
    pub files: Vec<(&'static str, String)>,
    pub syntax: Syntax,
    pub edition: Edition,
}
pub struct Job<'a> {
    pub request: Request<'a>,
    pub body: Vec<u8>,
    pub meta: InvoiceMeta<'static>,
}
pub fn fuel() -> Fuel {
    Fuel::new(64 << 20, 100_000_000, 64)
}
impl Sample {
    pub fn job(&self) -> weavon_companion_ipc::Result<Job<'_>> {
        let mut records = Vec::new();
        let mut fields = Vec::new();
        for (path, text) in &self.files {
            let key = Sha256::digest(text.as_bytes());
            fields.push(format!(r#""{path}":"{key}""#));
            records.push(Record {
                key,
                bytes: text.as_bytes(),
            });
        }
        let manifest = format!("{{{}}}", fields.join(","));
        let closure_sha256 = Sha256::digest(manifest.as_bytes());
        records.push(Record {
            key: closure_sha256,
            bytes: manifest.as_bytes(),
        });
        records.sort_by_key(|r| r.key);
        records.dedup_by_key(|r| r.key);
        let declared_closure_bytes = records.iter().map(|r| r.bytes.len() as u64 + 36).sum();
        let scenario = match self.edition {
            Edition::Cen => "cen",
            Edition::XRechnung => "xr",
            Edition::FacturX(_) => "fx",
            Edition::Zugferd(_) => "zf",
        };
        let ipc = InvoiceDescriptor {
            scenario,
            closure_sha256,
            declared_closure_bytes,
        };
        let descriptor = Descriptor {
            ipc,
            syntax: self.syntax,
            edition: self.edition,
            stages: STAGES,
        };
        let body = encode_records(
            self.xml.as_bytes(),
            &records,
            RecordLimits {
                max_record: 1 << 20,
                max_suffix: 4 << 20,
            },
            ipc.body_grant(u64::MAX)?,
            &mut fuel(),
        )?;
        let request = Request {
            descriptor,
            policy_date: "2027-01-04",
            outer: self.xmp.as_ref().map(|_| b"synthetic container".as_slice()),
            xmp: self.xmp.as_deref().map(str::as_bytes),
            engine_build: Sha256::digest(b"test engine"),
        };
        Ok(Job {
            request,
            body,
            meta: InvoiceMeta {
                scenario,
                closure_sha256,
                closure_bytes: declared_closure_bytes,
            },
        })
    }
}

pub fn sample(edition: Edition, syntax: Syntax, lines: usize) -> Sample {
    let (root_ns, root) = syntax.root();
    let guideline = edition.guideline();
    let cii = matches!(syntax, Syntax::CiiD16B | Syntax::CiiD25A1);
    let (amount_ns, line_ns, line, amount, total) = if cii {
        (
            RAM,
            RAM,
            "IncludedSupplyChainTradeLineItem",
            "LineTotalAmount",
            "GrandTotalAmount",
        )
    } else {
        (
            CBC,
            CAC,
            if syntax == Syntax::UblCreditNote {
                "CreditNoteLine"
            } else {
                "InvoiceLine"
            },
            "LineExtensionAmount",
            "PayableAmount",
        )
    };
    let xmp=(syntax==Syntax::CiiD25A1).then(||{
        let (prefix,uri)=if matches!(edition,Edition::Zugferd(_)){("zf","urn:zugferd:pdfa:CrossIndustryDocument:invoice:2p0#")}else{("fx","urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#")};
        format!(r#"<meta xmlns:{prefix}="{uri}"><{prefix}:ConformanceLevel>{}</{prefix}:ConformanceLevel></meta>"#,edition.profile())
    });
    let (context, header, customization) = if cii {
        (
            format!(
                "<r:ExchangedDocumentContext><b:GuidelineSpecifiedDocumentContextParameter><b:ID>{guideline}</b:ID></b:GuidelineSpecifiedDocumentContextParameter></r:ExchangedDocumentContext>"
            ),
            r#"<xs:element name="ExchangedDocumentContext"><xs:complexType><xs:sequence><xs:element ref="b:GuidelineSpecifiedDocumentContextParameter"/></xs:sequence></xs:complexType></xs:element>"#,
            r#"<xs:element name="GuidelineSpecifiedDocumentContextParameter"><xs:complexType><xs:sequence><xs:element name="ID" type="xs:anyURI"/></xs:sequence></xs:complexType></xs:element>"#,
        )
    } else {
        (
            format!("<b:CustomizationID>{guideline}</b:CustomizationID>"),
            r#"<xs:element ref="b:CustomizationID"/>"#,
            r#"<xs:element name="CustomizationID" type="xs:anyURI"/>"#,
        )
    };
    let customization = if syntax == Syntax::CiiD25A1 {
        customization.replace(r#"<xs:element name="ID" type="xs:anyURI"/>"#,&format!(r#"<xs:element name="ID"><xs:simpleType><xs:restriction base="xs:anyURI"><xs:enumeration value="{guideline}"/></xs:restriction></xs:simpleType></xs:element>"#))
    } else {
        customization.to_owned()
    };
    let mut rows = String::new();
    let mut cents = 0;
    for i in 0..lines {
        let value = 10 + (i % 7) * 10;
        cents += value;
        rows += &format!(
            r#"<l:{line} id="row{i}"><b:{amount} currencyID="EUR">0.{value:02}</b:{amount}></l:{line}>"#
        );
    }
    let xml = format!(
        r#"<r:{root} xmlns:r="{root_ns}" xmlns:b="{amount_ns}" xmlns:l="{line_ns}">{context}<b:IssueDate>2026-12-20</b:IssueDate><b:InvoiceNumber>AB-123</b:InvoiceNumber>{rows}<b:{total} currencyID="EUR">{}.{:02}</b:{total}></r:{root}>"#,
        cents / 100,
        cents % 100
    );
    let line_link = if cii {
        ""
    } else {
        r#"<xs:import namespace="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2" schemaLocation="../common/line.xsd"/>"#
    };
    let main = format!(
        r#"<xs:schema xmlns:xs="{XS}" xmlns:r="{root_ns}" xmlns:b="{amount_ns}" xmlns:l="{line_ns}" elementFormDefault="qualified" targetNamespace="{root_ns}">
    <xs:import namespace="{amount_ns}" schemaLocation="../common/basic.xsd"/>{line_link}
    <xs:element name="{root}"><xs:complexType><xs:sequence>
      {header}<xs:element ref="b:IssueDate"/><xs:element ref="b:InvoiceNumber"/>
      <xs:element ref="l:{line}" minOccurs="1" maxOccurs="unbounded"/><xs:element ref="b:{total}"/>
    </xs:sequence></xs:complexType></xs:element></xs:schema>"#
    );
    let basic = format!(
        r#"<xs:schema xmlns:xs="{XS}" xmlns:b="{amount_ns}" elementFormDefault="qualified" targetNamespace="{amount_ns}">
    <xs:include schemaLocation="./types.xsd"/>{customization}
    <xs:element name="IssueDate" type="xs:date"/>
    <xs:element name="InvoiceNumber"><xs:simpleType><xs:restriction base="xs:token"><xs:pattern value="[A-Z]{{2}}-[0-9]{{3}}"/><xs:length value="6"/></xs:restriction></xs:simpleType></xs:element>
    <xs:element name="{amount}" type="b:Amount"/><xs:element name="{total}" type="b:Amount"/>{}</xs:schema>"#,
        if cii {
            r#"<xs:include schemaLocation="line.xsd"/>"#
        } else {
            ""
        }
    );
    let types = format!(
        r#"<xs:schema xmlns:xs="{XS}" xmlns:b="{amount_ns}" targetNamespace="{amount_ns}">
    <xs:simpleType name="Money"><xs:restriction base="xs:decimal"><xs:totalDigits value="9"/><xs:fractionDigits value="2"/><xs:minInclusive value="0"/><xs:maxInclusive value="9999999.99"/></xs:restriction></xs:simpleType>
    <xs:simpleType name="Currency"><xs:restriction base="xs:string"><xs:whiteSpace value="collapse"/><xs:enumeration value="EUR"/><xs:enumeration value="USD"/><xs:minLength value="3"/><xs:maxLength value="3"/></xs:restriction></xs:simpleType>
    <xs:complexType name="Amount"><xs:simpleContent><xs:extension base="b:Money"><xs:attribute name="currencyID" type="b:Currency" use="required"/><xs:attribute name="legacy" use="prohibited"/></xs:extension></xs:simpleContent></xs:complexType></xs:schema>"#
    );
    let import = if cii {
        String::new()
    } else {
        format!(r#"<xs:import namespace="{amount_ns}" schemaLocation="basic.xsd"/>"#)
    };
    let line_file = format!(
        r#"<xs:schema xmlns:xs="{XS}" xmlns:b="{amount_ns}" targetNamespace="{line_ns}">{import}
    <xs:element name="{line}"><xs:complexType><xs:sequence><xs:element ref="b:{amount}"/></xs:sequence><xs:attribute name="id" type="xs:ID" use="required"/></xs:complexType></xs:element></xs:schema>"#
    );
    let schema = format!(
        r#"<schema xmlns="{SCH}" queryBinding="xslt2" defaultPhase="invoice">
    <ns prefix="inv" uri="{root_ns}"/><ns prefix="line" uri="{line_ns}"/><ns prefix="a" uri="{amount_ns}"/>
    <let name="zero" value="0"/><phase id="invoice"><active pattern="money"/><active pattern="notes"/></phase>
    <include href="money.sch"/><pattern id="notes"><rule context="inv:{root}"><report id="HAS-LINES" flag="info" test="count(line:{line}) &gt; 0">Line amounts checked.</report></rule></pattern>
    <pattern id="inactive"><rule context="*"><assert id="DISABLED" test="false()"/></rule></pattern></schema>"#
    );
    let profile_rule = if syntax == Syntax::CiiD25A1 {
        format!(
            r#"<assert id="GUIDELINE" test="inv:ExchangedDocumentContext/a:GuidelineSpecifiedDocumentContextParameter/a:ID = '{guideline}'"/>"#
        )
    } else {
        String::new()
    };
    let money = format!(
        r#"<pattern xmlns="{SCH}" id="money"><let name="currency" value="'EUR'"/>
    <rule abstract="true" id="check-sum"><assert id="TOTAL" flag="fatal" test="round-half-to-even(sum($amounts), 2) = xs:decimal(a:{total})">The total differs.</assert></rule>
    <rule context="inv:{root}"><let name="amounts" value="line:{line}/a:{amount}"/>
      {profile_rule}<extends rule="check-sum"/><extends href="other.sch"/>
      <assert id="LINES" test="every $v in $amounts satisfies ($v/@currencyID = $currency and xs:decimal($v) ge $zero)"/>
      <assert id="POSITIVE" test="some $v in $amounts satisfies $v &gt; 0"/>
    </rule>
    <rule context="line:{line}[@id]"><assert id="ROW" test="matches(@id, '^row[0-9]+$')"/></rule>
    <rule context="line:{line}"><assert id="SHADOWED" test="false()"/></rule></pattern>"#
    );
    let other = format!(
        r#"<rule xmlns="{SCH}"><assert id="NUMBER" flag="warning" test="matches(a:InvoiceNumber, '^[A-Z]{{2}}-\d{{3}}$')"/></rule>"#
    );
    Sample {
        edition,
        syntax,
        xmp,
        xml,
        files: vec![
            ("schema/main.xsd", main),
            ("common/basic.xsd", basic),
            ("common/types.xsd", types),
            ("common/line.xsd", line_file),
            ("rules/main.sch", schema),
            ("rules/money.sch", money),
            ("rules/other.sch", other),
        ],
    }
}
