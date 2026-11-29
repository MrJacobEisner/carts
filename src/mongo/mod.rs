//! Minimal MongoDB wire-protocol client.
//!
//! The official Rust driver requires MongoDB >= 3.6, but the Sock Shop stack runs `carts-db` on
//! `mongo:3.4`. This client speaks just enough of the protocol for the carts service: commands are
//! sent with `OP_QUERY` against `<db>.$cmd` on servers older than 3.6 (wire version < 6) and with
//! `OP_MSG` on newer servers, so it works against both old and current MongoDB releases.

mod wire;

use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use bson::{Bson, Document, doc};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio::time::timeout;

pub use wire::{OP_MSG, OP_QUERY, OP_REPLY};

const OP_MSG_MIN_WIRE_VERSION: i32 = 6;

#[derive(Clone, Debug)]
pub struct ClientOptions {
    /// `host:port` of the MongoDB server.
    pub address: String,
    pub max_pool_size: usize,
    pub connect_timeout: Duration,
    pub operation_timeout: Duration,
}

impl ClientOptions {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            max_pool_size: 64,
            connect_timeout: Duration::from_secs(10),
            operation_timeout: Duration::from_secs(30),
        }
    }
}

struct Connection {
    stream: TcpStream,
    use_op_msg: bool,
}

pub struct Client {
    options: ClientOptions,
    idle: Mutex<Vec<Connection>>,
    permits: Semaphore,
    request_id: AtomicI32,
}

impl Client {
    pub fn new(options: ClientOptions) -> Self {
        let permits = Semaphore::new(options.max_pool_size.max(1));
        Self {
            options,
            idle: Mutex::new(Vec::new()),
            permits,
            request_id: AtomicI32::new(1),
        }
    }

    fn next_request_id(&self) -> i32 {
        self.request_id.fetch_add(1, Ordering::Relaxed)
    }

    async fn connect(&self) -> Result<Connection> {
        let stream = timeout(
            self.options.connect_timeout,
            TcpStream::connect(&self.options.address),
        )
        .await
        .map_err(|_| anyhow!("timed out connecting to mongo at {}", self.options.address))?
        .with_context(|| format!("connecting to mongo at {}", self.options.address))?;
        stream.set_nodelay(true).ok();
        let mut conn = Connection {
            stream,
            use_op_msg: false,
        };
        let hello = timeout(
            self.options.connect_timeout,
            self.round_trip(&mut conn, "admin", doc! { "isMaster": 1 }),
        )
        .await
        .map_err(|_| anyhow!("timed out during mongo handshake"))??;
        check_ok(&hello)?;
        let max_wire = hello
            .get("maxWireVersion")
            .and_then(bson_to_i64)
            .unwrap_or(0);
        conn.use_op_msg = max_wire >= i64::from(OP_MSG_MIN_WIRE_VERSION);
        Ok(conn)
    }

    async fn round_trip(&self, conn: &mut Connection, db: &str, cmd: Document) -> Result<Document> {
        let request_id = self.next_request_id();
        let message = if conn.use_op_msg {
            let mut cmd = cmd;
            cmd.insert("$db", db);
            wire::encode_op_msg(request_id, &cmd)?
        } else {
            wire::encode_op_query(request_id, &format!("{db}.$cmd"), &cmd)?
        };
        wire::write_message(&mut conn.stream, &message).await?;
        let (response_to, op_code, body) = wire::read_message(&mut conn.stream).await?;
        if response_to != request_id {
            bail!("mongo reply for request {response_to}, expected {request_id}");
        }
        wire::decode_reply(op_code, &body)
    }

    /// Runs a database command and returns the server's reply. Replies with `ok != 1` or
    /// `writeErrors` are turned into errors.
    pub async fn run_command(&self, db: &str, cmd: Document) -> Result<Document> {
        let _permit = self.permits.acquire().await?;
        let mut attempt = 0;
        loop {
            attempt += 1;
            let pooled = self.idle.lock().expect("pool lock").pop();
            let reused = pooled.is_some();
            let mut conn = match pooled {
                Some(c) => c,
                None => self.connect().await?,
            };
            let result = timeout(
                self.options.operation_timeout,
                self.round_trip(&mut conn, db, cmd.clone()),
            )
            .await
            .map_err(|_| anyhow!("mongo operation timed out"))
            .and_then(|r| r);
            match result {
                Ok(reply) => {
                    self.idle.lock().expect("pool lock").push(conn);
                    check_ok(&reply)?;
                    return Ok(reply);
                }
                // A pooled connection may have been closed by the server (e.g. a mongo restart);
                // retry once on a fresh connection. All writes used by this service are
                // idempotent (upsert/delete by _id), so a retry is safe.
                Err(e) if reused && attempt == 1 => {
                    tracing::debug!("retrying mongo command on new connection: {e:#}");
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Runs a `find` command and drains the cursor.
    pub async fn find(
        &self,
        db: &str,
        collection: &str,
        filter: Document,
        sort: Option<Document>,
        skip: Option<i64>,
        limit: Option<i64>,
    ) -> Result<Vec<Document>> {
        let mut cmd = doc! { "find": collection, "filter": filter };
        if let Some(sort) = sort {
            cmd.insert("sort", sort);
        }
        if let Some(skip) = skip.filter(|s| *s > 0) {
            cmd.insert("skip", skip);
        }
        if let Some(limit) = limit.filter(|l| *l > 0) {
            cmd.insert("limit", limit);
        }
        let reply = self.run_command(db, cmd).await?;
        let cursor = reply
            .get_document("cursor")
            .context("find reply has no cursor")?;
        let mut docs = batch(cursor, "firstBatch")?;
        let mut cursor_id = cursor.get("id").and_then(bson_to_i64).unwrap_or(0);
        while cursor_id != 0 {
            let reply = self
                .run_command(db, doc! { "getMore": cursor_id, "collection": collection })
                .await?;
            let cursor = reply
                .get_document("cursor")
                .context("getMore reply has no cursor")?;
            docs.extend(batch(cursor, "nextBatch")?);
            cursor_id = cursor.get("id").and_then(bson_to_i64).unwrap_or(0);
        }
        Ok(docs)
    }

    /// Replaces the document with the same `_id`, inserting it if it does not exist.
    pub async fn upsert_by_id(&self, db: &str, collection: &str, document: Document) -> Result<()> {
        let id = document
            .get("_id")
            .cloned()
            .context("document has no _id")?;
        self.run_command(
            db,
            doc! {
                "update": collection,
                "updates": [ { "q": { "_id": id }, "u": document, "upsert": true } ],
            },
        )
        .await?;
        Ok(())
    }

    pub async fn delete_by_id(&self, db: &str, collection: &str, id: Bson) -> Result<()> {
        self.run_command(
            db,
            doc! { "delete": collection, "deletes": [ { "q": { "_id": id }, "limit": 1 } ] },
        )
        .await?;
        Ok(())
    }

    pub async fn count(&self, db: &str, collection: &str, query: Document) -> Result<u64> {
        let reply = self
            .run_command(db, doc! { "count": collection, "query": query })
            .await?;
        Ok(reply.get("n").and_then(bson_to_i64).unwrap_or(0).max(0) as u64)
    }
}

fn batch(cursor: &Document, key: &str) -> Result<Vec<Document>> {
    Ok(cursor
        .get_array(key)
        .with_context(|| format!("cursor has no {key}"))?
        .iter()
        .filter_map(|b| b.as_document().cloned())
        .collect())
}

pub fn bson_to_i64(value: &Bson) -> Option<i64> {
    match value {
        Bson::Int32(v) => Some(i64::from(*v)),
        Bson::Int64(v) => Some(*v),
        Bson::Double(v) => Some(*v as i64),
        _ => None,
    }
}

pub fn check_ok(reply: &Document) -> Result<()> {
    let ok = reply.get("ok").map(|v| match v {
        Bson::Double(d) => *d == 1.0,
        Bson::Int32(i) => *i == 1,
        Bson::Int64(i) => *i == 1,
        Bson::Boolean(b) => *b,
        _ => false,
    });
    if ok != Some(true) {
        let msg = reply.get_str("errmsg").unwrap_or("unknown error");
        bail!("mongo command failed: {msg}");
    }
    if let Ok(errors) = reply.get_array("writeErrors")
        && let Some(first) = errors.first().and_then(Bson::as_document)
    {
        let msg = first.get_str("errmsg").unwrap_or("unknown write error");
        bail!("mongo write failed: {msg}");
    }
    if let Ok(wce) = reply.get_document("writeConcernError") {
        let msg = wce
            .get_str("errmsg")
            .unwrap_or("unknown write concern error");
        bail!("mongo write concern failed: {msg}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_ok_accepts_double_and_int() {
        assert!(check_ok(&doc! { "ok": 1.0 }).is_ok());
        assert!(check_ok(&doc! { "ok": 1 }).is_ok());
        assert!(check_ok(&doc! { "ok": 0.0, "errmsg": "boom" }).is_err());
        assert!(check_ok(&doc! {}).is_err());
    }

    #[test]
    fn check_ok_reports_write_errors() {
        let reply = doc! { "ok": 1, "writeErrors": [ { "index": 0, "errmsg": "dup key" } ] };
        let err = check_ok(&reply).unwrap_err().to_string();
        assert!(err.contains("dup key"), "{err}");
        let reply = doc! { "ok": 1, "n": 1, "writeConcernError": { "code": 64, "errmsg": "waiting for replication timed out" } };
        assert!(check_ok(&reply).is_err());
    }

    #[test]
    fn bson_numbers_convert() {
        assert_eq!(bson_to_i64(&Bson::Int32(3)), Some(3));
        assert_eq!(bson_to_i64(&Bson::Int64(4)), Some(4));
        assert_eq!(bson_to_i64(&Bson::Double(5.0)), Some(5));
        assert_eq!(bson_to_i64(&Bson::String("x".into())), None);
    }
}
