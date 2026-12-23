use anyhow::{bail, Context, Result};
use citation_loom::engine::{bibtex, Engine};
use citation_loom::identity::Catalog;
use citation_loom::ingest::{self, Capture};
use citation_loom::model::*;
use citation_loom::prepared;
use citation_loom::query::Rank;
use citation_loom::store::{Checkpoint, Decision, Review, Store};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::json;
use std::fs;
use std::io::{self, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Instant;

mod web;

#[derive(Parser)]
#[command(
    version,
    about = "Research paper retrieval with source receipts and dated citation graphs"
)]
struct Cli {
    #[arg(long, global = true, default_value = "loom.db")]
    db: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Corpus {
    Provider,
    Toy,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ExportFormat {
    Json,
    Bibtex,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ReviewDecision {
    Merge,
    Split,
}

#[derive(Default, Clone, Args)]
struct SnapshotArgs {
    #[arg(long)]
    as_of: Option<Date>,
    #[arg(long)]
    generation: Option<u64>,
}

#[derive(Subcommand)]
enum Command {
    /// Load an offline demo corpus into the selected ledger
    Demo {
        #[arg(long, value_enum, default_value_t = Corpus::Provider)]
        corpus: Corpus,
    },
    /// Ingest a bounded batch of normalized events atomically
    Ingest {
        file: PathBuf,
    },
    /// Parse a captured provider response and optionally commit it
    Provider {
        #[arg(value_enum)]
        provider: Provider,
        file: PathBuf,
        #[arg(long)]
        source: String,
        #[arg(long)]
        observed: Date,
        #[arg(long)]
        subject: Option<String>,
        /// Reconstruct availability from publication or repository dates
        #[arg(long)]
        published_timeline: bool,
        /// Index bounded PMC body prose when the article license permits reuse
        #[arg(long)]
        licensed_body: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        feed: Option<String>,
        #[arg(long, requires = "feed")]
        expected: Option<String>,
        /// Use this token if the response provides no next cursor
        #[arg(long, requires = "feed")]
        next: Option<String>,
    },
    /// Resume importing bounded Crossref corpus pages by discipline
    Bulk {
        directory: PathBuf,
    },
    Search {
        #[arg(default_value = "")]
        query: String,
        #[arg(long, value_enum, default_value_t = Rank::Hybrid)]
        rank: Rank,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[command(flatten)]
        view: SnapshotArgs,
    },
    /// Rank a natural-language question by its matching terms
    Discover {
        question: String,
        #[arg(long, default_value = "")]
        filters: String,
        #[arg(long, value_enum, default_value_t = Rank::Hybrid)]
        rank: Rank,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[command(flatten)]
        view: SnapshotArgs,
    },
    Show {
        id: String,
        #[command(flatten)]
        view: SnapshotArgs,
    },
    History {
        id: String,
        #[command(flatten)]
        view: SnapshotArgs,
    },
    Trail {
        id: String,
        #[arg(long, default_value_t = 1)]
        depth: usize,
        #[command(flatten)]
        view: SnapshotArgs,
    },
    /// Prepare or remove the reusable index for one ledger snapshot
    Index {
        #[command(subcommand)]
        command: IndexCommand,
    },
    Stats {
        #[command(flatten)]
        view: SnapshotArgs,
    },
    Candidates {
        id: String,
    },
    Review {
        left: String,
        right: String,
        #[arg(value_enum)]
        decision: ReviewDecision,
        #[arg(long)]
        observed: Date,
        #[arg(long)]
        reason: String,
    },
    /// Choose which immutable generation is active
    Checkout {
        generation: Option<u64>,
    },
    /// Deny a source key across all generations and remove its payload
    Revoke {
        key: String,
        #[arg(long)]
        reason: String,
    },
    Checkpoint {
        feed: String,
    },
    /// Export a chosen set from the specified immutable snapshot
    Export {
        #[arg(required=true, num_args=1..=100)]
        ids: Vec<String>,
        #[arg(long, value_enum, default_value_t = ExportFormat::Bibtex)]
        format: ExportFormat,
        #[command(flatten)]
        view: SnapshotArgs,
    },
    /// Measure bounded warm queries and index construction
    Bench {
        queries: PathBuf,
        #[arg(long, default_value_t = 10)]
        repeats: usize,
        #[command(flatten)]
        view: SnapshotArgs,
    },
    /// Serve the self-contained local browser UI
    Serve {
        #[arg(long, default_value = "127.0.0.1:7342")]
        bind: SocketAddr,
    },
}

#[derive(Subcommand)]
enum IndexCommand {
    /// Store one immutable snapshot for faster search after a restart
    Prepare {
        #[command(flatten)]
        view: SnapshotArgs,
    },
    /// Verify that the selected snapshot is prepared on disk
    Status {
        #[command(flatten)]
        view: SnapshotArgs,
    },
    /// Remove the stored snapshot
    Clear,
}

fn emit<T: Serialize>(data: T) -> Result<()> {
    serde_json::to_writer_pretty(io::stdout().lock(), &data)?;
    println!();
    Ok(())
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    if path == Path::new("-") {
        io::stdin()
            .take((MAX_PAGE_BYTES + 1) as u64)
            .read_to_end(&mut raw)?;
    } else {
        fs::File::open(path)
            .with_context(|| format!("opening {}", path.display()))?
            .take((MAX_PAGE_BYTES + 1) as u64)
            .read_to_end(&mut raw)?;
    }
    if raw.len() > MAX_PAGE_BYTES {
        bail!("input exceeds 16 MiB");
    }
    Ok(raw)
}

fn build(store: &mut Store, args: SnapshotArgs) -> Result<Engine> {
    Ok(prepared::open(store, args.generation, args.as_of)?)
}

fn load_demo(store: &mut Store, corpus: Corpus) -> Result<()> {
    let groups: &[&str] = match corpus {
        Corpus::Toy => &[
            include_str!("../fixtures/toy-initial.json"),
            include_str!("../fixtures/toy-updates.json"),
        ],
        Corpus::Provider => &[include_str!("../fixtures/provider-demo.json")],
    };
    let mut inserted = 0;
    for data in groups {
        let events: Vec<Event> = serde_json::from_str(data)?;
        inserted += store.ingest(&events, None)?.1;
    }
    emit(json!({"head":store.head()?,"inserted":inserted}))
}

fn bulk(store: &mut Store, directory: &Path) -> Result<()> {
    let mut fields = fs::read_dir(directory)?.collect::<io::Result<Vec<_>>>()?;
    fields.sort_by_key(|f| f.file_name());
    let mut readings = Vec::new();
    for field in fields {
        if !field.file_type()?.is_dir() {
            continue;
        }
        let subject = field.file_name().to_string_lossy().to_string();
        let feed = format!("crossref-corpus:{subject}");
        let mut expected = store.checkpoint(&feed)?;
        let mut resume = expected.is_none();
        let mut files = fs::read_dir(field.path())?.collect::<io::Result<Vec<_>>>()?;
        files.sort_by_key(|f| f.file_name());
        let started = Instant::now();
        let mut pages = 0;
        let mut input_records = 0;
        let mut skipped = 0;
        let mut inserted = 0;
        for file in files {
            if !file.file_type()?.is_file()
                || file.path().extension().and_then(|x| x.to_str()) != Some("json")
            {
                continue;
            }
            let name = file.file_name().to_string_lossy().to_string();
            if !resume
                && expected
                    .as_ref()
                    .and_then(|x| x.split_once(':'))
                    .map(|p| p.0)
                    != Some(name.as_str())
            {
                continue;
            }
            let raw = read_file(&file.path())?;
            let next = format!("{name}:{}", sha256(&raw));
            if !resume {
                if expected.as_ref() != Some(&next) {
                    bail!("checkpoint page changed on disk: {}", file.path().display());
                }
                resume = true;
                continue;
            }
            let parsed = ingest::parse(
                &raw,
                &Capture {
                    provider: Provider::Crossref,
                    source: "https://api.crossref.org/works",
                    observed: Date::from_ymd_opt(2000, 1, 1).expect("fixed fallback"),
                    subject: Some(&subject),
                    published_timeline: false,
                    licensed_body: false,
                },
            )?;
            let cp = Checkpoint {
                feed: feed.clone(),
                expected,
                next: next.clone(),
            };
            inserted += store.ingest(&parsed.events, Some(&cp))?.1;
            pages += 1;
            input_records += parsed.input_records;
            skipped += parsed.skipped;
            expected = Some(next);
        }
        if !resume {
            bail!("checkpoint page missing for {subject}");
        }
        readings.push(json!({"subject":subject,"pages":pages,"input_records":input_records,"skipped":skipped,
                             "inserted":inserted,"elapsed_ms":started.elapsed().as_secs_f64()*1000.0}));
    }
    emit(json!({"head":store.head()?,"fields":readings}))
}

fn bench(store: &mut Store, view: SnapshotArgs, queries: &Path, repeats: usize) -> Result<()> {
    if !(1..=100).contains(&repeats) {
        bail!("repeats must be 1..100");
    }
    let text = String::from_utf8(read_file(queries)?)?;
    let inputs: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !(1..=100).contains(&inputs.len()) {
        bail!("benchmark needs 1..100 queries");
    }
    let start = Instant::now();
    let snapshot = store.view(view.generation, view.as_of)?;
    let ledger_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let engine = Engine::build(snapshot);
    let build_ms = start.elapsed().as_secs_f64() * 1000.0;
    let ranks = [Rank::Hybrid, Rank::Bm25, Rank::Metadata];
    for &rank in &ranks {
        for query in &inputs {
            engine.search(query, rank, 20, 0)?;
        }
    }
    let mut samples = Vec::new();
    for round in 0..repeats {
        for (n, query) in inputs.iter().enumerate() {
            for j in 0..ranks.len() {
                let rank = ranks[(round + n + j) % ranks.len()];
                let start = Instant::now();
                let result = engine.search(query, rank, 20, 0)?;
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                let mut ids = result.hits.iter().map(|h| h.id.as_str());
                let first = ids.next();
                let digest = sha256(&serde_json::to_vec(&(first, ids.collect::<Vec<_>>()))?);
                samples.push(
                    json!({"round":round,"query":query,"rank":rank,"elapsed_ms":elapsed_ms,
                                    "total":result.total,"top_ids_sha256":digest}),
                );
            }
        }
    }
    emit(
        json!({"protocol":"serial, warmed, limit 20, rotating rank order","ledger_ms":ledger_ms,
                "build_ms":build_ms,"stats":engine.stats(),"samples":samples}),
    )
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut store = Store::open(&cli.db)?;
    match cli.command {
        Command::Demo { corpus } => load_demo(&mut store, corpus)?,
        Command::Ingest { file } => {
            let events: Vec<Event> = serde_json::from_slice(&read_file(&file)?)?;
            let (head, inserted) = store.ingest(&events, None)?;
            emit(json!({"head":head,"inserted":inserted,"submitted":events.len()}))?;
        }
        Command::Provider {
            provider,
            file,
            source,
            observed,
            subject,
            published_timeline,
            licensed_body,
            dry_run,
            feed,
            expected,
            next,
        } => {
            let parsed = ingest::parse(
                &read_file(&file)?,
                &Capture {
                    provider,
                    source: &source,
                    observed,
                    subject: subject.as_deref(),
                    published_timeline,
                    licensed_body,
                },
            )?;
            if dry_run {
                emit(parsed)?;
            } else {
                let checkpoint = feed
                    .map(|feed| -> Result<Checkpoint> {
                        let next = next
                            .or_else(|| parsed.cursor.clone())
                            .context("no next cursor, provide --next")?;
                        Ok(Checkpoint {
                            feed,
                            expected,
                            next,
                        })
                    })
                    .transpose()?;
                let (head, inserted) = store.ingest(&parsed.events, checkpoint.as_ref())?;
                emit(
                    json!({"head":head,"inserted":inserted,"skipped":parsed.skipped,"next":parsed.cursor,
                            "input_records":parsed.input_records}),
                )?;
            }
        }
        Command::Bulk { directory } => bulk(&mut store, &directory)?,
        Command::Search {
            query,
            rank,
            limit,
            offset,
            view,
        } => emit(build(&mut store, view)?.search(&query, rank, limit, offset)?)?,
        Command::Discover {
            question,
            filters,
            rank,
            limit,
            offset,
            view,
        } => {
            emit(
                build(&mut store, view)?
                    .natural_search(&question, &filters, rank, limit, offset)?,
            )?;
        }
        Command::Show { id, view } => {
            let engine = build(&mut store, view)?;
            emit(engine.work(&id)?)?;
        }
        Command::History { id, view } => {
            let engine = build(&mut store, view)?;
            let keys = engine
                .work(&id)?
                .members
                .iter()
                .map(|m| m.key.as_str())
                .collect::<Vec<_>>();
            emit(store.history(&engine.head, engine.as_of, &keys)?)?;
        }
        Command::Trail { id, depth, view } => emit(build(&mut store, view)?.trail(&id, depth)?)?,
        Command::Index { command } => match command {
            IndexCommand::Prepare { view } => {
                emit(prepared::prepare(&mut store, view.generation, view.as_of)?)?
            }
            IndexCommand::Status { view } => {
                emit(prepared::status(&store, view.generation, view.as_of)?)?
            }
            IndexCommand::Clear => emit(json!({"cleared":store.clear_prepared()?}))?,
        },
        Command::Stats { view } => emit(build(&mut store, view)?.stats())?,
        Command::Candidates { id } => {
            emit(build(&mut store, SnapshotArgs::default())?.candidates(&id)?)?
        }
        Command::Review {
            left,
            right,
            decision,
            observed,
            reason,
        } => {
            let view = store.view(None, None)?;
            if matches!(decision, ReviewDecision::Merge) {
                Catalog::from_view(view).validate_merge(&left, &right)?;
            }
            let decision = match decision {
                ReviewDecision::Merge => Decision::Merge,
                ReviewDecision::Split => Decision::Split,
            };
            emit(store.review(Review {
                left,
                right,
                decision,
                reason,
                observed_at: observed,
            })?)?;
        }
        Command::Checkout { generation } => emit(store.checkout(generation)?)?,
        Command::Revoke { key, reason } => emit(store.revoke(&key, &reason)?)?,
        Command::Checkpoint { feed } => {
            emit(json!({"feed":feed,"cursor":store.checkpoint(&feed)?}))?
        }
        Command::Export { ids, format, view } => {
            let engine = build(&mut store, view)?;
            let works = ids
                .iter()
                .map(|id| engine.work(id))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            match format {
                ExportFormat::Bibtex => print!("{}", bibtex(works)),
                ExportFormat::Json => emit(web::paper_set(&engine, &works)?)?,
            }
        }
        Command::Bench {
            queries,
            repeats,
            view,
        } => bench(&mut store, view, &queries, repeats)?,
        Command::Serve { bind } => {
            drop(store);
            web::serve(cli.db, bind).await?;
        }
    }
    Ok(())
}
