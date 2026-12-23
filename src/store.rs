use crate::model::*;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Merge,
    Split,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub left: String,
    pub right: String,
    pub decision: Decision,
    pub reason: String,
    pub observed_at: Date,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub feed: String,
    pub expected: Option<String>,
    pub next: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub generation: u64,
    pub revocation_epoch: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct View {
    pub head: Head,
    pub as_of: Option<Date>,
    pub events: Vec<Event>,
    pub reviews: Vec<Review>,
}

#[derive(Debug, Serialize)]
pub struct Revision {
    pub key: String,
    pub generation: u64,
    pub receipt: Receipt,
    pub action: &'static str,
    pub title: Option<String>,
}

pub struct Store {
    sql: Connection,
}

pub(crate) struct PreparedBlob {
    pub generation: u64,
    pub format: u16,
    pub digest: String,
    pub payload: Vec<u8>,
}

const MIGRATION: &str = "
    CREATE TABLE meta (
        id INTEGER PRIMARY KEY CHECK(id = 1),
        head INTEGER NOT NULL,
        tip INTEGER NOT NULL,
        revocation_epoch INTEGER NOT NULL
    );
    INSERT INTO meta VALUES (1, 0, 0, 0);
    CREATE TABLE events (
        fingerprint TEXT PRIMARY KEY,
        generation INTEGER NOT NULL,
        key TEXT NOT NULL,
        observed TEXT NOT NULL,
        effective TEXT,
        payload TEXT NOT NULL
    );
    CREATE INDEX events_lookup ON events(key, effective DESC, observed DESC, generation DESC);
    CREATE TABLE reviews (
        generation INTEGER NOT NULL,
        left_key TEXT NOT NULL,
        right_key TEXT NOT NULL,
        observed TEXT NOT NULL,
        payload TEXT NOT NULL,
        PRIMARY KEY(generation, left_key, right_key)
    );
    CREATE TABLE checkpoints (feed TEXT PRIMARY KEY, cursor TEXT NOT NULL);
    CREATE TABLE revoked (key TEXT PRIMARY KEY, reason TEXT NOT NULL);
    PRAGMA user_version = 1;
";

const DATABASE_SCHEMA: u16 = 2;
const PREPARED_MIGRATION: &str = "
    CREATE TABLE prepared_index (
        slot INTEGER PRIMARY KEY CHECK(slot = 1),
        format INTEGER NOT NULL,
        generation INTEGER NOT NULL,
        revocation_epoch INTEGER NOT NULL,
        as_of TEXT,
        digest TEXT NOT NULL,
        payload BLOB NOT NULL
    );
    PRAGMA user_version = 2;
";

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut sql = Connection::open(path)?;
        sql.busy_timeout(Duration::from_secs(10))?;
        sql.pragma_update(None, "journal_mode", "WAL")?;
        sql.pragma_update(None, "secure_delete", "ON")?;
        let version: u16 = sql.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != DATABASE_SCHEMA {
            let tx = sql.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current: u16 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
            match current {
                0 => {
                    tx.execute_batch(MIGRATION)?;
                    tx.execute_batch(PREPARED_MIGRATION)?;
                }
                1 => tx.execute_batch(PREPARED_MIGRATION)?,
                DATABASE_SCHEMA => {}
                _ => {
                    return Err(Error::Invalid(format!(
                        "unsupported database schema {current}"
                    )))
                }
            }
            tx.commit()?;
        }
        Ok(Self { sql })
    }

    pub fn head(&self) -> Result<Head> {
        Ok(self.sql.query_row(
            "SELECT head, revocation_epoch FROM meta WHERE id=1",
            [],
            |r| {
                Ok(Head {
                    generation: r.get(0)?,
                    revocation_epoch: r.get(1)?,
                })
            },
        )?)
    }

    pub fn checkpoint(&self, feed: &str) -> Result<Option<String>> {
        Ok(self
            .sql
            .query_row(
                "SELECT cursor FROM checkpoints WHERE feed=?1",
                [feed],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn ingest(
        &mut self,
        events: &[Event],
        checkpoint: Option<&Checkpoint>,
    ) -> Result<(Head, usize)> {
        if events.len() > MAX_BATCH {
            return Err(Error::Invalid(format!(
                "limit is {MAX_BATCH} events per batch"
            )));
        }
        for event in events {
            event.validate()?;
        }
        if let Some(cp) = checkpoint {
            if cp.feed.is_empty()
                || cp.feed.len() > 250
                || cp.next.is_empty()
                || cp.next.len() > 8_192
            {
                return Err(Error::Invalid("invalid checkpoint".into()));
            }
        }
        let tx = self
            .sql
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (active, tip, epoch): (u64, u64, u64) =
            tx.query_row("SELECT head,tip,revocation_epoch FROM meta", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        if active != tip {
            return Err(Error::Conflict(
                "restore latest generation before ingesting".into(),
            ));
        }
        if let Some(cp) = checkpoint {
            let saved: Option<String> = tx
                .query_row(
                    "SELECT cursor FROM checkpoints WHERE feed=?1",
                    [&cp.feed],
                    |r| r.get(0),
                )
                .optional()?;
            if saved != cp.expected {
                return Err(Error::Conflict(format!("stale checkpoint for {}", cp.feed)));
            }
        }
        let mut added = 0;
        {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO events(fingerprint,generation,key,observed,effective,payload)
                 SELECT ?1,?2,?3,?4,?5,?6 WHERE NOT EXISTS (SELECT 1 FROM revoked WHERE key=?3)",
            )?;
            for event in events {
                added += insert.execute(params![
                    event.fingerprint()?,
                    tip + 1,
                    event.key,
                    event.receipt.observed_at.to_string(),
                    event.receipt.effective_at.map(|d| d.to_string()),
                    serde_json::to_string(event)?
                ])?;
            }
        }
        if let Some(cp) = checkpoint {
            tx.execute("INSERT INTO checkpoints VALUES (?1,?2) ON CONFLICT(feed) DO UPDATE SET cursor=excluded.cursor", params![cp.feed, cp.next])?;
        }
        let generation = if added == 0 { tip } else { tip + 1 };
        tx.execute("UPDATE meta SET head=?1,tip=?1", [generation])?;
        tx.commit()?;
        Ok((
            Head {
                generation,
                revocation_epoch: epoch,
            },
            added,
        ))
    }

    pub fn review(&mut self, mut review: Review) -> Result<Head> {
        if review.left > review.right {
            std::mem::swap(&mut review.left, &mut review.right);
        }
        if review.left == review.right
            || canonical_id(&review.left).as_deref() != Some(&review.left)
            || canonical_id(&review.right).as_deref() != Some(&review.right)
            || review.reason.trim().is_empty()
            || review.reason.len() > 2_048
        {
            return Err(Error::Invalid(
                "review needs two canonical source keys and a reason".into(),
            ));
        }
        let tx = self
            .sql
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (head, tip, epoch): (u64, u64, u64) =
            tx.query_row("SELECT head,tip,revocation_epoch FROM meta", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        if head != tip {
            return Err(Error::Conflict(
                "restore latest generation before reviewing".into(),
            ));
        }
        let generation = tip + 1;
        tx.execute(
            "INSERT INTO reviews VALUES (?1,?2,?3,?4,?5)",
            params![
                generation,
                review.left,
                review.right,
                review.observed_at.to_string(),
                serde_json::to_string(&review)?
            ],
        )?;
        tx.execute("UPDATE meta SET head=?1,tip=?1", [generation])?;
        tx.commit()?;
        Ok(Head {
            generation,
            revocation_epoch: epoch,
        })
    }

    pub fn checkout(&mut self, generation: Option<u64>) -> Result<Head> {
        let tx = self
            .sql
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let tip: u64 = tx.query_row("SELECT tip FROM meta", [], |r| r.get(0))?;
        let target = generation.unwrap_or(tip);
        if target > tip {
            return Err(Error::Missing(format!("generation {target}")));
        }
        tx.execute("UPDATE meta SET head=?1", [target])?;
        tx.commit()?;
        self.head()
    }

    pub fn revoke(&mut self, key: &str, reason: &str) -> Result<Head> {
        if canonical_id(key).as_deref() != Some(key)
            || reason.trim().is_empty()
            || reason.len() > 2_048
        {
            return Err(Error::Invalid(
                "revocation needs a canonical source key and a reason".into(),
            ));
        }
        let tx = self
            .sql
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let added = tx.execute(
            "INSERT OR IGNORE INTO revoked VALUES (?1,?2)",
            params![key, reason],
        )?;
        if added > 0 {
            tx.execute("DELETE FROM events WHERE key=?1", [key])?;
            tx.execute(
                "DELETE FROM reviews WHERE left_key=?1 OR right_key=?1",
                [key],
            )?;
            tx.execute("DELETE FROM prepared_index", [])?;
            tx.execute("UPDATE meta SET revocation_epoch=revocation_epoch+1", [])?;
        }
        tx.commit()?;
        self.head()
    }

    pub(crate) fn read_prepared(
        &self,
        head: &Head,
        as_of: Option<Date>,
        max_format: u16,
        max_bytes: usize,
        preceding: bool,
    ) -> Result<Option<PreparedBlob>> {
        Ok(self
            .sql
            .query_row(
                "SELECT generation,format,digest,payload FROM prepared_index
             JOIN meta ON prepared_index.revocation_epoch=meta.revocation_epoch
             WHERE slot=1 AND format BETWEEN 1 AND ?1
                 AND ((?6=0 AND generation=?2) OR (?6=1 AND generation<?2))
                 AND prepared_index.revocation_epoch=?3 AND as_of IS ?4 AND length(payload)<=?5",
                params![
                    max_format,
                    head.generation,
                    head.revocation_epoch,
                    as_of.map(|d| d.to_string()),
                    max_bytes,
                    preceding
                ],
                |r| {
                    Ok(PreparedBlob {
                        generation: r.get(0)?,
                        format: r.get(1)?,
                        digest: r.get(2)?,
                        payload: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn save_prepared(
        &mut self,
        head: &Head,
        as_of: Option<Date>,
        format: u16,
        digest: &str,
        payload: &[u8],
    ) -> Result<()> {
        let tx = self
            .sql
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (tip, epoch): (u64, u64) =
            tx.query_row("SELECT tip,revocation_epoch FROM meta", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        if head.revocation_epoch != epoch || head.generation > tip {
            return Err(Error::Conflict(
                "source rights or generation changed while preparing index".into(),
            ));
        }
        tx.execute(
            "INSERT OR REPLACE INTO prepared_index VALUES (1,?1,?2,?3,?4,?5,?6)",
            params![
                format,
                head.generation,
                head.revocation_epoch,
                as_of.map(|d| d.to_string()),
                digest,
                payload
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn clear_prepared(&mut self) -> Result<bool> {
        Ok(self.sql.execute("DELETE FROM prepared_index", [])? != 0)
    }

    pub fn history(
        &mut self,
        head: &Head,
        as_of: Option<Date>,
        keys: &[&str],
    ) -> Result<Vec<Revision>> {
        let tx = self.sql.transaction()?;
        let epoch: u64 = tx.query_row("SELECT revocation_epoch FROM meta", [], |r| r.get(0))?;
        if epoch != head.revocation_epoch {
            return Err(Error::Conflict(
                "source rights changed; reopen the view".into(),
            ));
        }
        let date = as_of.map(|d| d.to_string());
        let mut history = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT generation, payload FROM events
                 WHERE key=?1 AND generation<=?2 AND (?3 IS NULL OR effective<=?3)
                 ORDER BY COALESCE(effective,observed) DESC, observed DESC,generation DESC,rowid DESC
                 LIMIT 16",
            )?;
            for key in keys {
                let rows = stmt.query_map(params![key, head.generation, date], |r| {
                    Ok((r.get::<_, u64>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (generation, payload) = row?;
                    let event: Event = serde_json::from_str(&payload)?;
                    let (action, title) = match event.operation {
                        Operation::Upsert(record) => ("upsert", Some(record.title)),
                        Operation::Delete => ("delete", None),
                    };
                    history.push(Revision {
                        key: event.key,
                        generation,
                        receipt: event.receipt,
                        action,
                        title,
                    });
                }
            }
        }
        tx.commit()?;
        Ok(history)
    }

    pub fn view(&mut self, generation: Option<u64>, as_of: Option<Date>) -> Result<View> {
        let tx = self.sql.transaction()?;
        let (active, tip, revocation_epoch): (u64, u64, u64) =
            tx.query_row("SELECT head, tip, revocation_epoch FROM meta", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        let generation = generation.unwrap_or(active);
        if generation > tip {
            return Err(Error::Missing(format!("generation {generation}")));
        }
        let date = as_of.map(|d| d.to_string());
        let events = {
            let mut stmt = tx.prepare(
                "SELECT payload FROM (
                    SELECT payload, key, ROW_NUMBER() OVER (PARTITION BY key ORDER BY
                        COALESCE(effective, observed) DESC, observed DESC, generation DESC,
                        rowid DESC) AS ordinal
                    FROM events WHERE generation <= ?1 AND (?2 IS NULL OR effective <= ?2)
                ) WHERE ordinal=1 ORDER BY key",
            )?;
            let rows = stmt.query_map(params![generation, date], |r| r.get::<_, String>(0))?;
            rows.map(|row| Ok(serde_json::from_str::<Event>(&row?)?))
                .filter(|row| {
                    !matches!(
                        row,
                        Ok(Event {
                            operation: Operation::Delete,
                            ..
                        })
                    )
                })
                .collect::<Result<Vec<_>>>()?
        };
        let reviews = {
            let mut stmt = tx.prepare(
                "SELECT payload FROM (
                    SELECT payload, left_key, right_key, ROW_NUMBER() OVER (PARTITION BY left_key,right_key ORDER BY
                        observed DESC,generation DESC) AS ordinal
                    FROM reviews WHERE generation <= ?1 AND (?2 IS NULL OR observed <= ?2)
                ) WHERE ordinal=1 ORDER BY left_key,right_key",
            )?;
            let rows = stmt.query_map(params![generation, date], |r| r.get::<_, String>(0))?;
            rows.map(|row| Ok(serde_json::from_str::<Review>(&row?)?))
                .collect::<Result<Vec<_>>>()?
        };
        tx.commit()?;
        Ok(View {
            head: Head {
                generation,
                revocation_epoch,
            },
            as_of,
            events,
            reviews,
        })
    }
}
