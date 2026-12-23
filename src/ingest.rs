use crate::model::*;
use chrono::Datelike;
use quick_xml::{events::Event as XmlEvent, Reader};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug)]
pub struct Capture<'a> {
    pub provider: Provider,
    pub source: &'a str,
    pub observed: Date,
    pub subject: Option<&'a str>,
    pub published_timeline: bool,
    pub licensed_body: bool,
}

#[derive(Serialize)]
pub struct Parsed {
    pub events: Vec<Event>,
    pub skipped: usize,
    pub cursor: Option<String>,
    pub input_records: usize,
}

fn unique<T: Ord>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    items
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn string(value: &Value) -> Option<String> {
    let s = value.as_str()?.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn first(value: &Value) -> Option<String> {
    array(value).iter().find_map(string)
}

fn dates(parts: &Value) -> (Option<Date>, Option<u16>) {
    let Some(row) = array(&parts["date-parts"])
        .first()
        .and_then(Value::as_array)
    else {
        return (None, None);
    };
    let get = |i| row.get(i).and_then(Value::as_u64);
    let year = get(0)
        .and_then(|y| u16::try_from(y).ok())
        .filter(|y| (1..=9_999).contains(y));
    let exact = year.and_then(|y| {
        Date::from_ymd_opt(y.into(), get(1)?.try_into().ok()?, get(2)?.try_into().ok()?)
    });
    (exact, year)
}

fn work_kind(value: Option<&str>) -> WorkKind {
    match value {
        Some("journal-article" | "article" | "review") => WorkKind::Article,
        Some("posted-content" | "preprint") => WorkKind::Preprint,
        Some("erratum" | "correction") => WorkKind::Correction,
        Some("retraction") => WorkKind::Retraction,
        _ => WorkKind::Other,
    }
}

fn parse_license(url: &str) -> Option<License> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !matches!(
            parsed.host_str(),
            Some("creativecommons.org" | "www.creativecommons.org")
        )
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    match parsed.path().trim_matches('/') {
        "publicdomain/zero/1.0" => Some(License::Cc0),
        "publicdomain/mark/1.0" => Some(License::PublicDomain),
        "licenses/by/4.0" => Some(License::CcBy4),
        "licenses/by-sa/4.0" => Some(License::CcBySa4),
        _ => None,
    }
}

fn empty_record(title: String, kind: WorkKind) -> Record {
    Record {
        title,
        kind,
        variants: Vec::new(),
        aliases: Vec::new(),
        authors: Vec::new(),
        venue: None,
        venue_id: None,
        subject: None,
        published: None,
        published_year: None,
        retracted: false,
        access: None,
        text: None,
        references: None,
        relations: Vec::new(),
    }
}

fn event(capture: &Capture<'_>, hash: &str, key: String, record: Record) -> Event {
    let timeline = capture
        .published_timeline
        .then_some(record.published)
        .flatten()
        .filter(|d| *d <= capture.observed);
    Event {
        schema: SCHEMA,
        key,
        receipt: Receipt {
            provider: capture.provider,
            source: capture.source.into(),
            raw_sha256: hash.into(),
            observed_at: capture.observed,
            effective_at: timeline.or(Some(capture.observed)),
            date_basis: if timeline.is_some() {
                DateBasis::PublishedNotice
            } else {
                DateBasis::Observed
            },
        },
        operation: Operation::Upsert(Box::new(record)),
    }
}

fn crossref(v: &Value) -> Option<(String, Record)> {
    let key = doi_id(v["DOI"].as_str()?)?;
    let title = first(&v["title"])?;
    let mut r = empty_record(title, work_kind(v["type"].as_str()));
    r.variants = unique(
        array(&v["subtitle"])
            .iter()
            .chain(array(&v["original-title"]))
            .filter_map(string)
            .take(16),
    );
    r.venue = first(&v["container-title"]);
    r.venue_id = first(&v["ISSN"]).map(|id| format!("issn:{id}"));
    r.subject = first(&v["subject"]);
    let published = [
        &v["published"],
        &v["published-online"],
        &v["published-print"],
        &v["issued"],
    ];
    (r.published, r.published_year) = published
        .into_iter()
        .map(dates)
        .find(|(_, y)| y.is_some())
        .unwrap_or_default();
    r.authors = array(&v["author"])
        .iter()
        .filter_map(|a| {
            let name = string(&a["name"]).unwrap_or_else(|| {
                [string(&a["given"]), string(&a["family"])]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            (!name.is_empty()).then(|| Author {
                name,
                id: string(&a["ORCID"]),
            })
        })
        .take(512)
        .collect();
    if let Some(references) = v["reference"].as_array() {
        r.references = Some(unique(
            references
                .iter()
                .filter_map(|r| doi_id(r["DOI"].as_str()?))
                .take(4_096),
        ));
    }
    for change in array(&v["update-to"]) {
        let kind = match change["type"].as_str() {
            Some("correction" | "erratum" | "corrigendum" | "addendum" | "clarification") => {
                r.kind = WorkKind::Correction;
                RelationKind::Corrects
            }
            Some("retraction" | "withdrawal" | "removal") => {
                r.kind = WorkKind::Retraction;
                RelationKind::Retracts
            }
            Some("new_version" | "replacement" | "update") => RelationKind::Replaces,
            _ => continue,
        };
        if let Some(target) = change["DOI"].as_str().and_then(doi_id) {
            r.relations.push(Relation { kind, target });
        }
    }
    for (name, kind) in [
        ("is-preprint-of", RelationKind::PreprintOf),
        ("is-version-of", RelationKind::Replaces),
    ] {
        for rel in array(&v["relation"][name]) {
            if rel["id-type"] == "doi" {
                if let Some(target) = rel["id"].as_str().and_then(doi_id) {
                    r.relations.push(Relation { kind, target });
                }
            }
        }
    }
    r.relations = unique(r.relations.into_iter().take(64));
    if let Some(id) = key.strip_prefix("doi:10.48550/arxiv.").and_then(arxiv_id) {
        r.aliases.push(id);
        r.kind = WorkKind::Preprint;
    }
    // Crossref license pointers may describe TDM or accepted manuscripts. Keep them out of the OA
    // decision unless they explicitly license the version of record with an allowlisted license.
    r.access = array(&v["license"]).iter().find_map(|license| {
        if license["content-version"] != "vor" || license["delay-in-days"].as_u64() != Some(0) {
            return None;
        }
        Some(Access {
            landing: identity_url(&key)?,
            pdf: None,
            license: Some(parse_license(license["URL"].as_str()?)?),
        })
    });
    Some((key, r))
}

fn openalex_id(value: &str) -> Option<String> {
    let tail = value.strip_prefix("https://openalex.org/").unwrap_or(value);
    canonical_id(&format!("openalex:{tail}"))
}

fn openalex(v: &Value) -> Option<(String, Record)> {
    let key = openalex_id(v["id"].as_str()?)?;
    let mut r = empty_record(
        string(&v["display_name"]).or_else(|| string(&v["title"]))?,
        work_kind(v["type"].as_str()),
    );
    r.published = v["publication_date"].as_str().and_then(|d| d.parse().ok());
    r.published_year = v["publication_year"]
        .as_u64()
        .and_then(|y| u16::try_from(y).ok())
        .or_else(|| r.published.map(|d: Date| d.year() as u16));
    r.subject = string(&v["primary_topic"]["field"]["display_name"]);
    r.retracted = v["is_retracted"].as_bool().unwrap_or(false);
    let source = &v["primary_location"]["source"];
    r.venue = string(&source["display_name"]);
    r.venue_id = string(&source["issn_l"])
        .map(|s| format!("issn:{s}"))
        .or_else(|| string(&source["id"]));
    r.authors = array(&v["authorships"])
        .iter()
        .filter_map(|a| {
            Some(Author {
                name: string(&a["author"]["display_name"])?,
                id: string(&a["author"]["orcid"]).or_else(|| string(&a["author"]["id"])),
            })
        })
        .take(512)
        .collect();
    if let Some(doi) = v["doi"].as_str().and_then(doi_id) {
        r.aliases.push(doi);
    }
    if let Some(id) = v["ids"]["arxiv"].as_str().and_then(arxiv_id) {
        r.aliases.push(id);
    }
    if let Some(id) = v["ids"]["pmcid"]
        .as_str()
        .and_then(|s| s.split('/').filter(|s| !s.is_empty()).next_back())
        .and_then(|s| canonical_id(&format!("pmc:{s}")))
    {
        r.aliases.push(id);
    }
    r.references = v["referenced_works"].as_array().map(|refs| {
        unique(
            refs.iter()
                .filter_map(|t| openalex_id(t.as_str()?))
                .take(4_096),
        )
    });
    if v["open_access"]["is_oa"].as_bool() == Some(true) {
        let place = &v["best_oa_location"];
        let license = match place["license"].as_str() {
            Some("cc0") => Some(License::Cc0),
            // OpenAlex codes commonly omit a version. A code alone cannot qualify a PDF.
            Some("cc-by-4.0") => Some(License::CcBy4),
            Some("cc-by-sa-4.0") => Some(License::CcBySa4),
            _ => None,
        };
        if let Some(landing) = string(&place["landing_page_url"]).filter(|u| https_url(u)) {
            r.access = Some(Access {
                landing,
                pdf: license.and_then(|_| string(&place["pdf_url"]).filter(|u| https_url(u))),
                license,
            });
        }
    }
    Some((key, r))
}

#[derive(Default)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn child(&self, tag: &str) -> Option<&Node> {
        self.children.iter().find(|n| n.name == tag)
    }
    fn nested(&self, path: &[&str]) -> Option<&Node> {
        path.iter().try_fold(self, |node, name| node.child(name))
    }
    fn list<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |n| n.name == name)
    }
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
    fn value(&self) -> String {
        self.text.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

fn xml(raw: &[u8]) -> Result<Node> {
    let mut reader = Reader::from_reader(raw);
    let mut stack = vec![Node::default()];
    let err = |e: &dyn std::fmt::Display| Error::Invalid(format!("XML: {e}"));
    let mut seen = 0;
    loop {
        let token = reader.read_event().map_err(|e| err(&e))?;
        match token {
            XmlEvent::Start(ref e) | XmlEvent::Empty(ref e) => {
                seen += 1;
                if stack.len() >= 64 || seen > 200_000 {
                    return Err(Error::Invalid("XML structural limit reached".into()));
                }
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                let mut node = Node {
                    name,
                    ..Node::default()
                };
                for attr in e.attributes() {
                    let attr = attr.map_err(|e| err(&e))?;
                    node.attrs.push((
                        String::from_utf8_lossy(attr.key.as_ref()).into_owned(),
                        attr.decode_and_unescape_value(reader.decoder())
                            .map_err(|e| err(&e))?
                            .into_owned(),
                    ));
                }
                if matches!(token, XmlEvent::Empty(_)) {
                    stack.last_mut().expect("XML root").children.push(node);
                } else {
                    stack.push(node);
                }
            }
            XmlEvent::End(_) => {
                if stack.len() < 2 {
                    return Err(Error::Invalid("unexpected XML close".into()));
                }
                let child = stack.pop().expect("open XML element");
                let parent = stack.last_mut().expect("XML parent");
                if child.text.len() + parent.text.len() <= MAX_PAGE_BYTES {
                    parent.text.push_str(&child.text);
                }
                parent.children.push(child);
            }
            XmlEvent::Text(e) => stack
                .last_mut()
                .expect("XML root")
                .text
                .push_str(&e.xml_content().map_err(|e| err(&e))?),
            XmlEvent::CData(e) => stack
                .last_mut()
                .expect("XML root")
                .text
                .push_str(&e.decode().map_err(|e| err(&e))?),
            XmlEvent::GeneralRef(e) => {
                let name = e.decode().map_err(|e| err(&e))?;
                let ch = match name.as_ref() {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "apos" => '\'',
                    "quot" => '"',
                    _ => match e.resolve_char_ref().map_err(|e| err(&e))? {
                        Some(ch) => ch,
                        None => continue,
                    },
                };
                stack.last_mut().expect("XML root").text.push(ch);
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return Err(Error::Invalid("truncated XML".into()));
    }
    Ok(stack.pop().expect("XML root"))
}

fn xml_date(value: &str) -> Option<Date> {
    value.get(..10)?.parse().ok()
}

fn arxiv(root: &Node) -> Vec<(String, Record)> {
    root.list("feed")
        .flat_map(|feed| feed.list("entry"))
        .filter_map(|node| {
            let id = arxiv_id(&node.child("id")?.value())?;
            let mut r = empty_record(node.child("title")?.value(), WorkKind::Preprint);
            r.authors = node
                .list("author")
                .filter_map(|node| {
                    Some(Author {
                        name: node.child("name")?.value(),
                        id: None,
                    })
                })
                .collect();
            r.published = node
                .child("updated")
                .or_else(|| node.child("published"))
                .and_then(|p| xml_date(&p.value()));
            r.published_year = r.published.map(|d| d.year() as u16);
            r.subject = node
                .child("primary_category")
                .and_then(|c| c.attr("term"))
                .map(str::to_owned);
            r.venue = Some("arXiv".into());
            if let Some(doi) = node.child("doi").and_then(|d| doi_id(&d.value())) {
                r.relations.push(Relation {
                    kind: RelationKind::PreprintOf,
                    target: doi,
                });
            }
            let license = node
                .child("license")
                .and_then(|l| parse_license(&l.value()));
            let landing = identity_url(&id)?;
            r.access = Some(Access {
                landing,
                pdf: license.map(|_| {
                    format!(
                        "https://arxiv.org/pdf/{}",
                        id.strip_prefix("arxiv:").expect("canonical arXiv ID")
                    )
                }),
                license,
            });
            Some((id, r))
        })
        .collect()
}

fn pmc_license(node: &Node) -> Option<License> {
    let permission = node.child("permissions")?;
    let mut approved = None;
    for license in permission.list("license") {
        let declared = license
            .attr("xlink:href")
            .or_else(|| license.attr("href"))
            .or_else(|| {
                license
                    .child("license-p")?
                    .child("ext-link")?
                    .attr("xlink:href")
            });
        let machine_readable = license.child("license_ref").map(Node::value);
        let mut evidence = declared
            .into_iter()
            .chain(machine_readable.as_deref())
            .peekable();
        // An unrecognized or contradictory assertion must not silently fall back.
        evidence.peek()?;
        for uri in evidence {
            let candidate = parse_license(uri)?;
            if approved.is_some_and(|current| current != candidate) {
                return None;
            }
            approved = Some(candidate);
        }
    }
    approved
}

fn restricted_text(node: &Node) -> bool {
    matches!(
        node.name.as_str(),
        "fig"
            | "fig-group"
            | "table-wrap"
            | "table-wrap-group"
            | "supplementary-material"
            | "inline-supplementary-material"
            | "media"
            | "boxed-text"
            | "disp-quote"
            | "attrib"
            | "permissions"
            | "license"
            | "ref-list"
            | "ack"
            | "graphic"
            | "inline-graphic"
    )
}

fn contains_restricted_text(node: &Node) -> bool {
    restricted_text(node) || node.children.iter().any(contains_restricted_text)
}

fn paragraphs(node: &Node, out: &mut Vec<String>) {
    if restricted_text(node)
        || node
            .children
            .iter()
            .any(|child| matches!(child.name.as_str(), "permissions" | "license" | "attrib"))
    {
        return;
    }
    if node.name == "p" {
        if !contains_restricted_text(node) {
            let value = node.value();
            if !value.is_empty() {
                out.push(value);
            }
        }
    } else {
        for child in &node.children {
            paragraphs(child, out);
        }
    }
}

fn licensed_passages(
    node: Option<&Node>,
    kind: TextKind,
    license: License,
    source: &str,
) -> Option<LicensedText> {
    let mut parts = Vec::new();
    paragraphs(node?, &mut parts);
    let text = parts.join("\n\n");
    (!text.is_empty() && text.len() <= 128 * 1024).then(|| LicensedText {
        kind,
        license,
        text,
        source: source.into(),
    })
}

fn pmc(root: &Node, capture: &Capture<'_>) -> Vec<(String, Record)> {
    fn article_nodes<'a>(node: &'a Node, items: &mut Vec<&'a Node>) {
        if node.name == "article" {
            items.push(node);
        } else {
            for child in &node.children {
                article_nodes(child, items);
            }
        }
    }
    let mut items = Vec::new();
    article_nodes(root, &mut items);
    items
        .into_iter()
        .filter_map(|article| {
            let front = article.child("front")?;
            let meta = front.child("article-meta")?;
            let raw_id = meta
                .list("article-id")
                .find(|id| matches!(id.attr("pub-id-type"), Some("pmc" | "pmcid")))?
                .value();
            let key = canonical_id(&format!("pmc:PMC{}", raw_id.trim_start_matches("PMC")))?;
            let mut r = empty_record(
                meta.nested(&["title-group", "article-title"])?.value(),
                match article.attr("article-type") {
                    Some("correction" | "ex-correction") => WorkKind::Correction,
                    Some("retraction") => WorkKind::Retraction,
                    _ => WorkKind::Article,
                },
            );
            r.venue = front
                .nested(&["journal-meta", "journal-title-group", "journal-title"])
                .map(Node::value);
            r.venue_id = front
                .nested(&["journal-meta", "issn"])
                .map(|x| format!("issn:{}", x.value()));
            if let Some(doi) = meta
                .list("article-id")
                .find(|id| id.attr("pub-id-type") == Some("doi"))
                .and_then(|id| doi_id(&id.value()))
            {
                r.aliases.push(doi);
            }
            let dates = meta
                .list("pub-date")
                .filter_map(|date| {
                    let year = date.child("year")?.value().parse::<u16>().ok()?;
                    let exact = (|| {
                        Date::from_ymd_opt(
                            i32::from(year),
                            date.child("month")?.value().parse().ok()?,
                            date.child("day")?.value().parse().ok()?,
                        )
                    })();
                    Some((exact, year))
                })
                .min_by_key(|(d, y)| (*y, d.is_none(), *d));
            if let Some((d, y)) = dates {
                r.published = d;
                r.published_year = Some(y);
            }
            r.authors = meta
                .list("contrib-group")
                .flat_map(|g| g.list("contrib"))
                .filter(|c| c.attr("contrib-type") == Some("author"))
                .filter_map(|c| {
                    let author = c.child("name")?;
                    let name = [author.child("given-names"), author.child("surname")]
                        .into_iter()
                        .flatten()
                        .map(Node::value)
                        .collect::<Vec<_>>()
                        .join(" ");
                    (!name.is_empty()).then(|| Author {
                        name,
                        id: c
                            .list("contrib-id")
                            .find(|c| c.attr("contrib-id-type") == Some("orcid"))
                            .map(Node::value),
                    })
                })
                .take(512)
                .collect();
            for related in meta.list("related-article") {
                let kind = match related.attr("related-article-type") {
                    Some("corrected-article") => RelationKind::Corrects,
                    Some("retracted-article") => RelationKind::Retracts,
                    _ => continue,
                };
                let Some(href) = related.attr("xlink:href") else {
                    continue;
                };
                let target = match related.attr("ext-link-type") {
                    Some("pmc") => {
                        canonical_id(&format!("pmc:PMC{}", href.trim_start_matches("PMC")))
                    }
                    Some("doi") => doi_id(href),
                    _ => None,
                };
                if let Some(target) = target {
                    r.relations.push(Relation { kind, target });
                }
            }
            if let Some(reference_list) = article.nested(&["back", "ref-list"]) {
                fn reference_ids(node: &Node, refs: &mut Vec<String>) {
                    if node.name == "pub-id" && node.attr("pub-id-type") == Some("doi") {
                        if let Some(id) = doi_id(&node.value()) {
                            refs.push(id);
                        }
                    }
                    for child in &node.children {
                        reference_ids(child, refs);
                    }
                }
                let mut refs = Vec::new();
                reference_ids(reference_list, &mut refs);
                r.references = Some(unique(refs.into_iter().take(4_096)));
            }
            let license = pmc_license(meta);
            if let Some(l) = license {
                r.access = Some(Access {
                    landing: identity_url(&key)?,
                    pdf: None,
                    license: Some(l),
                });
                // Body extraction is opt-in and skips separately credited or licensed
                // material, figures, supplements, tables and tagged quotations.
                if capture.licensed_body {
                    r.text = licensed_passages(
                        article.child("body"),
                        TextKind::FullText,
                        l,
                        capture.source,
                    );
                }
                if r.text.is_none() {
                    r.text = licensed_passages(
                        meta.child("abstract"),
                        TextKind::Abstract,
                        l,
                        capture.source,
                    );
                }
            }
            Some((key, r))
        })
        .collect()
}

pub fn parse(raw: &[u8], capture: &Capture<'_>) -> Result<Parsed> {
    if capture.licensed_body && capture.provider != Provider::Pmc {
        return Err(Error::Invalid(
            "licensed body extraction requires PMC JATS".into(),
        ));
    }
    if raw.is_empty() || raw.len() > MAX_PAGE_BYTES {
        return Err(Error::Invalid("capture is empty or exceeds 16 MiB".into()));
    }
    let mut hash = sha256(raw);
    let mut cursor = None;
    let input_records;
    let mut observed = capture.observed;
    let mut records = Vec::new();
    match capture.provider {
        Provider::Synthetic => {
            return Err(Error::Invalid(
                "use the event input for synthetic data".into(),
            ))
        }
        Provider::Crossref | Provider::Openalex => {
            let v: Value = serde_json::from_slice(raw)?;
            let message = match capture.provider {
                Provider::Crossref => {
                    if let Some(value) = v.get("raw_sha256") {
                        hash = value
                            .as_str()
                            .ok_or_else(|| Error::Invalid("invalid capture digest".into()))?
                            .to_owned();
                        observed = v["observed"]
                            .as_str()
                            .and_then(|d| d.parse().ok())
                            .ok_or_else(|| {
                                Error::Invalid("invalid capture observation date".into())
                            })?;
                        if v["source"].as_str() != Some(capture.source) {
                            return Err(Error::Invalid(
                                "capture source disagrees with command".into(),
                            ));
                        }
                    }
                    &v["message"]
                }
                _ => &v,
            };
            let list = if capture.provider == Provider::Crossref {
                cursor = string(&message["next-cursor"]);
                message.get("items").and_then(Value::as_array)
            } else {
                cursor = string(&message["meta"]["next_cursor"]);
                message.get("results").and_then(Value::as_array)
            };
            let parser = if capture.provider == Provider::Crossref {
                crossref
            } else {
                openalex
            };
            if let Some(list) = list {
                input_records = list.len();
                if input_records > MAX_BATCH {
                    return Err(Error::Invalid("provider page exceeds 1,000 records".into()));
                }
                records.extend(list.iter().filter_map(parser));
            } else if message.is_object()
                && (message.get("DOI").is_some() || message.get("id").is_some())
            {
                input_records = 1;
                records.extend(parser(message));
            } else {
                return Err(Error::Invalid("unrecognized provider response".into()));
            }
        }
        Provider::Litsearch => {
            return Err(Error::Invalid(
                "import LitSearch projections as normalized events".into(),
            ));
        }
        Provider::Arxiv | Provider::Pmc => {
            let root = xml(raw)?;
            records = if capture.provider == Provider::Arxiv {
                arxiv(&root)
            } else {
                pmc(&root, capture)
            };
            input_records = records.len();
            if records.is_empty() {
                return Err(Error::Invalid(
                    "no ingestible work entries in XML; PMC needs JATS via OAI-PMH".into(),
                ));
            }
        }
    }
    if records.len() > MAX_BATCH {
        return Err(Error::Invalid("provider page exceeds 1,000 records".into()));
    }
    let receipt_capture = Capture {
        observed,
        ..*capture
    };
    let mut events = Vec::new();
    for (key, mut record) in records {
        if let Some(subject) = receipt_capture.subject {
            record.subject = Some(subject.into());
        }
        let e = event(&receipt_capture, &hash, key, record);
        if e.validate().is_ok() {
            events.push(e);
        }
    }
    Ok(Parsed {
        skipped: input_records.saturating_sub(events.len()),
        input_records,
        events,
        cursor,
    })
}
