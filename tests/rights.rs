use citation_loom::{
    ingest::{parse, Capture},
    model::{License, Operation, Provider, TextKind},
};

fn input(license: &str) -> String {
    format!(
        r#"
<article xmlns:xlink="http://www.w3.org/1999/xlink">
  <front><article-meta>
    <article-id pub-id-type="pmcid">PMC1234</article-id>
    <title-group><article-title>License fixture</article-title></title-group>
    <abstract><p>Abstract paragraph.</p></abstract>
    <permissions><license xlink:href="{license}"/></permissions>
  </article-meta></front>
  <body>
    <sec>
      <p>Ordinary prose with <italic>emphasis</italic>.</p>
      <fig><caption><p>Third party figure caption.</p></caption></fig>
      <p>Do not copy the <inline-graphic xlink:href="other.svg"/> inline asset.</p>
      <p>Do not copy the <disp-quote><p>quoted text.</p></disp-quote></p>
      <sec><permissions><license license-type="restricted"/></permissions><p>Separately restricted prose.</p></sec>
      <p>More original prose.</p>
    </sec>
  </body>
</article>"#
    )
}

fn capture(licensed_body: bool) -> Capture<'static> {
    Capture {
        provider: Provider::Pmc,
        observed: "2026-12-23".parse().unwrap(),
        source: "https://pmc.ncbi.nlm.nih.gov/api/oai/v1/mh/",
        subject: None,
        published_timeline: false,
        licensed_body,
    }
}

#[test]
fn licensed_body_is_opt_in_and_excludes_third_party_material() {
    let xml = input("https://creativecommons.org/licenses/by/4.0/");
    let abstract_only = parse(xml.as_bytes(), &capture(false))
        .unwrap()
        .events
        .pop()
        .unwrap();
    let full = parse(xml.as_bytes(), &capture(true))
        .unwrap()
        .events
        .pop()
        .unwrap();
    let Operation::Upsert(abstract_only) = abstract_only.operation else {
        panic!("missing record");
    };
    let Operation::Upsert(full) = full.operation else {
        panic!("missing record");
    };
    assert_eq!(abstract_only.text.unwrap().kind, TextKind::Abstract);
    let text = full.text.unwrap();
    assert_eq!(text.kind, TextKind::FullText);
    assert_eq!(text.license, License::CcBy4);
    assert_eq!(
        text.text,
        "Ordinary prose with emphasis.\n\nMore original prose."
    );
}

#[test]
fn unapproved_licenses_and_other_providers_cannot_add_body_text() {
    let xml = input("https://creativecommons.org/licenses/by-nc/4.0/");
    let event = parse(xml.as_bytes(), &capture(true))
        .unwrap()
        .events
        .pop()
        .unwrap();
    let Operation::Upsert(record) = event.operation else {
        panic!("missing record");
    };
    assert!(record.text.is_none());
    assert!(parse(
        b"{}",
        &Capture {
            provider: Provider::Openalex,
            ..capture(true)
        }
    )
    .is_err());
}

#[test]
fn efetch_machine_readable_license_requires_consistent_article_permissions() {
    let source = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi?db=pmc&id=1234";
    let blank = input("https://creativecommons.org/licenses/by/4.0/");
    let xml = blank.replace(
        r#"<license xlink:href="https://creativecommons.org/licenses/by/4.0/"/>"#,
        r#"<license xmlns:ali="http://www.niso.org/schemas/ali/1.0/"><ali:license_ref>https://creativecommons.org/licenses/by/4.0/</ali:license_ref></license>"#,
    );
    let capture = Capture {
        source,
        ..capture(false)
    };
    let extract = |payload: &str| {
        let event = parse(payload.as_bytes(), &capture)
            .unwrap()
            .events
            .pop()
            .unwrap();
        let Operation::Upsert(record) = event.operation else {
            panic!("missing record");
        };
        record.text
    };
    assert_eq!(extract(&xml).unwrap().license, License::CcBy4);
    let conflict = xml.replace(
        "</permissions>",
        r#"<license xlink:href="https://creativecommons.org/licenses/by-nc/4.0/"/></permissions>"#,
    );
    assert!(extract(&conflict).is_none());
}
