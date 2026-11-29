//! A deliberately small MongoDB client.
//!
//! Why not the official `mongodb` crate? Every published version of it
//! (1.x, 2.x and 3.x) speaks only `OP_MSG`, which MongoDB 3.4 — the version
//! the Sock Shop deployments run for `carts-db` — rejects ("cannot translate
//! opcode 2013"). This client negotiates the protocol at connect time:
//!
//! * `maxWireVersion >= 6` (MongoDB 3.6 and newer): commands use `OP_MSG`.
//! * otherwise (MongoDB 3.4 and older): commands use `OP_QUERY` on `db.$cmd`.
//!
//! It only supports what this service needs: a single unauthenticated,
//! non-TLS server, a small connection pool and the `find`/`getMore`,
//! `insert`, `update`, `delete` and `buildInfo` commands.

pub mod wire;

use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use bson::{Bson, Document, doc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

#[derive(Debug, thiserror::Error)]
pub enum MongoError {
    #[error("i/o error talking to MongoDB at {addr}: {source}")]
    Io {
        addr: String,
        #[source]
        source: std::io::Error,
    },
    #[error("timed out after {0:?} talking to MongoDB")]
    Timeout(Duration),
    #[error("MongoDB protocol error: {0}")]
    Protocol(String),
    #[error("MongoDB command failed (code {code}): {message}")]
    Command { code: i32, message: String },
    #[error("invalid MongoDB URI: {0}")]
    InvalidUri(String),
}

/// Where to connect, parsed from a `mongodb://` URI or individual settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MongoConfig {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub timeout: Duration,
}

pub const DEFAULT_PORT: u16 = 27017;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

impl MongoConfig {
    /// Parses `mongodb://[user:pass@]host[:port][,host2...][/database][?options]`.
    /// Only the first host is used. Credentials are not supported.
    pub fn from_uri(uri: &str, default_db: &str) -> Result<MongoConfig, MongoError> {
        let rest = uri
            .strip_prefix("mongodb://")
            .ok_or_else(|| MongoError::InvalidUri(format!("{uri}: must start with mongodb://")))?;
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, db) = rest.split_once('/').unwrap_or((rest, ""));
        if authority.contains('@') {
            return Err(MongoError::InvalidUri(
                "credentials in the URI are not supported".to_string(),
            ));
        }
        let first = authority.split(',').next().unwrap_or("");
        let (host, port) = split_host_port(first)?;
        let mut timeout = DEFAULT_TIMEOUT;
        for kv in query.split('&') {
            if let Some(v) = kv
                .strip_prefix("serverSelectionTimeoutMS=")
                .or_else(|| kv.strip_prefix("connectTimeoutMS="))
                && let Ok(ms) = v.parse::<u64>()
            {
                timeout = Duration::from_millis(ms);
            }
        }
        Ok(MongoConfig {
            host,
            port,
            database: if db.is_empty() {
                default_db.to_string()
            } else {
                db.to_string()
            },
            timeout,
        })
    }

    /// Builds a config from a `host` or `host:port` string.
    pub fn from_host(host: &str, database: &str) -> Result<MongoConfig, MongoError> {
        let (host, port) = split_host_port(host)?;
        Ok(MongoConfig {
            host,
            port,
            database: database.to_string(),
            timeout: DEFAULT_TIMEOUT,
        })
    }

    pub fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

fn split_host_port(s: &str) -> Result<(String, u16), MongoError> {
    if s.is_empty() {
        return Err(MongoError::InvalidUri("missing host".to_string()));
    }
    let parse_port = |p: &str| {
        p.parse::<u16>()
            .map_err(|_| MongoError::InvalidUri(format!("invalid port in {s}")))
    };
    if let Some(rest) = s.strip_prefix('[') {
        // IPv6 literal: [::1] or [::1]:27017
        let (h, after) = rest
            .split_once(']')
            .ok_or_else(|| MongoError::InvalidUri(format!("invalid host {s}")))?;
        let port = match after.strip_prefix(':') {
            Some(p) => parse_port(p)?,
            None => DEFAULT_PORT,
        };
        return Ok((h.to_string(), port));
    }
    match s.split_once(':') {
        Some((h, p)) if !h.is_empty() => Ok((h.to_string(), parse_port(p)?)),
        Some(_) => Err(MongoError::InvalidUri(format!("invalid host {s}"))),
        None => Ok((s.to_string(), DEFAULT_PORT)),
    }
}

struct Connection {
    stream: TcpStream,
    op_msg: bool,
}

/// A pooled client for one MongoDB server and database.
pub struct Client {
    config: MongoConfig,
    pool: Mutex<Vec<Connection>>,
    max_idle: usize,
    next_request_id: AtomicI32,
}

impl Client {
    /// Creates a client. No connection is made until the first command,
    /// so the service can start before the database is reachable.
    pub fn new(config: MongoConfig) -> Client {
        Client {
            config,
            pool: Mutex::new(Vec::new()),
            max_idle: 16,
            next_request_id: AtomicI32::new(1),
        }
    }

    pub fn database(&self) -> &str {
        &self.config.database
    }

    fn request_id(&self) -> i32 {
        self.next_request_id.fetch_add(1, Ordering::Relaxed)
    }

    fn io_err(&self, source: std::io::Error) -> MongoError {
        MongoError::Io {
            addr: self.config.address(),
            source,
        }
    }

    async fn round_trip(
        &self,
        conn: &mut Connection,
        db: &str,
        cmd: &Document,
    ) -> Result<Document, MongoError> {
        let id = self.request_id();
        let msg = if conn.op_msg {
            wire::encode_op_msg(id, db, cmd)?
        } else {
            wire::encode_op_query(id, db, cmd)?
        };
        conn.stream
            .write_all(&msg)
            .await
            .map_err(|e| self.io_err(e))?;
        loop {
            let mut header = [0u8; wire::HEADER_LEN];
            conn.stream
                .read_exact(&mut header)
                .await
                .map_err(|e| self.io_err(e))?;
            let h = wire::Header::parse(&header);
            if h.message_length < wire::HEADER_LEN as i32 || h.message_length > 48 * 1024 * 1024 {
                return Err(MongoError::Protocol(format!(
                    "invalid message length {}",
                    h.message_length
                )));
            }
            let mut body = vec![0u8; h.message_length as usize - wire::HEADER_LEN];
            conn.stream
                .read_exact(&mut body)
                .await
                .map_err(|e| self.io_err(e))?;
            if h.response_to != id {
                // Not ours (should not happen on a non-pipelined connection).
                continue;
            }
            return wire::decode_reply(h.op_code, &body);
        }
    }

    async fn connect(&self) -> Result<Connection, MongoError> {
        let stream = TcpStream::connect(self.config.address())
            .await
            .map_err(|e| self.io_err(e))?;
        let _ = stream.set_nodelay(true);
        // The handshake always uses OP_QUERY, which every server version
        // accepts for isMaster.
        let mut conn = Connection {
            stream,
            op_msg: false,
        };
        let hello = doc! {
            "isMaster": 1,
            "client": {
                "application": { "name": "carts" },
                "driver": { "name": "carts-rs", "version": env!("CARGO_PKG_VERSION") },
                "os": { "type": std::env::consts::OS },
            },
        };
        let reply = self.round_trip(&mut conn, "admin", &hello).await?;
        check_ok(&reply)?;
        let max_wire = reply.get("maxWireVersion").and_then(as_i64).unwrap_or(0);
        conn.op_msg = max_wire >= 6;
        tracing::debug!(max_wire, op_msg = conn.op_msg, "connected to MongoDB");
        Ok(conn)
    }

    fn checkout(&self) -> Option<Connection> {
        self.pool.lock().ok().and_then(|mut p| p.pop())
    }

    fn checkin(&self, conn: Connection) {
        if let Ok(mut p) = self.pool.lock()
            && p.len() < self.max_idle
        {
            p.push(conn);
        }
    }

    async fn run_once(
        &self,
        conn: Option<Connection>,
        db: &str,
        cmd: &Document,
    ) -> Result<Document, MongoError> {
        let mut conn = match conn {
            Some(c) => c,
            None => self.connect().await?,
        };
        let reply = self.round_trip(&mut conn, db, cmd).await?;
        // Only return connections that completed a full exchange.
        self.checkin(conn);
        Ok(reply)
    }

    /// Runs a command against `db` and returns the reply if `ok: 1`.
    pub async fn run_command_on(&self, db: &str, cmd: Document) -> Result<Document, MongoError> {
        let t = self.config.timeout;
        let pooled = self.checkout();
        let reused = pooled.is_some();
        let first = timeout(t, self.run_once(pooled, db, &cmd))
            .await
            .unwrap_or(Err(MongoError::Timeout(t)));
        let reply = match first {
            // A pooled connection may have been closed by the server while
            // idle; retry once on a fresh connection.
            Err(MongoError::Io { .. }) if reused => timeout(t, self.run_once(None, db, &cmd))
                .await
                .unwrap_or(Err(MongoError::Timeout(t)))?,
            other => other?,
        };
        check_ok(&reply)?;
        Ok(reply)
    }

    /// Runs a command against the configured database.
    pub async fn run_command(&self, cmd: Document) -> Result<Document, MongoError> {
        let db = self.config.database.clone();
        self.run_command_on(&db, cmd).await
    }

    /// `find` with cursor iteration via `getMore`.
    pub async fn find(
        &self,
        collection: &str,
        filter: Document,
        limit: Option<i64>,
    ) -> Result<Vec<Document>, MongoError> {
        let mut cmd = doc! { "find": collection, "filter": filter };
        if let Some(l) = limit {
            cmd.insert("limit", l);
            cmd.insert("singleBatch", true);
        }
        let reply = self.run_command(cmd).await?;
        let mut cursor = reply
            .get_document("cursor")
            .map_err(|_| MongoError::Protocol("find reply without cursor".into()))?
            .clone();
        let mut out = take_batch(&cursor, "firstBatch");
        loop {
            let id = cursor.get("id").and_then(as_i64).unwrap_or(0);
            if id == 0 {
                break;
            }
            let reply = self
                .run_command(doc! { "getMore": id, "collection": collection })
                .await?;
            cursor = reply
                .get_document("cursor")
                .map_err(|_| MongoError::Protocol("getMore reply without cursor".into()))?
                .clone();
            out.extend(take_batch(&cursor, "nextBatch"));
        }
        Ok(out)
    }

    pub async fn find_one(
        &self,
        collection: &str,
        filter: Document,
    ) -> Result<Option<Document>, MongoError> {
        Ok(self
            .find(collection, filter, Some(1))
            .await?
            .into_iter()
            .next())
    }

    pub async fn insert_one(&self, collection: &str, document: Document) -> Result<(), MongoError> {
        let reply = self
            .run_command(doc! { "insert": collection, "documents": [document] })
            .await?;
        check_write(&reply).map(|_| ())
    }

    /// Returns the number of matched documents.
    pub async fn update_one(
        &self,
        collection: &str,
        filter: Document,
        update: Document,
        upsert: bool,
    ) -> Result<i64, MongoError> {
        let reply = self
            .run_command(doc! {
                "update": collection,
                "updates": [{ "q": filter, "u": update, "upsert": upsert, "multi": false }],
            })
            .await?;
        check_write(&reply)
    }

    /// Returns the number of deleted documents.
    pub async fn delete_one(&self, collection: &str, filter: Document) -> Result<i64, MongoError> {
        let reply = self
            .run_command(doc! { "delete": collection, "deletes": [{ "q": filter, "limit": 1 }] })
            .await?;
        check_write(&reply)
    }
}

fn take_batch(cursor: &Document, key: &str) -> Vec<Document> {
    cursor
        .get_array(key)
        .map(|a| a.iter().filter_map(|b| b.as_document().cloned()).collect())
        .unwrap_or_default()
}

pub(crate) fn as_i64(b: &Bson) -> Option<i64> {
    match b {
        Bson::Int32(v) => Some(*v as i64),
        Bson::Int64(v) => Some(*v),
        Bson::Double(v) => Some(*v as i64),
        _ => None,
    }
}

fn check_ok(reply: &Document) -> Result<(), MongoError> {
    let ok = reply.get("ok").and_then(as_i64).unwrap_or(0);
    if ok == 1 {
        Ok(())
    } else {
        Err(MongoError::Command {
            code: reply.get("code").and_then(as_i64).unwrap_or(0) as i32,
            message: reply
                .get_str("errmsg")
                .unwrap_or("command failed")
                .to_string(),
        })
    }
}

fn check_write(reply: &Document) -> Result<i64, MongoError> {
    if let Ok(errors) = reply.get_array("writeErrors")
        && let Some(Bson::Document(e)) = errors.first()
    {
        return Err(MongoError::Command {
            code: e.get("code").and_then(as_i64).unwrap_or(0) as i32,
            message: e.get_str("errmsg").unwrap_or("write error").to_string(),
        });
    }
    if let Ok(e) = reply.get_document("writeConcernError") {
        return Err(MongoError::Command {
            code: e.get("code").and_then(as_i64).unwrap_or(0) as i32,
            message: e
                .get_str("errmsg")
                .unwrap_or("write concern error")
                .to_string(),
        });
    }
    Ok(reply.get("n").and_then(as_i64).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uris() {
        let c = MongoConfig::from_uri("mongodb://carts-db:27017/data", "x").unwrap();
        assert_eq!(
            (c.host.as_str(), c.port, c.database.as_str()),
            ("carts-db", 27017, "data")
        );

        let c = MongoConfig::from_uri("mongodb://localhost", "data").unwrap();
        assert_eq!(
            (c.host.as_str(), c.port, c.database.as_str()),
            ("localhost", 27017, "data")
        );

        let c = MongoConfig::from_uri(
            "mongodb://h1:1234,h2:5678/?serverSelectionTimeoutMS=500",
            "data",
        )
        .unwrap();
        assert_eq!(
            (c.host.as_str(), c.port, c.database.as_str()),
            ("h1", 1234, "data")
        );
        assert_eq!(c.timeout, Duration::from_millis(500));

        let c = MongoConfig::from_uri("mongodb://[::1]:27018/carts", "data").unwrap();
        assert_eq!(
            (c.host.as_str(), c.port, c.database.as_str()),
            ("::1", 27018, "carts")
        );

        let c = MongoConfig::from_uri("mongodb://h?connectTimeoutMS=50", "data").unwrap();
        assert_eq!((c.host.as_str(), c.database.as_str()), ("h", "data"));
        assert_eq!(c.timeout, Duration::from_millis(50));

        assert!(MongoConfig::from_uri("http://x", "d").is_err());
        assert!(MongoConfig::from_uri("mongodb://u:p@h/d", "d").is_err());
        assert!(MongoConfig::from_uri("mongodb://h:notaport/d", "d").is_err());
        assert!(MongoConfig::from_uri("mongodb:///d", "d").is_err());
    }

    #[test]
    fn parses_hosts() {
        let c = MongoConfig::from_host("carts-db", "data").unwrap();
        assert_eq!(c.address(), "carts-db:27017");
        let c = MongoConfig::from_host("127.0.0.1:18117", "data").unwrap();
        assert_eq!(c.address(), "127.0.0.1:18117");
    }

    #[test]
    fn write_errors_are_reported() {
        assert_eq!(check_write(&doc! {"ok": 1, "n": 2}).unwrap(), 2);
        let r =
            doc! {"ok": 1, "n": 0, "writeErrors": [{"index": 0, "code": 11000, "errmsg": "dup"}]};
        assert!(matches!(
            check_write(&r),
            Err(MongoError::Command { code: 11000, .. })
        ));
        assert!(check_ok(&doc! {"ok": 0.0, "errmsg": "no"}).is_err());
        assert!(check_ok(&doc! {"ok": 1.0}).is_ok());
    }
}
