use crate::{
    engine::Engine,
    model::{sha256, Date, Error, Result},
    store::{Head, Store},
};
use bincode::Options;
use serde::{Deserialize, Serialize};
use std::io::{self, BufReader, Read, Write};

const FORMAT: u16 = 2;
// Preparing is opt-in, with one cache slot per ledger. Limit both serialized data
// and the compressed SQLite value, including for databases supplied by an operator.
const MAX_DECODED: u64 = 512 * 1024 * 1024;
const MAX_COMPRESSED: usize = 128 * 1024 * 1024;

#[derive(Serialize)]
pub struct PreparedIndex {
    pub head: Head,
    pub as_of: Option<Date>,
    pub bytes: usize,
    pub sha256: String,
    pub refresh: Refresh,
}

/// Counts describe posting construction. The catalog, facets and graph still use the new view.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Refresh {
    pub base_generation: Option<u64>,
    pub reused_works: usize,
    pub tokenized_works: usize,
}

#[derive(Default)]
struct BoundedBlob(Vec<u8>);

impl Write for BoundedBlob {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > MAX_COMPRESSED.saturating_sub(self.0.len()) {
            return Err(io::Error::other(
                "prepared index exceeds 128 MiB compressed",
            ));
        }
        self.0.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encoding() -> impl Options {
    bincode::DefaultOptions::new().with_limit(MAX_DECODED)
}

fn decode(blob: &[u8], format: u16) -> Option<(Engine, Refresh)> {
    let mut decoder = zstd::stream::Decoder::new(blob).ok()?;
    // Limit even intentionally malformed cache headers before decoding values.
    decoder.window_log_max(25).ok()?;
    let mut reader = BufReader::with_capacity(128 * 1024, decoder.take(MAX_DECODED + 1));
    let (engine, refresh) = match format {
        1 => {
            let engine: Engine = encoding().deserialize_from(&mut reader).ok()?;
            let refresh = Refresh {
                base_generation: None,
                reused_works: 0,
                tokenized_works: engine.catalog.works.len(),
            };
            (engine, refresh)
        }
        FORMAT => encoding().deserialize_from(&mut reader).ok()?,
        _ => return None,
    };
    (reader.read(&mut [0]).ok()? == 0).then_some((engine, refresh))
}

pub fn prepare(
    store: &mut Store,
    generation: Option<u64>,
    as_of: Option<Date>,
) -> Result<PreparedIndex> {
    let requested = scope(store, generation)?;
    if let Some((_, prepared)) = load(store, &requested, as_of, false)? {
        return Ok(prepared);
    }
    let view = store.view(generation, as_of)?;
    let previous = load(store, &view.head, as_of, true)?;
    let (engine, reused) = Engine::refresh(view, previous.as_ref().map(|(old, _)| old));
    let refresh = Refresh {
        base_generation: previous
            .as_ref()
            .filter(|_| reused > 0)
            .map(|(old, _)| old.head.generation),
        reused_works: reused,
        tokenized_works: engine.catalog.works.len() - reused,
    };
    drop(previous);
    let mut encoder = zstd::stream::Encoder::new(BoundedBlob::default(), 1)?;
    encoding()
        .serialize_into(&mut encoder, &(&engine, &refresh))
        .map_err(|e| Error::Invalid(format!("cannot prepare index: {e}")))?;
    let payload = encoder.finish()?.0;
    let sha256 = sha256(&payload);
    store.save_prepared(&engine.head, engine.as_of, FORMAT, &sha256, &payload)?;
    Ok(PreparedIndex {
        head: engine.head,
        as_of: engine.as_of,
        bytes: payload.len(),
        sha256,
        refresh,
    })
}

fn load(
    store: &Store,
    head: &Head,
    as_of: Option<Date>,
    preceding: bool,
) -> Result<Option<(Engine, PreparedIndex)>> {
    let Some(blob) = store.read_prepared(head, as_of, FORMAT, MAX_COMPRESSED, preceding)? else {
        return Ok(None);
    };
    if sha256(&blob.payload) != blob.digest {
        return Ok(None);
    }
    let Some((engine, refresh)) = decode(&blob.payload, blob.format) else {
        return Ok(None);
    };
    let stored_head = Head {
        generation: blob.generation,
        revocation_epoch: head.revocation_epoch,
    };
    if !engine.matches_scope(&stored_head, as_of)
        || refresh.reused_works.checked_add(refresh.tokenized_works)
            != Some(engine.catalog.works.len())
        || !match refresh.base_generation {
            Some(base) => refresh.reused_works > 0 && base < stored_head.generation,
            None => refresh.reused_works == 0,
        }
        || store.head()?.revocation_epoch != head.revocation_epoch
    {
        return Ok(None);
    }
    Ok(Some((
        engine,
        PreparedIndex {
            head: stored_head,
            as_of,
            bytes: blob.payload.len(),
            sha256: blob.digest,
            refresh,
        },
    )))
}

fn scope(store: &Store, generation: Option<u64>) -> Result<Head> {
    let mut head = store.head()?;
    if let Some(generation) = generation {
        head.generation = generation;
    }
    Ok(head)
}

pub fn status(
    store: &Store,
    generation: Option<u64>,
    as_of: Option<Date>,
) -> Result<Option<PreparedIndex>> {
    let head = scope(store, generation)?;
    Ok(load(store, &head, as_of, false)?.map(|(_, prepared)| prepared))
}

pub fn open(store: &mut Store, generation: Option<u64>, as_of: Option<Date>) -> Result<Engine> {
    let head = scope(store, generation)?;
    if let Some((engine, _)) = load(store, &head, as_of, false)? {
        Ok(engine)
    } else {
        Ok(Engine::build(store.view(generation, as_of)?))
    }
}
