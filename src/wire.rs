//! Minimal MongoDB wire-protocol client.
//!
//! The official Rust driver (2.x and 3.x) speaks only OP_MSG, which mongo:3.4
//! (maxWireVersion 5) rejects with "cannot translate opcode 2013". This client
//! negotiates per connection instead: commands are sent as OP_QUERY against
//! `<db>.$cmd` to servers older than 3.6 and as OP_MSG to newer servers (which
//! removed OP_QUERY commands in 6.0). Authentication and TLS are not supported,
//! matching the unauthenticated plain-TCP setup of the Java service.

use bson::{doc, Bson, Document};
use std::fmt;
use std::io;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

const OP_REPLY: i32 = 1;
const OP_QUERY: i32 = 2004;
const OP_MSG: i32 = 2013;
const QUERY_FAILURE_FLAG: i32 = 1 << 1;
const OP_MSG_MIN_WIRE_VERSION: i64 = 6;
const MAX_MESSAGE_BYTES: usize = 48_000_000;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Timeout,
    Protocol(String),
    Server { code: i64, message: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "mongo I/O error: {e}"),
            Error::Timeout => write!(f, "mongo operation timed out"),
            Error::Protocol(m) => write!(f, "mongo protocol error: {m}"),
            Error::Server { code, message } => write!(f, "mongo server error {code}: {message}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<bson::ser::Error> for Error {
    fn from(e: bson::ser::Error) -> Self {
        Error::Protocol(e.to_string())
    }
}

impl From<bson::de::Error> for Error {
    fn from(e: bson::de::Error) -> Self {
        Error::Protocol(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

struct Conn {
    stream: TcpStream,
    op_msg: bool,
}

/// Pooled connection to a single MongoDB server, bound to one database.
pub struct Client {
    addr: String,
    db: String,
    timeout: Duration,
    idle: Mutex<Vec<Conn>>,
    permits: Semaphore,
    next_request_id: AtomicI32,
}

impl Client {
    pub fn new(
        addr: impl Into<String>,
        db: impl Into<String>,
        max_connections: usize,
        timeout: Duration,
    ) -> Self {
        Client {
            addr: addr.into(),
            db: db.into(),
            timeout,
            idle: Mutex::new(Vec::new()),
            permits: Semaphore::new(max_connections.max(1)),
            next_request_id: AtomicI32::new(1),
        }
    }

    pub fn database(&self) -> &str {
        &self.db
    }

    /// Runs a database command and returns the reply once `ok` and any write errors have been checked.
    pub async fn command(&self, cmd: Document) -> Result<Document> {
        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| Error::Protocol("connection pool closed".into()))?;
        let reply = tokio::time::timeout(self.timeout, self.run(&cmd))
            .await
            .map_err(|_| Error::Timeout)??;
        check_reply(&reply)?;
        Ok(reply)
    }

    async fn run(&self, cmd: &Document) -> Result<Document> {
        let pooled = self.idle.lock().expect("pool lock").pop();
        if let Some(mut conn) = pooled {
            match self.roundtrip(&mut conn, &self.db, cmd).await {
                Ok(reply) => {
                    self.release(conn);
                    return Ok(reply);
                }
                // The server may have closed an idle connection; retry once on a fresh one.
                Err(Error::Io(e)) => {
                    tracing::debug!(error = %e, "pooled mongo connection failed, reconnecting")
                }
                Err(e) => return Err(e),
            }
        }
        let mut conn = self.connect().await?;
        let reply = self.roundtrip(&mut conn, &self.db, cmd).await?;
        self.release(conn);
        Ok(reply)
    }

    fn release(&self, conn: Conn) {
        self.idle.lock().expect("pool lock").push(conn);
    }

    async fn connect(&self) -> Result<Conn> {
        let stream = TcpStream::connect(&self.addr).await?;
        stream.set_nodelay(true)?;
        let mut conn = Conn {
            stream,
            op_msg: false,
        };
        // Every server version accepts isMaster over OP_QUERY, so it is safe for the handshake.
        let hello = self
            .roundtrip(&mut conn, "admin", &doc! { "isMaster": 1 })
            .await?;
        check_reply(&hello)?;
        let wire_version = hello.get("maxWireVersion").and_then(as_i64).unwrap_or(0);
        conn.op_msg = wire_version >= OP_MSG_MIN_WIRE_VERSION;
        tracing::debug!(addr = %self.addr, wire_version, op_msg = conn.op_msg, "connected to mongo");
        Ok(conn)
    }

    async fn roundtrip(&self, conn: &mut Conn, db: &str, cmd: &Document) -> Result<Document> {
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        let message = if conn.op_msg {
            encode_op_msg(request_id, db, cmd)?
        } else {
            encode_op_query(request_id, db, cmd)?
        };
        conn.stream.write_all(&message).await?;

        let mut header = [0u8; 16];
        conn.stream.read_exact(&mut header).await?;
        let length = i32_at(&header, 0) as usize;
        if !(16..=MAX_MESSAGE_BYTES).contains(&length) {
            return Err(Error::Protocol(format!("invalid message length {length}")));
        }
        if i32_at(&header, 8) != request_id {
            return Err(Error::Protocol("reply does not match request".into()));
        }
        let mut body = vec![0u8; length - 16];
        conn.stream.read_exact(&mut body).await?;
        match i32_at(&header, 12) {
            OP_REPLY => decode_op_reply(&body),
            OP_MSG => decode_op_msg(&body),
            op => Err(Error::Protocol(format!("unexpected opcode {op}"))),
        }
    }

    /// Runs a `find` command and drains the cursor.
    pub async fn find(
        &self,
        collection: &str,
        filter: Document,
        limit: Option<i64>,
    ) -> Result<Vec<Document>> {
        let mut cmd = doc! { "find": collection, "filter": filter };
        if let Some(limit) = limit {
            cmd.insert("limit", limit);
            cmd.insert("singleBatch", true);
        }
        let reply = self.command(cmd).await?;
        let (mut docs, mut cursor_id) = read_cursor(&reply, "firstBatch")?;
        while cursor_id != 0 {
            let reply = self
                .command(doc! { "getMore": cursor_id, "collection": collection })
                .await?;
            let (batch, next) = read_cursor(&reply, "nextBatch")?;
            docs.extend(batch);
            cursor_id = next;
        }
        Ok(docs)
    }

    pub async fn update_one(
        &self,
        collection: &str,
        query: Document,
        update: Document,
        upsert: bool,
    ) -> Result<Document> {
        self.command(doc! {
            "update": collection,
            "updates": [{ "q": query, "u": update, "upsert": upsert, "multi": false }],
        })
        .await
    }

    pub async fn delete_one(&self, collection: &str, query: Document) -> Result<Document> {
        self.command(doc! { "delete": collection, "deletes": [{ "q": query, "limit": 1 }] })
            .await
    }

    /// Runs `findAndModify` and returns the post-update document, if one matched.
    pub async fn find_and_update(
        &self,
        collection: &str,
        query: Document,
        update: Document,
    ) -> Result<Option<Document>> {
        let reply = self
            .command(
                doc! { "findAndModify": collection, "query": query, "update": update, "new": true },
            )
            .await?;
        Ok(match reply.get("value") {
            Some(Bson::Document(d)) => Some(d.clone()),
            _ => None,
        })
    }
}

fn read_cursor(reply: &Document, batch: &str) -> Result<(Vec<Document>, i64)> {
    let cursor = reply
        .get_document("cursor")
        .map_err(|_| Error::Protocol("reply without cursor".into()))?;
    let docs = cursor
        .get_array(batch)
        .map_err(|_| Error::Protocol(format!("cursor without {batch}")))?
        .iter()
        .filter_map(|b| match b {
            Bson::Document(d) => Some(d.clone()),
            _ => None,
        })
        .collect();
    let id = cursor.get("id").and_then(as_i64).unwrap_or(0);
    Ok((docs, id))
}

fn i32_at(buf: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(buf[at..at + 4].try_into().expect("4 bytes"))
}

fn write_header(mut buf: Vec<u8>, request_id: i32, op_code: i32) -> Vec<u8> {
    let length = buf.len() as i32;
    buf[0..4].copy_from_slice(&length.to_le_bytes());
    buf[4..8].copy_from_slice(&request_id.to_le_bytes());
    buf[8..12].copy_from_slice(&0i32.to_le_bytes());
    buf[12..16].copy_from_slice(&op_code.to_le_bytes());
    buf
}

fn encode_op_query(request_id: i32, db: &str, cmd: &Document) -> Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(&[0u8; 16]);
    buf.extend_from_slice(&0i32.to_le_bytes()); // flags
    buf.extend_from_slice(db.as_bytes());
    buf.extend_from_slice(b".$cmd\0");
    buf.extend_from_slice(&0i32.to_le_bytes()); // numberToSkip
    buf.extend_from_slice(&(-1i32).to_le_bytes()); // numberToReturn
    cmd.to_writer(&mut buf)?;
    Ok(write_header(buf, request_id, OP_QUERY))
}

fn encode_op_msg(request_id: i32, db: &str, cmd: &Document) -> Result<Vec<u8>> {
    let mut cmd = cmd.clone();
    cmd.insert("$db", db);
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(&[0u8; 16]);
    buf.extend_from_slice(&0u32.to_le_bytes()); // flagBits
    buf.push(0); // section kind 0: body
    cmd.to_writer(&mut buf)?;
    Ok(write_header(buf, request_id, OP_MSG))
}

fn decode_op_reply(body: &[u8]) -> Result<Document> {
    if body.len() < 20 {
        return Err(Error::Protocol("short OP_REPLY".into()));
    }
    let flags = i32_at(body, 0);
    if i32_at(body, 16) < 1 {
        return Err(Error::Protocol("OP_REPLY without documents".into()));
    }
    let doc = Document::from_reader(&body[20..])?;
    if flags & QUERY_FAILURE_FLAG != 0 {
        return Err(Error::Server {
            code: doc.get("code").and_then(as_i64).unwrap_or(0),
            message: doc.get_str("$err").unwrap_or("query failure").to_owned(),
        });
    }
    Ok(doc)
}

fn decode_op_msg(body: &[u8]) -> Result<Document> {
    if body.len() < 5 || body[4] != 0 {
        return Err(Error::Protocol("unsupported OP_MSG reply".into()));
    }
    Ok(Document::from_reader(&body[5..])?)
}

fn check_reply(reply: &Document) -> Result<()> {
    let server_error = |d: &Document| Error::Server {
        code: d.get("code").and_then(as_i64).unwrap_or(0),
        message: d.get_str("errmsg").unwrap_or("command failed").to_owned(),
    };
    if reply.get("ok").and_then(as_f64) != Some(1.0) {
        return Err(server_error(reply));
    }
    if let Ok(errors) = reply.get_array("writeErrors") {
        if let Some(Bson::Document(e)) = errors.first() {
            return Err(server_error(e));
        }
    }
    if let Ok(e) = reply.get_document("writeConcernError") {
        return Err(server_error(e));
    }
    Ok(())
}

pub fn as_i64(value: &Bson) -> Option<i64> {
    match value {
        Bson::Int32(v) => Some(i64::from(*v)),
        Bson::Int64(v) => Some(*v),
        Bson::Double(v) if v.is_finite() => Some(*v as i64),
        _ => None,
    }
}

pub fn as_f64(value: &Bson) -> Option<f64> {
    match value {
        Bson::Double(v) => Some(*v),
        Bson::Int32(v) => Some(f64::from(*v)),
        Bson::Int64(v) => Some(*v as f64),
        Bson::Boolean(v) => Some(if *v { 1.0 } else { 0.0 }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_query_layout() {
        let msg = encode_op_query(7, "data", &doc! { "ping": 1 }).unwrap();
        assert_eq!(i32_at(&msg, 0) as usize, msg.len());
        assert_eq!(i32_at(&msg, 4), 7);
        assert_eq!(i32_at(&msg, 12), OP_QUERY);
        assert_eq!(&msg[20..30], b"data.$cmd\0");
        assert_eq!(i32_at(&msg, 34), -1);
        assert_eq!(
            Document::from_reader(&msg[38..]).unwrap(),
            doc! { "ping": 1 }
        );
    }

    #[test]
    fn op_msg_layout_adds_db() {
        let msg = encode_op_msg(9, "data", &doc! { "ping": 1 }).unwrap();
        assert_eq!(i32_at(&msg, 12), OP_MSG);
        assert_eq!(msg[20], 0);
        assert_eq!(
            Document::from_reader(&msg[21..]).unwrap(),
            doc! { "ping": 1, "$db": "data" }
        );
    }

    #[test]
    fn reply_checks() {
        assert!(check_reply(&doc! { "ok": 1.0 }).is_ok());
        assert!(check_reply(&doc! { "ok": 1 }).is_ok());
        assert!(matches!(
            check_reply(&doc! { "ok": 0.0, "errmsg": "boom", "code": 2 }),
            Err(Error::Server { code: 2, .. })
        ));
        let write_error =
            doc! { "ok": 1, "writeErrors": [{ "index": 0, "code": 11000, "errmsg": "dup" }] };
        assert!(matches!(
            check_reply(&write_error),
            Err(Error::Server { code: 11000, .. })
        ));
    }

    #[test]
    fn decode_failed_query() {
        let mut body = Vec::new();
        body.extend_from_slice(&QUERY_FAILURE_FLAG.to_le_bytes());
        body.extend_from_slice(&0i64.to_le_bytes());
        body.extend_from_slice(&0i32.to_le_bytes());
        body.extend_from_slice(&1i32.to_le_bytes());
        doc! { "$err": "bad", "code": 13 }
            .to_writer(&mut body)
            .unwrap();
        assert!(matches!(
            decode_op_reply(&body),
            Err(Error::Server { code: 13, .. })
        ));
    }
}
