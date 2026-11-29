//! Encoding and decoding of the MongoDB wire messages used by [`super::Client`].

use anyhow::{Result, bail};
use bson::Document;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const OP_REPLY: i32 = 1;
pub const OP_QUERY: i32 = 2004;
pub const OP_MSG: i32 = 2013;

const HEADER_LEN: usize = 16;
const MAX_MESSAGE_LEN: usize = 48 * 1024 * 1024;
const OP_MSG_CHECKSUM_PRESENT: u32 = 1;

fn frame(request_id: i32, op_code: i32, body: &[u8]) -> Vec<u8> {
    let len = (HEADER_LEN + body.len()) as i32;
    let mut out = Vec::with_capacity(len as usize);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&request_id.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&op_code.to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// Legacy `OP_QUERY` against `<db>.$cmd`, supported by every MongoDB release used with Sock Shop.
pub fn encode_op_query(request_id: i32, full_collection: &str, cmd: &Document) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    body.extend_from_slice(&0i32.to_le_bytes()); // flags
    body.extend_from_slice(full_collection.as_bytes());
    body.push(0);
    body.extend_from_slice(&0i32.to_le_bytes()); // numberToSkip
    body.extend_from_slice(&(-1i32).to_le_bytes()); // numberToReturn
    cmd.to_writer(&mut body)?;
    Ok(frame(request_id, OP_QUERY, &body))
}

/// `OP_MSG` with a single body section (MongoDB >= 3.6). `cmd` must already contain `$db`.
pub fn encode_op_msg(request_id: i32, cmd: &Document) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_le_bytes()); // flagBits
    body.push(0); // section kind 0: body
    cmd.to_writer(&mut body)?;
    Ok(frame(request_id, OP_MSG, &body))
}

pub async fn write_message<W: AsyncWriteExt + Unpin>(w: &mut W, message: &[u8]) -> Result<()> {
    w.write_all(message).await?;
    w.flush().await?;
    Ok(())
}

/// Reads one message and returns `(responseTo, opCode, body)`.
pub async fn read_message<R: AsyncReadExt + Unpin>(r: &mut R) -> Result<(i32, i32, Vec<u8>)> {
    let mut header = [0u8; HEADER_LEN];
    r.read_exact(&mut header).await?;
    let len = i32::from_le_bytes(header[0..4].try_into()?) as usize;
    if !(HEADER_LEN..=MAX_MESSAGE_LEN).contains(&len) {
        bail!("invalid mongo message length {len}");
    }
    let response_to = i32::from_le_bytes(header[8..12].try_into()?);
    let op_code = i32::from_le_bytes(header[12..16].try_into()?);
    let mut body = vec![0u8; len - HEADER_LEN];
    r.read_exact(&mut body).await?;
    Ok((response_to, op_code, body))
}

/// Extracts the reply document from an `OP_REPLY` or `OP_MSG` body.
pub fn decode_reply(op_code: i32, body: &[u8]) -> Result<Document> {
    match op_code {
        OP_REPLY => {
            // responseFlags(4) cursorID(8) startingFrom(4) numberReturned(4) documents...
            if body.len() < 20 {
                bail!("short OP_REPLY");
            }
            let returned = i32::from_le_bytes(body[16..20].try_into()?);
            if returned < 1 {
                bail!("OP_REPLY contained no documents");
            }
            Ok(Document::from_reader(&mut &body[20..])?)
        }
        OP_MSG => {
            if body.len() < 5 {
                bail!("short OP_MSG");
            }
            let flags = u32::from_le_bytes(body[0..4].try_into()?);
            let end = if flags & OP_MSG_CHECKSUM_PRESENT != 0 {
                body.len().saturating_sub(4)
            } else {
                body.len()
            };
            let mut pos = 4;
            while pos < end {
                let kind = body[pos];
                pos += 1;
                if pos + 4 > end {
                    break;
                }
                let size = i32::from_le_bytes(body[pos..pos + 4].try_into()?);
                let size = usize::try_from(size).unwrap_or(0);
                if size < 5 || size > end - pos {
                    bail!("invalid OP_MSG section length {size}");
                }
                if kind == 0 {
                    return Ok(Document::from_reader(&mut &body[pos..pos + size])?);
                }
                pos += size;
            }
            bail!("OP_MSG reply had no body section")
        }
        other => bail!("unexpected mongo reply opcode {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bson::doc;

    #[test]
    fn op_query_layout() {
        let cmd = doc! { "isMaster": 1 };
        let msg = encode_op_query(7, "admin.$cmd", &cmd).unwrap();
        assert_eq!(
            i32::from_le_bytes(msg[0..4].try_into().unwrap()) as usize,
            msg.len()
        );
        assert_eq!(i32::from_le_bytes(msg[4..8].try_into().unwrap()), 7);
        assert_eq!(
            i32::from_le_bytes(msg[12..16].try_into().unwrap()),
            OP_QUERY
        );
        let name_end = 20 + "admin.$cmd".len();
        assert_eq!(&msg[20..name_end], b"admin.$cmd");
        assert_eq!(msg[name_end], 0);
        let doc_start = name_end + 1 + 8;
        assert_eq!(Document::from_reader(&mut &msg[doc_start..]).unwrap(), cmd);
    }

    #[test]
    fn op_msg_round_trips_through_decoder() {
        let cmd = doc! { "ping": 1, "$db": "data" };
        let msg = encode_op_msg(1, &cmd).unwrap();
        assert_eq!(i32::from_le_bytes(msg[12..16].try_into().unwrap()), OP_MSG);
        assert_eq!(decode_reply(OP_MSG, &msg[HEADER_LEN..]).unwrap(), cmd);
    }

    #[test]
    fn op_msg_with_checksum_flag() {
        let reply = doc! { "ok": 1.0 };
        let mut body = OP_MSG_CHECKSUM_PRESENT.to_le_bytes().to_vec();
        body.push(0);
        reply.to_writer(&mut body).unwrap();
        body.extend_from_slice(&[1, 2, 3, 4]);
        assert_eq!(decode_reply(OP_MSG, &body).unwrap(), reply);
    }

    #[test]
    fn op_reply_decodes_first_document() {
        let reply = doc! { "ok": 1.0, "maxWireVersion": 5 };
        let mut body = Vec::new();
        body.extend_from_slice(&0i32.to_le_bytes());
        body.extend_from_slice(&0i64.to_le_bytes());
        body.extend_from_slice(&0i32.to_le_bytes());
        body.extend_from_slice(&1i32.to_le_bytes());
        reply.to_writer(&mut body).unwrap();
        assert_eq!(decode_reply(OP_REPLY, &body).unwrap(), reply);
    }

    #[test]
    fn rejects_unknown_opcode_and_empty_reply() {
        assert!(decode_reply(1234, &[]).is_err());
        let mut body = vec![0u8; 20];
        body[16..20].copy_from_slice(&0i32.to_le_bytes());
        assert!(decode_reply(OP_REPLY, &body).is_err());
    }

    #[test]
    fn rejects_out_of_bounds_section_length() {
        for size in [i32::MAX, -1, 3] {
            let mut body = 0u32.to_le_bytes().to_vec();
            body.push(0);
            body.extend_from_slice(&size.to_le_bytes());
            body.extend_from_slice(&[0u8; 8]);
            assert!(decode_reply(OP_MSG, &body).is_err());
        }
    }

    #[tokio::test]
    async fn read_message_parses_header() {
        let reply = doc! { "ok": 1.0 };
        let mut body = 0u32.to_le_bytes().to_vec();
        body.push(0);
        reply.to_writer(&mut body).unwrap();
        let mut msg = frame(99, OP_MSG, &body);
        msg[8..12].copy_from_slice(&42i32.to_le_bytes());
        let (response_to, op, read_body) = read_message(&mut msg.as_slice()).await.unwrap();
        assert_eq!((response_to, op), (42, OP_MSG));
        assert_eq!(decode_reply(op, &read_body).unwrap(), reply);
    }
}
