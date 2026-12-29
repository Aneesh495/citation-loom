use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use thiserror::Error;
use url::Url;

pub type Date = NaiveDate;
pub const SCHEMA: u16 = 1;
pub const MAX_BATCH: usize = 1_000;
pub const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("not found: {0}")]
    Missing(String),
    #[error("storage: {0}")]
    Storage(#[from] rusqlite::Error),
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
}
pub type Result<T> = std::result::Result<T, Error>;

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Synthetic,
    Crossref,
    Openalex,
    Arxiv,
    Pmc,
    Litsearch,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Synthetic => "synthetic",
            Self::Crossref => "crossref",
            Self::Openalex => "openalex",
            Self::Arxiv => "arxiv",
            Self::Pmc => "pmc",
            Self::Litsearch => "litsearch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateBasis {
    Observed,
    PublishedNotice,
    Archived,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkKind {
    Article,
    Preprint,
    Correction,
    Retraction,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Corrects,
    Retracts,
    PreprintOf,
    Replaces,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relation {
    pub kind: RelationKind,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Author {
    pub name: String,
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum License {
    Cc0,
    CcBy4,
    CcBySa4,
    PublicDomain,
    Synthetic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    Abstract,
    FullText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LicensedText {
    pub kind: TextKind,
    pub license: License,
    pub text: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub landing: String,
    pub pdf: Option<String>,
    pub license: Option<License>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub title: String,
    pub kind: WorkKind,
    #[serde(default)]
    pub variants: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub authors: Vec<Author>,
    pub venue: Option<String>,
    pub venue_id: Option<String>,
    pub subject: Option<String>,
    pub published: Option<Date>,
    pub published_year: Option<u16>,
    #[serde(default)]
    pub retracted: bool,
    pub access: Option<Access>,
    pub text: Option<LicensedText>,
    pub references: Option<Vec<String>>,
    #[serde(default)]
    pub relations: Vec<Relation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub provider: Provider,
    pub source: String,
    pub raw_sha256: String,
    pub observed_at: Date,
    pub effective_at: Option<Date>,
    pub date_basis: DateBasis,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", content = "record", rename_all = "snake_case")]
pub enum Operation {
    Upsert(Box<Record>),
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub schema: u16,
    pub key: String,
    pub receipt: Receipt,
    #[serde(flatten)]
    pub operation: Operation,
}

pub fn doi_id(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    let value = value
        .strip_prefix("https://doi.org/")
        .or_else(|| value.strip_prefix("http://dx.doi.org/"))
        .or_else(|| value.strip_prefix("doi:"))
        .unwrap_or(&value);
    let (prefix, suffix) = value.split_once('/')?;
    if !prefix
        .strip_prefix("10.")
        .is_some_and(|s| {
            s.split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
        })
        || suffix.is_empty()
        || value.len() > 240
        || !suffix
            .bytes()
            .all(|c| c.is_ascii_graphic() && !b"<>\"#?%".contains(&c))
    {
        return None;
    }
    Some(format!("doi:{value}"))
}

pub fn arxiv_id(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value
        .strip_prefix("https://arxiv.org/abs/")
        .or_else(|| value.strip_prefix("http://arxiv.org/abs/"))
        .or_else(|| value.strip_prefix("arxiv:"))
        .unwrap_or(value);
    let (base, version) = value
        .rsplit_once('v')
        .filter(|(_, v)| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
        .map_or((value, None), |(base, v)| (base, Some(v)));
    let modern = base.split_once('.').is_some_and(|(date, n)| {
        date.len() == 4
            && (4..=5).contains(&n.len())
            && date.bytes().chain(n.bytes()).all(|b| b.is_ascii_digit())
    });
    let old = base.split_once('/').is_some_and(|(category, n)| {
        !category.is_empty()
            && category
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
            && n.len() == 7
            && n.bytes().all(|b| b.is_ascii_digit())
    });
    if !(modern || old) {
        return None;
    }
    Some(match version {
        Some(v) => format!("arxiv:{base}v{}", v.parse::<u32>().ok().filter(|&n| n > 0)?),
        None => format!("arxiv:{base}"),
    })
}

pub fn arxiv_group(id: &str) -> &str {
    id.rsplit_once('v')
        .filter(|(_, v)| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
        .map_or(id, |(base, _)| base)
}

pub fn canonical_id(value: &str) -> Option<String> {
    if let Some(doi) = doi_id(value) {
        return Some(doi);
    }
    if value.starts_with("arxiv:") || value.starts_with("https://arxiv.org/abs/") {
        return arxiv_id(value);
    }
    let (ns, id) = value.split_once(':')?;
    let numeric = |prefix: &str| {
        id.strip_prefix(prefix)
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    };
    match ns {
        "openalex" if numeric("W") => Some(value.to_owned()),
        "pmc" if numeric("PMC") => Some(value.to_owned()),
        "s2" if numeric("") && id.len() <= 19 => Some(value.to_owned()),
        "toy"
            if !id.is_empty()
                && id.len() <= 120
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') =>
        {
            Some(value.to_owned())
        }
        _ => None,
    }
}

pub fn https_url(value: &str) -> bool {
    value.len() <= 2_048
        && Url::parse(value).is_ok_and(|url| {
            url.scheme() == "https"
                && url.host_str().is_some_and(|h| h.contains('.'))
                && url.username().is_empty()
                && url.password().is_none()
        })
}

pub fn identity_url(id: &str) -> Option<String> {
    let canonical = canonical_id(id)?;
    let (ns, value) = canonical.split_once(':')?;
    match ns {
        "doi" => {
            let mut url = Url::parse("https://doi.org/").ok()?;
            url.set_path(value);
            Some(url.into())
        }
        "arxiv" => Some(format!("https://arxiv.org/abs/{value}")),
        "openalex" => Some(format!("https://openalex.org/{value}")),
        "pmc" => Some(format!("https://pmc.ncbi.nlm.nih.gov/articles/{value}/")),
        _ => None,
    }
}

fn source_is_provider(provider: Provider, value: &str) -> bool {
    if provider == Provider::Synthetic {
        return value.starts_with("fixture:");
    }
    if !https_url(value) {
        return false;
    }
    Url::parse(value).is_ok_and(|u| match provider {
        Provider::Crossref => u.host_str() == Some("api.crossref.org"),
        Provider::Openalex => u.host_str() == Some("api.openalex.org"),
        Provider::Arxiv => matches!(u.host_str(), Some("arxiv.org" | "export.arxiv.org")),
        Provider::Pmc => {
            matches!(
                u.host_str(),
                Some("pmc.ncbi.nlm.nih.gov" | "www.ncbi.nlm.nih.gov")
            ) || (u.host_str() == Some("eutils.ncbi.nlm.nih.gov")
                && u.path() == "/entrez/eutils/efetch.fcgi")
        }
        Provider::Litsearch => {
            u.host_str() == Some("huggingface.co")
                && u.path()
                    .starts_with("/datasets/princeton-nlp/LitSearch/resolve/")
        }
        Provider::Synthetic => false,
    })
}

impl Event {
    pub fn fingerprint(&self) -> Result<String> {
        Ok(sha256(&serde_json::to_vec(self)?))
    }

    pub fn validate(&self) -> Result<()> {
        let r = &self.receipt;
        let invalid = |message: &str| Error::Invalid(format!("{}: {message}", self.key));
        let prefix = match r.provider {
            Provider::Crossref => "doi:",
            Provider::Openalex => "openalex:",
            Provider::Arxiv => "arxiv:",
            Provider::Pmc => "pmc:",
            Provider::Litsearch => "s2:",
            Provider::Synthetic => "toy:",
        };
        if self.schema != SCHEMA
            || !self.key.starts_with(prefix)
            || canonical_id(&self.key).as_deref() != Some(&self.key)
        {
            return Err(invalid("unsupported schema or source key"));
        }
        if !source_is_provider(r.provider, &r.source)
            || r.raw_sha256.len() != 64
            || !r
                .raw_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid("invalid source receipt"));
        }
        let valid_date = match r.date_basis {
            DateBasis::Observed => r.effective_at == Some(r.observed_at),
            DateBasis::PublishedNotice | DateBasis::Archived => {
                r.effective_at.is_some_and(|d| d <= r.observed_at)
            }
            DateBasis::Unknown => r.effective_at.is_none(),
        };
        if !valid_date {
            return Err(invalid("inconsistent effective date and date basis"));
        }
        let Operation::Upsert(record) = &self.operation else {
            return Ok(());
        };
        if record.title.trim().is_empty()
            || record.title.len() > 4_096
            || record.variants.len() > 16
            || record.variants.iter().any(|s| s.len() > 4_096)
            || record.authors.len() > 512
            || record.authors.iter().any(|a| {
                a.name.trim().is_empty()
                    || a.name.len() > 512
                    || a.id.as_ref().is_some_and(|s| s.len() > 250)
            })
            || [&record.venue, &record.venue_id, &record.subject]
                .iter()
                .any(|s| s.as_ref().is_some_and(|s| s.len() > 512))
            || record
                .published_year
                .is_some_and(|y| !(1..=9_999).contains(&y))
            || record
                .published
                .zip(record.published_year)
                .is_some_and(|(d, y)| chrono::Datelike::year(&d) != i32::from(y))
        {
            return Err(invalid(
                "missing or oversized metadata or inconsistent publication year",
            ));
        }
        let checked_ids = |ids: &[String], limit: usize| {
            ids.len() <= limit
                && ids.iter().all(|id| canonical_id(id).as_deref() == Some(id))
                && ids.iter().collect::<BTreeSet<_>>().len() == ids.len()
        };
        if !checked_ids(&record.aliases, 12)
            || record
                .references
                .as_ref()
                .is_some_and(|refs| !checked_ids(refs, 4_096))
            || record.relations.len() > 64
            || record
                .relations
                .iter()
                .any(|rel| canonical_id(&rel.target).as_deref() != Some(&rel.target))
        {
            return Err(invalid("invalid identifiers or relations"));
        }
        if let Some(access) = &record.access {
            if !https_url(&access.landing)
                || access
                    .pdf
                    .as_ref()
                    .is_some_and(|pdf| !https_url(pdf) || access.license.is_none())
                || access.license == Some(License::Synthetic) && r.provider != Provider::Synthetic
            {
                return Err(invalid("access URL or PDF rights failed policy"));
            }
        }
        if let Some(text) = &record.text {
            if text.text.len() > 128 * 1024
                || text.text.trim().is_empty()
                || !source_is_provider(r.provider, &text.source)
                || (text.license == License::Synthetic) != (r.provider == Provider::Synthetic)
                || (r.provider != Provider::Pmc && r.provider != Provider::Synthetic)
            {
                return Err(invalid("text failed provider or redistribution policy"));
            }
        }
        Ok(())
    }
}
