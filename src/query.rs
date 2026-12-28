use crate::identity::normalized;
use crate::model::{canonical_id, Error, Result};
use crate::segment::{query_tokens, TEXT, TITLE};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Rank {
    #[default]
    Hybrid,
    Bm25,
    Metadata,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Atom {
    Text {
        terms: Vec<String>,
        field: Option<usize>,
        expand: bool,
        phrase: bool,
    },
    Facet(String),
    Years(u16, u16),
    Doi(String),
    Cites(String),
    CitedBy(String),
    Retracted(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    pub negative: bool,
    pub alternatives: Vec<Atom>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub clauses: Vec<Clause>,
}

fn lex(input: &str) -> Result<Vec<(String, Option<usize>)>> {
    if input.len() > 1_024 {
        return Err(Error::Invalid("query exceeds 1,024 bytes".into()));
    }
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut in_quote = false;
    let mut quote_at = None;
    let mut closed = false;
    for ch in input.chars() {
        if ch == '"' {
            if !in_quote && (closed || !part.is_empty() && !part.ends_with(':') && part != "-") {
                return Err(Error::Invalid(
                    "quote must start a term or field value".into(),
                ));
            }
            if !in_quote {
                quote_at = Some(part.len());
            }
            in_quote = !in_quote;
            closed = !in_quote;
        } else if ch.is_whitespace() && !in_quote {
            if !part.is_empty() || quote_at.is_some() {
                parts.push((std::mem::take(&mut part), quote_at));
            }
            quote_at = None;
            closed = false;
        } else {
            if closed {
                return Err(Error::Invalid(
                    "separate a quoted value with whitespace".into(),
                ));
            }
            part.push(ch);
        }
    }
    if in_quote {
        return Err(Error::Invalid("unterminated quote".into()));
    }
    if !part.is_empty() || quote_at.is_some() {
        parts.push((part, quote_at));
    }
    if parts.len() > 40 {
        return Err(Error::Invalid("query exceeds 40 lexical parts".into()));
    }
    Ok(parts)
}

fn paper_id(value: &str) -> Result<String> {
    canonical_id(value)
        .ok_or_else(|| Error::Invalid("expected a DOI or canonical work identifier".into()))
}

fn boolean(value: &str) -> Result<bool> {
    value
        .parse()
        .map_err(|_| Error::Invalid("expected true or false".into()))
}

fn year(value: &str) -> Result<u16> {
    if value.len() != 4 || !value.bytes().all(|b| b.is_ascii_digit()) || value == "0000" {
        return Err(Error::Invalid("expected a four-digit year".into()));
    }
    value
        .parse()
        .map_err(|_| Error::Invalid("invalid year".into()))
}

fn atom(value: &str, quoted: bool) -> Result<Option<Atom>> {
    let mut text = value;
    let mut field = None;
    if let Some((prefix, value)) = value.split_once(':') {
        if !quoted || !prefix.contains(char::is_whitespace) {
            match prefix {
                "title" | "text" => {
                    text = value;
                    field = Some(if prefix == "title" { TITLE } else { TEXT });
                }
                "year" => {
                    let bounds = value.split_once("..").unwrap_or((value, value));
                    let (a, b) = (year(bounds.0)?, year(bounds.1)?);
                    if a > b {
                        return Err(Error::Invalid("year range is reversed".into()));
                    }
                    return Ok(Some(Atom::Years(a, b)));
                }
                "author" | "venue" | "subject" | "source" | "kind" => {
                    let key = normalized(value);
                    if key.is_empty() {
                        return Err(Error::Invalid(format!("empty {prefix} filter")));
                    }
                    return Ok(Some(Atom::Facet(format!("{prefix}:{key}"))));
                }
                "oa" => return Ok(Some(Atom::Facet(format!("oa:{}", boolean(value)?)))),
                "retracted" => return Ok(Some(Atom::Retracted(boolean(value)?))),
                "doi" => return Ok(Some(Atom::Doi(paper_id(&format!("doi:{value}"))?))),
                "cites" => return Ok(Some(Atom::Cites(paper_id(value)?))),
                "citedby" => return Ok(Some(Atom::CitedBy(paper_id(value)?))),
                _ => return Err(Error::Invalid(format!("unknown operator {prefix}"))),
            }
        }
    }
    let expand = !quoted && field.is_none() && text.starts_with('~');
    let text = if expand { &text[1..] } else { text };
    let spans = query_tokens(text)
        .ok_or_else(|| Error::Invalid("search term exceeds 96 bytes".into()))?;
    if spans
        .iter()
        .enumerate()
        .any(|(i, token)| i as u32 != token.position)
        || text
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.len() > 96)
    {
        return Err(Error::Invalid("search term exceeds 96 bytes".into()));
    }
    let terms: Vec<_> = spans.into_iter().map(|token| token.term).collect();
    if terms.is_empty() {
        if field.is_some() || quoted || expand {
            return Err(Error::Invalid("empty search term".into()));
        }
        return Ok(None);
    }
    if terms.len() > 12 || expand && terms.len() != 1 {
        return Err(Error::Invalid(
            "phrase limit is 12 terms and topic expansion takes one term".into(),
        ));
    }
    if !quoted && !expand && field.is_none() && terms.len() == 1 && common_word(&terms[0]) {
        return Ok(None);
    }
    Ok(Some(Atom::Text {
        terms,
        field,
        expand,
        phrase: quoted,
    }))
}

fn common_word(term: &str) -> bool {
    matches!(
        term,
        "a" | "an"
            | "the"
            | "of"
            | "for"
            | "on"
            | "and"
            | "in"
            | "to"
            | "is"
            | "what"
            | "how"
            | "are"
            | "about"
            | "papers"
            | "research"
    )
}

impl Query {
    pub(crate) fn natural(input: &str, required: &str) -> Result<(Self, usize)> {
        if input.len() > 1024 {
            return Err(Error::Invalid("query exceeds 1,024 bytes".into()));
        }
        let mut query = Self::parse(required)?;
        let required_count = query.clauses.len();
        let words: std::collections::BTreeSet<_> = query_tokens(input)
            .ok_or_else(|| Error::Invalid("search term exceeds 96 bytes".into()))?
            .into_iter()
            .map(|token| token.term)
            .filter(|term| {
                !common_word(term)
                    && !matches!(
                        term.as_str(),
                        "can"
                            | "could"
                            | "which"
                            | "does"
                            | "doesn"
                            | "do"
                            | "did"
                            | "be"
                            | "been"
                            | "being"
                            | "that"
                            | "this"
                            | "these"
                            | "those"
                            | "their"
                            | "there"
                            | "with"
                            | "from"
                            | "using"
                            | "into"
                            | "was"
                            | "were"
                            | "find"
                            | "while"
                            | "when"
                            | "who"
                            | "or"
                            | "it"
                    )
            })
            .collect();
        if words.len() > 40 {
            return Err(Error::Invalid(
                "natural query exceeds 40 distinct terms".into(),
            ));
        }
        if words.is_empty() && !input.trim().is_empty() {
            return Err(Error::Invalid(
                "natural query has no searchable terms".into(),
            ));
        }
        query.clauses.extend(words.into_iter().map(|term| Clause {
            negative: false,
            alternatives: vec![Atom::Text {
                terms: vec![term],
                field: None,
                expand: false,
                phrase: false,
            }],
        }));
        Ok((query, required_count))
    }

    pub fn parse(input: &str) -> Result<Self> {
        if !input.contains(char::is_whitespace) {
            if let Some(id) = crate::model::doi_id(input) {
                return Ok(Self {
                    clauses: vec![Clause {
                        negative: false,
                        alternatives: vec![Atom::Doi(id)],
                    }],
                });
            }
        }
        let parts = lex(input)?;
        let mut clauses: Vec<Clause> = Vec::new();
        let mut join = None;
        for (raw, quote_at) in parts {
            let quoted = quote_at.is_some();
            if !quoted && (raw == "OR" || raw == "AND") {
                if clauses.is_empty() || join.is_some() {
                    return Err(Error::Invalid("operator needs a term on both sides".into()));
                }
                join = Some(raw == "OR");
                continue;
            }
            // A leading minus is syntax only outside the opening quote.
            // Likewise a colon inside a complete quoted literal is text,
            // never an operator prefix.
            let (negative, value) = if quote_at == Some(0) {
                (false, raw.as_str())
            } else {
                raw.strip_prefix('-')
                    .map_or((false, raw.as_str()), |s| (true, s))
            };
            let literal_quoted = quote_at == Some(usize::from(negative));
            let atom = if literal_quoted {
                if value
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| word.len() > 96)
                {
                    return Err(Error::Invalid("search term exceeds 96 bytes".into()));
                }
                let terms: Vec<_> = query_tokens(value)
                    .ok_or_else(|| Error::Invalid("search term exceeds 96 bytes".into()))?
                    .into_iter()
                    .map(|t| t.term)
                    .collect();
                if terms.is_empty() || terms.len() > 12 {
                    return Err(Error::Invalid("phrase needs 1 to 12 terms".into()));
                }
                Some(Atom::Text {
                    terms,
                    field: None,
                    expand: false,
                    phrase: true,
                })
            } else {
                atom(value, quoted)?
            };
            let Some(atom) = atom else {
                if negative || join.is_some() {
                    return Err(Error::Invalid("operator has no searchable term".into()));
                }
                continue;
            };
            if join.take() == Some(true) {
                let prior = clauses.last_mut().expect("OR needs a preceding clause");
                if negative || prior.negative {
                    return Err(Error::Invalid("OR alternatives cannot be negated".into()));
                }
                prior.alternatives.push(atom);
            } else {
                clauses.push(Clause {
                    negative,
                    alternatives: vec![atom],
                });
            }
        }
        if join.is_some() {
            return Err(Error::Invalid("trailing Boolean operator".into()));
        }
        Ok(Self { clauses })
    }
}

pub fn topic_terms(word: &str) -> &'static [&'static str] {
    match word {
        "climate" => &["warming", "temperature", "emissions"],
        "heat" => &["warming", "temperature", "thermal"],
        "vegetation" => &["canopy", "trees", "greening"],
        "retrieval" => &["search", "ranking", "indexing"],
        "citations" => &["references", "bibliography"],
        _ => &[],
    }
}
