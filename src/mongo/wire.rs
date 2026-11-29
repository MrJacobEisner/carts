//! Minimal encoding/decoding of the MongoDB wire protocol messages the
//! client needs: `OP_QUERY` + `OP_REPLY` (legacy, required for MongoDB 3.4
//! which predates `OP_MSG`) and `OP_MSG` (MongoDB 3.6+; the only protocol
//! accepted for commands by MongoDB 5.1+).

use bson::Document;

use super::MongoError;

pub const OP_REPLY: i32 = 1;
pub const OP_QUERY: i32 = 2004;
pub const OP_MSG: i32 = 2013;

pub const HEADER_LEN: usize = 16;

/// `OP_MSG` flag bit: a CRC-32C checksum follows the sections.
const OP_MSG_CHECKSUM_PRESENT: u32 = 1;
/// `OP_REPLY` flag bit: the query failed and the single document is `{$err}`.
const OP_REPLY_QUERY_FAILURE: i32 = 2;

/// The standard 16 byte message header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub message_length: i32,
    pub request_id: i32,
    pub response_to: i32,
    pub op_code: i32,
}

impl Header {
    pub fn parse(buf: &[u8; HEADER_LEN]) -> Header {
        let i = |o: usize| i32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
        Header {
            message_length: i(0),
            request_id: i(4),
            response_to: i(8),
            op_code: i(12),
        }
    }
}

fn finish(request_id: i32, op_code: i32, body: Vec<u8>) -> Vec<u8> {
    let len = (HEADER_LEN + body.len()) as i32;
    let mut out = Vec::with_capacity(len as usize);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&request_id.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&op_code.to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn doc_bytes(doc: &Document) -> Result<Vec<u8>, MongoError> {
    let mut v = Vec::new();
    doc.to_writer(&mut v)
        .map_err(|e| MongoError::Protocol(format!("cannot encode BSON: {e}")))?;
    Ok(v)
}

/// Encodes a command as an `OP_QUERY` against `<db>.$cmd`.
pub fn encode_op_query(
    request_id: i32,
    db: &str,
    command: &Document,
) -> Result<Vec<u8>, MongoError> {
    let mut body = Vec::new();
    body.extend_from_slice(&0i32.to_le_bytes()); // flags
    body.extend_from_slice(db.as_bytes());
    body.extend_from_slice(b".$cmd\0");
    body.extend_from_slice(&0i32.to_le_bytes()); // numberToSkip
    body.extend_from_slice(&(-1i32).to_le_bytes()); // numberToReturn
    body.extend_from_slice(&doc_bytes(command)?);
    Ok(finish(request_id, OP_QUERY, body))
}

/// Encodes a command as an `OP_MSG` with a single kind-0 section. The
/// `$db` field is appended to the command as required by the protocol.
pub fn encode_op_msg(request_id: i32, db: &str, command: &Document) -> Result<Vec<u8>, MongoError> {
    let mut cmd = command.clone();
    cmd.insert("$db", db);
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_le_bytes()); // flagBits
    body.push(0); // section kind 0: body
    body.extend_from_slice(&doc_bytes(&cmd)?);
    Ok(finish(request_id, OP_MSG, body))
}

fn read_doc(bytes: &[u8]) -> Result<(Document, usize), MongoError> {
    if bytes.len() < 4 {
        return Err(MongoError::Protocol("truncated BSON document".into()));
    }
    let len = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if len < 5 || len as usize > bytes.len() {
        return Err(MongoError::Protocol(format!(
            "invalid BSON document length {len}"
        )));
    }
    let len = len as usize;
    let doc = Document::from_reader(&mut &bytes[..len])
        .map_err(|e| MongoError::Protocol(format!("cannot decode BSON: {e}")))?;
    Ok((doc, len))
}

/// Decodes the body (everything after the header) of a reply message.
pub fn decode_reply(op_code: i32, body: &[u8]) -> Result<Document, MongoError> {
    match op_code {
        OP_REPLY => {
            // responseFlags(4) cursorID(8) startingFrom(4) numberReturned(4)
            if body.len() < 20 {
                return Err(MongoError::Protocol("truncated OP_REPLY".into()));
            }
            let flags = i32::from_le_bytes([body[0], body[1], body[2], body[3]]);
            let returned = i32::from_le_bytes([body[16], body[17], body[18], body[19]]);
            if returned < 1 {
                return Err(MongoError::Protocol("OP_REPLY without documents".into()));
            }
            let (doc, _) = read_doc(&body[20..])?;
            if flags & OP_REPLY_QUERY_FAILURE != 0 {
                let msg = doc.get_str("$err").unwrap_or("query failure").to_string();
                let code = doc.get_i32("code").unwrap_or(0);
                return Err(MongoError::Command { code, message: msg });
            }
            Ok(doc)
        }
        OP_MSG => {
            if body.len() < 5 {
                return Err(MongoError::Protocol("truncated OP_MSG".into()));
            }
            let flags = u32::from_le_bytes([body[0], body[1], body[2], body[3]]);
            let end = if flags & OP_MSG_CHECKSUM_PRESENT != 0 {
                body.len().saturating_sub(4)
            } else {
                body.len()
            };
            let mut pos = 4;
            while pos < end {
                let kind = body[pos];
                pos += 1;
                match kind {
                    0 => return read_doc(&body[pos..end]).map(|(d, _)| d),
                    1 => {
                        // Document sequence: size(4) includes itself; skip it.
                        if pos + 4 > end {
                            break;
                        }
                        let size = i32::from_le_bytes([
                            body[pos],
                            body[pos + 1],
                            body[pos + 2],
                            body[pos + 3],
                        ]);
                        pos += size.max(4) as usize;
                    }
                    k => {
                        return Err(MongoError::Protocol(format!(
                            "unknown OP_MSG section kind {k}"
                        )));
                    }
                }
            }
            Err(MongoError::Protocol("OP_MSG without body section".into()))
        }
        other => Err(MongoError::Protocol(format!(
            "unexpected reply opcode {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bson::doc;

    fn header_of(msg: &[u8]) -> Header {
        let mut h = [0u8; HEADER_LEN];
        h.copy_from_slice(&msg[..HEADER_LEN]);
        Header::parse(&h)
    }

    #[test]
    fn op_query_layout() {
        let msg = encode_op_query(7, "admin", &doc! {"isMaster": 1}).unwrap();
        let h = header_of(&msg);
        assert_eq!(h.message_length as usize, msg.len());
        assert_eq!(h.request_id, 7);
        assert_eq!(h.op_code, OP_QUERY);
        let body = &msg[HEADER_LEN..];
        assert_eq!(&body[0..4], &0i32.to_le_bytes());
        assert_eq!(&body[4..15], b"admin.$cmd\0");
        let after_name = 4 + "admin.$cmd".len() + 1;
        assert_eq!(
            &body[after_name + 4..after_name + 8],
            &(-1i32).to_le_bytes()
        );
        let (d, _) = read_doc(&body[after_name + 8..]).unwrap();
        assert_eq!(d, doc! {"isMaster": 1});
    }

    #[test]
    fn op_msg_round_trip_adds_db() {
        let msg = encode_op_msg(9, "data", &doc! {"ping": 1}).unwrap();
        let h = header_of(&msg);
        assert_eq!(h.op_code, OP_MSG);
        assert_eq!(h.message_length as usize, msg.len());
        let d = decode_reply(OP_MSG, &msg[HEADER_LEN..]).unwrap();
        assert_eq!(d, doc! {"ping": 1, "$db": "data"});
    }

    #[test]
    fn op_msg_with_checksum_and_sequence() {
        let mut body = Vec::new();
        body.extend_from_slice(&1u32.to_le_bytes());
        // a kind-1 section first
        body.push(1);
        let ident = b"documents\0";
        let size = (4 + ident.len()) as i32;
        body.extend_from_slice(&size.to_le_bytes());
        body.extend_from_slice(ident);
        body.push(0);
        body.extend_from_slice(&doc_bytes(&doc! {"ok": 1.0}).unwrap());
        body.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
        assert_eq!(decode_reply(OP_MSG, &body).unwrap(), doc! {"ok": 1.0});
    }

    #[test]
    fn op_reply_success_and_failure() {
        let mut body = Vec::new();
        body.extend_from_slice(&0i32.to_le_bytes());
        body.extend_from_slice(&0i64.to_le_bytes());
        body.extend_from_slice(&0i32.to_le_bytes());
        body.extend_from_slice(&1i32.to_le_bytes());
        body.extend_from_slice(&doc_bytes(&doc! {"ok": 1.0, "maxWireVersion": 5}).unwrap());
        let d = decode_reply(OP_REPLY, &body).unwrap();
        assert_eq!(d.get_i32("maxWireVersion").unwrap(), 5);

        body[0..4].copy_from_slice(&OP_REPLY_QUERY_FAILURE.to_le_bytes());
        let n = body.len();
        body.truncate(20);
        body.extend_from_slice(&doc_bytes(&doc! {"$err": "boom", "code": 13}).unwrap());
        assert!(n > 20);
        match decode_reply(OP_REPLY, &body) {
            Err(MongoError::Command { code, message }) => {
                assert_eq!(code, 13);
                assert_eq!(message, "boom");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode_reply(OP_REPLY, &[0; 4]).is_err());
        assert!(decode_reply(OP_MSG, &[0, 0, 0, 0, 7]).is_err());
        assert!(decode_reply(42, &[]).is_err());
        assert!(read_doc(&[100, 0, 0, 0, 0]).is_err());
    }
}
