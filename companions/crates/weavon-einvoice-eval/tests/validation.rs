mod support;
use support::*;
use weavon_base::{Fuel, hash::Sha256};
use weavon_companion_ipc::{self as ipc, records::MAX_XML};
use weavon_einvoice_eval::*;

fn run(s: &Sample) -> Result<Report<'_>> {
    let job = s.job()?;
    let report = validate(job.request, &job.body, job.meta, u64::MAX, &mut fuel())?;
    report.verify(job.request, s.xml.as_bytes(), &mut fuel())?;
    Ok(report)
}
fn ubl() -> Sample {
    sample(Edition::Cen, Syntax::UblInvoice, 2)
}
#[test]
fn editions_and_both_hybrid_names() -> Result<()> {
    let mut pairs = vec![];
    for edition in [Edition::Cen, Edition::XRechnung] {
        for syntax in [Syntax::UblInvoice, Syntax::UblCreditNote, Syntax::CiiD16B] {
            pairs.push((edition, syntax))
        }
    }
    for p in Profile::ALL {
        for edition in [Edition::FacturX(p), Edition::Zugferd(p)] {
            pairs.push((edition, Syntax::CiiD25A1))
        }
    }
    for (ed, syntax) in pairs {
        let s = sample(ed, syntax, 5);
        let r = run(&s)?;
        assert_eq!(
            r.disposition(),
            Disposition::Accepted,
            "{ed:?} {syntax:?} {r:?}"
        );
        assert_eq!(r.outcomes, [StageOutcome::Passed; 2]);
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].rule_id, "HAS-LINES");
        assert_eq!(r.findings[0].severity, Severity::Info);
        assert_eq!(r.binding.declared_profile, ed.profile());
    }
    Ok(())
}
#[test]
fn xsd_violations() -> Result<()> {
    for (from, to, rule, location) in [
        ("2026-12-20", "2026-02-29", "XSD-TYPE", "/b:IssueDate[1]"),
        ("AB-123", "AX-1234", "length", "/b:InvoiceNumber[1]"),
        ("AB-123", "11-zzz", "pattern", "/b:InvoiceNumber[1]"),
        (
            "0.20",
            "0.123",
            "fractionDigits",
            "/l:InvoiceLine[2]/b:LineExtensionAmount[1]",
        ),
        (
            "0.20",
            "-1",
            "minInclusive",
            "/l:InvoiceLine[2]/b:LineExtensionAmount[1]",
        ),
        (
            "0.10",
            "1234567890",
            "totalDigits",
            "/l:InvoiceLine[1]/b:LineExtensionAmount[1]",
        ),
        (
            "0.10",
            "10000000",
            "maxInclusive",
            "/l:InvoiceLine[1]/b:LineExtensionAmount[1]",
        ),
        (
            "0.10",
            "1.2.3",
            "XSD-TYPE",
            "/l:InvoiceLine[1]/b:LineExtensionAmount[1]",
        ),
        (
            "currencyID=\"EUR\"",
            "currencyID=\"XYZ\"",
            "enumeration",
            "/b:LineExtensionAmount[1]/@currencyID",
        ),
        (
            "currencyID=\"EUR\"",
            "",
            "XSD-REQUIRED",
            "/b:LineExtensionAmount[1]",
        ),
        (
            "currencyID=",
            "legacy='ok' currencyID=",
            "XSD-PROHIBITED",
            "/@legacy",
        ),
        ("row1", "row0", "XSD-TYPE", "/l:InvoiceLine[2]/@id"),
        (
            "<b:IssueDate>2026-12-20</b:IssueDate>",
            "",
            "XSD-MISSING",
            "/r:Invoice[1]",
        ),
        (
            "</b:IssueDate>",
            "</b:IssueDate><b:IssueDate>2024-01-01</b:IssueDate>",
            "XSD-UNEXPECTED",
            "/b:IssueDate[2]",
        ),
    ] {
        let mut s = ubl();
        s.xml = s.xml.replacen(from, to, 1);
        let r = run(&s)?;
        assert_eq!(
            r.outcomes,
            [StageOutcome::Failed, StageOutcome::PrerequisiteFailed],
            "{from} {r:?}"
        );
        assert!(
            r.findings
                .iter()
                .any(|x| x.rule_id == rule && x.location.ends_with(location)),
            "{rule} {r:?}"
        );
    }
    Ok(())
}
#[test]
fn exact_sums_and_rule_precedence() -> Result<()> {
    let mut s = ubl();
    let r = run(&s)?;
    assert_eq!(r.findings.len(), 1);
    assert_eq!(r.disposition(), Disposition::Accepted);
    s.xml = s
        .xml
        .replace("0.30", "0.31")
        .replace("row1", "custom")
        .replacen("EUR", "USD", 1);
    let r = run(&s)?;
    assert_eq!(r.disposition(), Disposition::Rejected);
    assert_eq!(
        r.findings
            .iter()
            .map(|x| x.rule_id.as_str())
            .collect::<Vec<_>>(),
        ["TOTAL", "LINES", "ROW", "HAS-LINES"]
    );
    assert_eq!(r.findings[2].location, "/r:Invoice[1]/l:InvoiceLine[2]");
    Ok(())
}
#[test]
fn override_table_is_scenario_specific() -> Result<()> {
    for (ed, syntax, errors, infos, warnings) in [
        (Edition::XRechnung, Syntax::CiiD16B, 2, 3, 1),
        (Edition::Cen, Syntax::CiiD16B, 2, 1, 3),
        (Edition::XRechnung, Syntax::UblInvoice, 2, 1, 3),
    ] {
        let mut s = sample(ed, syntax, 2);
        s.files[6].1=s.files[6].1.replace("</rule>",r#"<report id="CII-SR-465" flag="warning" test="true()"/><report id="CII-SR-466" flag="warning" test="true()"/><assert id="CII-SR-475" flag="fatal" test="false()"/><report id="CII-SR-476" flag="error" test="true()"/><report id="OTHER" flag="warning" test="true()"/></rule>"#);
        let r = run(&s)?;
        assert_eq!(r.by_severity(Severity::Info).count(), infos);
        assert_eq!(r.by_severity(Severity::Error).count(), errors);
        assert_eq!(r.by_severity(Severity::Warning).count(), warnings);
        if infos == 3 {
            assert_eq!(
                r.by_severity(Severity::Error)
                    .map(|x| x.rule_id.as_str())
                    .collect::<Vec<_>>(),
                ["CII-SR-465", "CII-SR-466"]
            );
            assert_eq!(
                r.by_severity(Severity::Info)
                    .map(|x| x.rule_id.as_str())
                    .collect::<Vec<_>>(),
                ["CII-SR-475", "CII-SR-476", "HAS-LINES"]
            );
        }
    }
    Ok(())
}
#[test]
fn hybrid_profile_cross_check() -> Result<()> {
    for ed in [
        Edition::FacturX(Profile::Minimum),
        Edition::Zugferd(Profile::Minimum),
    ] {
        let mut s = sample(ed, Syntax::CiiD25A1, 2);
        s.xmp = s.xmp.map(|x| x.replace("MINIMUM", "EN 16931"));
        let r = run(&s)?;
        assert_eq!(r.disposition(), Disposition::Rejected);
        assert_eq!(r.findings[0].rule_id, "FX-PROFILE-MISMATCH");
        assert!(r.findings[0].location.ends_with("/b:ID[1]"));
        s.xmp=Some(r#"<meta xmlns:alt="urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#" alt:ConformanceLevel="MINIMUM"/>"#.into());
        assert_eq!(run(&s)?.disposition(), Disposition::Accepted);
        s.xml = s
            .xml
            .replace(Profile::Minimum.guideline(), Profile::Basic.guideline());
        assert_eq!(run(&s)?.findings[0].rule_id, "FX-PROFILE-MISMATCH");
    }
    Ok(())
}
#[test]
fn closure_and_xml_rejections() -> Result<()> {
    for (i, from, to) in [
        (0, "../common/basic.xsd", "https://example.invalid/b.xsd"),
        (0, "../common/basic.xsd", "../../unlisted.xsd"),
        (1, "./types.xsd", "file:///schema.xsd"),
        (4, "money.sch", "http://example.invalid/x"),
        (5, "other.sch", "missing.sch"),
        (5, "other.sch", "%2e%2e/path"),
        (5, "other.sch", "//server/share"),
        (6, "<rule ", "<!DOCTYPE rule><rule "),
    ] {
        let mut s = ubl();
        s.files[i].1 = s.files[i].1.replace(from, to);
        assert_eq!(run(&s).err().map(Error::code), Some("E_XML_UNSAFE"), "{to}");
    }
    for path in [
        "https://example.invalid/schema",
        "file:///abc",
        "missing.xsd",
        "schema/main.xsd",
    ] {
        let mut s = ubl();
        s.xml=s.xml.replace("<r:Invoice ",&format!(r#"<r:Invoice xmlns:x="http://www.w3.org/2001/XMLSchema-instance" x:schemaLocation="urn:x {path}" "#));
        if path == "schema/main.xsd" {
            assert_eq!(run(&s)?.disposition(), Disposition::Accepted)
        } else {
            assert_eq!(run(&s).err().map(Error::code), Some("E_XML_UNSAFE"))
        }
    }
    let s = ubl();
    let j = s.job()?;
    for mut f in [
        Fuel::new(1, 999999, 64),
        Fuel::new(999999, 3, 64),
        Fuel::new(999999, 999999, 2),
    ] {
        assert_eq!(
            validate(j.request, &j.body, j.meta, u64::MAX, &mut f)
                .err()
                .map(Error::code),
            Some("E_XML_UNSAFE")
        );
        assert_eq!(f.depth(), 0);
    }
    Ok(())
}
#[test]
fn ipc_round_trip_and_corruption() -> Result<()> {
    let s = ubl();
    let mut j = s.job()?;
    let d = j.request.descriptor.ipc;
    let grant = d.body_grant(u64::MAX)?;
    assert_eq!(grant, MAX_XML + j.meta.closure_bytes);
    let header = format!(
        r#"{{"t":"job","id":1,"op":"invoice.xml","schema":1,"max_out":8192,"bytes":67108864,"steps":100000000,"depth":64,"ms":2000,"meta":{{"closure_bytes":{},"closure_sha256":"{}","scenario":"cen"}}}}"#,
        j.meta.closure_bytes, j.meta.closure_sha256
    );
    let wire = ipc::encode_frame(header.as_bytes(), &j.body, grant, &mut fuel())?;
    let frame = ipc::decode_frame(&wire, grant, &mut fuel())?;
    use ipc::protocol::{
        Identity, Installation, JobMeta, Message, Operation, Peer, Sender, Session,
    };
    let signed = Identity {
        peer: Peer::Press,
        version: "0.4.0",
        generation: 1,
        executable_sha256: j.request.engine_build,
    };
    let mut session = Session::new(
        "0.4.0",
        signed,
        &[Operation::InvoiceXml],
        Installation {
            actual: signed,
            signature_valid: true,
            revoked: false,
            host_version_supported: true,
        },
    )?;
    for (sender, handshake) in [
        (
            Sender::Host,
            r#"{"t":"hello","protocol":"companion-ipc-v1","core":"0.4.0","ops":{"invoice.xml":1}}"#,
        ),
        (
            Sender::Companion,
            r#"{"t":"ready","protocol":"companion-ipc-v1","name":"press","version":"0.4.0","ops":{"invoice.xml":1}}"#,
        ),
    ] {
        let bytes = ipc::encode_frame(handshake.as_bytes(), &[], 0, &mut fuel())?;
        session.accept(sender, &ipc::decode_frame(&bytes, 0, &mut fuel())?)?;
    }
    let Message::Job {
        meta: JobMeta::InvoiceXml(meta),
        ..
    } = session.accept(Sender::Host, &frame)?
    else {
        return Err(Error::Mismatch);
    };
    assert_eq!(meta, j.meta);
    assert_eq!(frame.body(), j.body);
    assert_eq!(
        validate(j.request, frame.body(), meta, grant, &mut fuel())?.disposition(),
        Disposition::Accepted
    );
    assert_eq!(
        validate(
            j.request,
            &j.body,
            j.meta,
            j.body.len() as u64 - 1,
            &mut fuel()
        )
        .err(),
        Some(Error::Ipc(ipc::Error::BodyLimit))
    );
    let mut wrong = j.meta;
    wrong.closure_bytes += 1;
    assert_eq!(
        validate(j.request, &j.body, wrong, grant, &mut fuel()).err(),
        Some(Error::Ipc(ipc::Error::DescriptorMismatch))
    );
    wrong = j.meta;
    wrong.closure_sha256 = Sha256::digest(b"wrong");
    assert_eq!(
        validate(j.request, &j.body, wrong, grant, &mut fuel()).err(),
        Some(Error::Ipc(ipc::Error::DescriptorMismatch))
    );
    let start = s.xml.len();
    j.body[start + 36] ^= 1;
    assert_eq!(
        validate(j.request, &j.body, j.meta, grant, &mut fuel()).err(),
        Some(Error::Ipc(ipc::Error::DigestMismatch))
    );
    j.body[start + 36] ^= 1;
    let n = u32::from_le_bytes(
        j.body[start + 32..start + 36]
            .try_into()
            .map_err(|_| Error::Mismatch)?,
    ) as usize;
    j.body.copy_within(start..start + 32, start + 36 + n);
    assert_eq!(
        validate(j.request, &j.body, j.meta, grant, &mut fuel()).err(),
        Some(Error::Ipc(ipc::Error::DuplicateKey))
    );
    j.body.resize(grant as usize + 1, 0);
    assert_eq!(
        validate(j.request, &j.body, j.meta, u64::MAX, &mut fuel()).err(),
        Some(Error::Ipc(ipc::Error::BodyLimit))
    );
    Ok(())
}

#[test]
fn complex_extension_choice_all_and_datatypes() -> Result<()> {
    let mut s = ubl();
    s.files[0].1=s.files[0].1.replace(r#"<xs:element name="Invoice"><xs:complexType><xs:sequence>"#,r#"
    <xs:complexType name="Header"><xs:sequence><xs:element ref="b:CustomizationID"/>
    <xs:element name="Terms"><xs:complexType><xs:all>
    <xs:element name="Paid" type="xs:boolean"/><xs:element name="Copy" type="xs:base64Binary"/>
    <xs:element name="Note" minOccurs="0" type="xs:normalizedString"/>
    </xs:all></xs:complexType></xs:element>
    <xs:choice minOccurs="1" maxOccurs="2"><xs:element name="Days" type="xs:integer"/><xs:element name="Due" type="xs:date"/></xs:choice>
    </xs:sequence><xs:attribute name="optional" type="xs:string" use="optional"/></xs:complexType>
    <xs:element name="Invoice"><xs:complexType><xs:complexContent><xs:extension base="r:Header"><xs:sequence>"#)
        .replace(r#"<xs:element ref="b:CustomizationID"/><xs:element ref="b:IssueDate"/>"#,r#"<xs:element ref="b:IssueDate"/>"#)
        .replace("</xs:sequence></xs:complexType></xs:element></xs:schema>","</xs:sequence></xs:extension></xs:complexContent></xs:complexType></xs:element></xs:schema>");
    s.xml=s.xml.replace("<r:Invoice ","<r:Invoice optional='yes' ").replace("<b:IssueDate>","<r:Terms><r:Copy>YQ==</r:Copy><r:Note>ok</r:Note><r:Paid>1</r:Paid></r:Terms><r:Days>14</r:Days><r:Due>2028-02-29</r:Due><b:IssueDate>");
    let valid = s.xml.clone();
    let r = run(&s)?;
    assert_eq!(r.disposition(), Disposition::Accepted, "{r:?}");
    for (from, to, rule) in [
        ("YQ==", "Y!==", "XSD-TYPE"),
        ("YQ==", "YR==", "XSD-TYPE"),
        (">1<", ">yes<", "XSD-TYPE"),
        (">14<", ">1.4<", "XSD-TYPE"),
        ("<r:Paid>1</r:Paid>", "", "XSD-MISSING"),
        ("</r:Due>", "</r:Due><r:Days>7</r:Days>", "XSD-UNEXPECTED"),
        (
            "<r:Days>14</r:Days><r:Due>2028-02-29</r:Due>",
            "",
            "XSD-MISSING",
        ),
    ] {
        s.xml = valid.replace(from, to);
        let r = run(&s)?;
        assert!(r.findings.iter().any(|x| x.rule_id == rule), "{from} {r:?}");
    }
    Ok(())
}
#[test]
fn multiple_phases_guard_stage_order_and_diagnostics() -> Result<()> {
    let mut s = ubl();
    s.files[4].1 = s.files[4].1.replace(
        "<include ",
        r#"<phase id="more"><active pattern="inactive"/></phase><include "#,
    );
    let mut j = s.job()?;
    j.request.descriptor.stages = &[
        Stage::Xsd("schema/main.xsd"),
        Stage::Schematron {
            member: "rules/main.sch",
            phase: "#DEFAULT",
        },
        Stage::Schematron {
            member: "rules/main.sch",
            phase: "more",
        },
    ];
    let mut r = validate(j.request, &j.body, j.meta, u64::MAX, &mut fuel())?;
    r.verify(j.request, s.xml.as_bytes(), &mut fuel())?;
    assert_eq!(
        r.outcomes,
        [
            StageOutcome::Passed,
            StageOutcome::Passed,
            StageOutcome::Failed
        ]
    );
    assert_eq!(r.findings[0].rule_id, "HAS-LINES");
    assert!(
        r.findings[1..]
            .iter()
            .all(|x| x.stage == 2 && x.rule_id == "DISABLED")
    );
    r.outcomes.pop();
    assert_eq!(
        r.verify(j.request, s.xml.as_bytes(), &mut fuel()),
        Err(Error::Mismatch)
    );
    Ok(())
}
#[test]
fn no_silent_pass_on_unhandled_rules_or_missing_members() {
    for (index, from, to, expected) in [
        (5, "sum($amounts)", "mystery($amounts)", Error::XPath),
        (
            5,
            "sum($amounts)",
            "document('https://example.invalid')",
            Error::UnsafeXml,
        ),
        (5, "sum($amounts)", "1 div 0", Error::Arithmetic),
        (
            4,
            "flag=\"info\"",
            "flag=\"unclassified\"",
            Error::Schematron,
        ),
        (
            4,
            "phase id=\"invoice\"",
            "phase id=\"wrong\"",
            Error::Schematron,
        ),
        (2, "xs:totalDigits", "xs:unknown", Error::Schema),
        (0, "../common/basic.xsd", "missing", Error::UnsafeXml),
    ] {
        let mut s = ubl();
        s.files[index].1 = s.files[index].1.replace(from, to);
        assert_eq!(run(&s).err(), Some(expected), "{from}");
        assert_eq!(expected.disposition(), Disposition::Incomplete);
    }
}
#[test]
fn issuer_metadata_and_pins() {
    let xr = Edition::XRechnung.metadata();
    assert_eq!(xr.cen_version, Some("1.3.16"));
    assert_eq!(xr.rules, Some("xrechnung-schematron 2.6.0"));
    assert_eq!(xr.oracle, Some("KoSIT 1.6.3"));
    assert_eq!(Edition::Cen.metadata().cen_version, Some("1.3.17"));
    for p in Profile::ALL {
        for e in [Edition::FacturX(p), Edition::Zugferd(p)] {
            let m = e.metadata();
            assert_eq!(
                (m.published_date, m.applies_from),
                ("2026-12-08", "2027-01-04")
            );
            let mut s = sample(e, Syntax::CiiD25A1, 1);
            s.syntax = Syntax::CiiD16B;
            assert_eq!(run(&s).err(), Some(Error::Mismatch));
        }
    }
}
#[test]
fn metering_is_repeatable_and_exhaustion_is_terminal() -> Result<()> {
    let s = ubl();
    let j = s.job()?;
    let mut f = fuel();
    let expected = validate(j.request, &j.body, j.meta, u64::MAX, &mut f)?;
    let bytes = fuel().bytes_left() - f.bytes_left();
    let steps = fuel().steps_left() - f.steps_left();
    let mut exact = Fuel::new(bytes, steps, 64);
    assert_eq!(
        validate(j.request, &j.body, j.meta, u64::MAX, &mut exact)?,
        expected
    );
    assert_eq!((exact.depth(), exact.steps_left()), (0, 0));
    let mut low = Fuel::new(bytes, steps - 1, 64);
    assert_eq!(
        validate(j.request, &j.body, j.meta, u64::MAX, &mut low)
            .err()
            .map(Error::code),
        Some("E_XML_UNSAFE")
    );
    assert_eq!(low.depth(), 0);
    Ok(())
}

#[test]
fn timezone_dates_compare_at_midnight() -> Result<()> {
    let mut s = ubl();
    s.files[6].1=s.files[6].1.replace("</rule>",r#"<assert id="UTC" test="xs:date('2028-03-01+14:00') lt xs:date('2028-02-29-12:00') and xs:date('2027-01-01Z') eq xs:date('2027-01-01+00:00')"/></rule>"#);
    let r = run(&s)?;
    assert_eq!(r.disposition(), Disposition::Accepted, "{:?}", r.findings);
    Ok(())
}
#[test]
fn long_valid_decimal_is_a_facet_violation() -> Result<()> {
    let mut s = ubl();
    s.xml = s
        .xml
        .replace("0.20", "99999999999999999999999999999999999999999999999");
    let r = run(&s)?;
    assert_eq!(
        r.findings
            .iter()
            .map(|x| x.rule_id.as_str())
            .collect::<Vec<_>>(),
        ["totalDigits", "maxInclusive"]
    );
    Ok(())
}

#[test]
fn hybrid_pairs_are_not_interchangeable() -> Result<()> {
    let mut pins = Vec::new();
    for profile in Profile::ALL {
        let s = sample(Edition::FacturX(profile), Syntax::CiiD25A1, 2);
        let pin = s.job()?.meta.closure_sha256;
        assert!(!pins.contains(&pin));
        pins.push(pin);
    }
    let other = sample(Edition::FacturX(Profile::Basic), Syntax::CiiD25A1, 2);
    for (index, rule) in [(1, "enumeration"), (5, "GUIDELINE")] {
        let mut s = sample(Edition::FacturX(Profile::Extended), Syntax::CiiD25A1, 2);
        s.files[index] = other.files[index].clone();
        let r = run(&s)?;
        assert_eq!(r.disposition(), Disposition::Rejected);
        assert_eq!(r.findings[0].rule_id, rule);
    }
    Ok(())
}

#[test]
fn information_alone_never_rejects() -> Result<()> {
    let mut s = sample(Edition::XRechnung, Syntax::CiiD16B, 2);
    s.files[6].1 = s.files[6].1.replace(
        "</rule>",
        r#"<report id="CII-SR-475" test="true()" flag="fatal">Read this.</report></rule>"#,
    );
    let r = run(&s)?;
    assert_eq!(r.disposition(), Disposition::Accepted);
    assert_eq!(r.by_severity(Severity::Info).count(), 2);
    assert_eq!(r.findings[0].message, "Read this.");
    Ok(())
}

#[test]
fn cycles_and_expression_depth_stop_with_balanced_fuel() -> Result<()> {
    for (index, old, new) in [
        (4, "money.sch", "main.sch".to_owned()),
        (
            5,
            "sum($amounts)",
            format!("{}1{}", "(".repeat(100), ")".repeat(100)),
        ),
        (5, "sum($amounts)", "1+".repeat(80) + "1"),
    ] {
        let mut s = ubl();
        s.files[index].1 = s.files[index].1.replace(old, &new);
        let j = s.job()?;
        let mut f = fuel();
        assert_eq!(
            validate(j.request, &j.body, j.meta, u64::MAX, &mut f)
                .err()
                .map(Error::code),
            Some("E_XML_UNSAFE")
        );
        assert_eq!(f.depth(), 0);
    }
    Ok(())
}

#[test]
fn default_namespace_findings_identify_the_actual_node() -> Result<()> {
    let mut s = ubl();
    s.xml = s
        .xml
        .replace("r:Invoice", "Invoice")
        .replace("xmlns:r=", "xmlns=")
        .replace("0.30", "0.31");
    let r = run(&s)?;
    assert_eq!(r.findings[0].rule_id, "TOTAL");
    assert_eq!(
        r.findings[0].location,
        format!(
            "/*[local-name()='Invoice' and namespace-uri()='{}'][1]",
            descriptor::UBL
        )
    );
    Ok(())
}

#[test]
fn xpath_one_converts_node_sets_in_scalar_contexts() -> Result<()> {
    let mut s = ubl();
    s.files[4].1 = s.files[4].1.replace("xslt2", "xslt");
    s.files[6].1=s.files[6].1.replace("</rule>",r#"<assert id="LEGACY" test="string(line:InvoiceLine/@id) = 'row0' and line:InvoiceLine = true() and a:Missing = false() and '10' &gt; '2' and number(line:InvoiceLine/a:LineExtensionAmount)=0.1"/></rule>"#);
    let r = run(&s)?;
    assert_eq!(r.disposition(), Disposition::Accepted, "{r:?}");
    Ok(())
}
