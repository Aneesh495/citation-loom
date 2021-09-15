use crate::{
    engine::Engine,
    model::{sha256, Date, Error, Result},
    store::{Head, Store},
};
use bincode::Options;
use serde::Serialize;
use std::io::{self, BufReader, Read, Write};

const FORMAT: u16 = 1;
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

fn decode(blob: &[u8]) -> Option<Engine> {
    let mut decoder = zstd::stream::Decoder::new(blob).ok()?;
    // Limit even intentionally malformed cache headers before decoding values.
    decoder.window_log_max(25).ok()?;
    let mut reader = BufReader::with_capacity(128 * 1024, decoder.take(MAX_DECODED + 1));
    let engine = encoding().deserialize_from(&mut reader).ok()?;
    (reader.read(&mut [0]).ok()? == 0).then_some(engine)
}

pub fn prepare(
    store: &mut Store,
    generation: Option<u64>,
    as_of: Option<Date>,
) -> Result<PreparedIndex> {
    let engine = Engine::build(store.view(generation, as_of)?);
    let mut encoder = zstd::stream::Encoder::new(BoundedBlob::default(), 1)?;
    encoding()
        .serialize_into(&mut encoder, &engine)
        .map_err(|e| Error::Invalid(format!("cannot prepare index: {e}")))?;
    let payload = encoder.finish()?.0;
    let sha256 = sha256(&payload);
    store.save_prepared(&engine.head, engine.as_of, FORMAT, &sha256, &payload)?;
    Ok(PreparedIndex {
        head: engine.head,
        as_of: engine.as_of,
        bytes: payload.len(),
        sha256,
    })
}

fn load(
    store: &Store,
    head: &Head,
    as_of: Option<Date>,
) -> Result<Option<(Engine, PreparedIndex)>> {
    let Some((digest, payload)) = store.read_prepared(head, as_of, FORMAT, MAX_COMPRESSED)? else {
        return Ok(None);
    };
    if sha256(&payload) != digest {
        return Ok(None);
    }
    let Some(engine) = decode(&payload).filter(|engine| engine.matches_scope(head, as_of)) else {
        return Ok(None);
    };
    if store.head()?.revocation_epoch != head.revocation_epoch {
        return Ok(None);
    }
    Ok(Some((
        engine,
        PreparedIndex {
            head: head.clone(),
            as_of,
            bytes: payload.len(),
            sha256: digest,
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
    Ok(load(store, &head, as_of)?.map(|(_, prepared)| prepared))
}

pub fn open(store: &mut Store, generation: Option<u64>, as_of: Option<Date>) -> Result<Engine> {
    let head = scope(store, generation)?;
    if let Some((engine, _)) = load(store, &head, as_of)? {
        Ok(engine)
    } else {
        Ok(Engine::build(store.view(generation, as_of)?))
    }
}
