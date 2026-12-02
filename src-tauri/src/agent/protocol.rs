//! Minimal subset of the SSH agent protocol (draft-miller-ssh-agent):
//! just enough to request and parse the list of identities.
//!
//! Every message is `u32 length (big-endian)` followed by `length` bytes,
//! the first of which is the message type.

use std::io::{self, Read, Write};

const SSH_AGENT_FAILURE: u8 = 5;
const SSH_AGENTC_REQUEST_IDENTITIES: u8 = 11;
const SSH_AGENT_IDENTITIES_ANSWER: u8 = 12;

/// Upper bound on a single agent reply, so a bogus length prefix can't make us
/// allocate an arbitrary amount of memory.
const MAX_MESSAGE_LEN: usize = 256 * 1024;

/// Send `SSH_AGENTC_REQUEST_IDENTITIES` and return each `(key_blob, comment)`.
pub fn request_identities<S: Read + Write>(stream: &mut S) -> io::Result<Vec<(Vec<u8>, String)>> {
    write_message(stream, &[SSH_AGENTC_REQUEST_IDENTITIES])?;
    let reply = read_message(stream)?;
    parse_identities(&reply)
}

/// Parse an `SSH_AGENT_IDENTITIES_ANSWER` message body (type byte included).
pub fn parse_identities(body: &[u8]) -> io::Result<Vec<(Vec<u8>, String)>> {
    let (&msg_type, mut rest) = body
        .split_first()
        .ok_or_else(|| invalid("empty agent reply"))?;

    match msg_type {
        SSH_AGENT_IDENTITIES_ANSWER => {}
        SSH_AGENT_FAILURE => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "agent refused to list identities",
            ));
        }
        other => return Err(invalid(format!("unexpected agent reply type {other}"))),
    }

    let count = read_u32(&mut rest)? as usize;
    // Each identity needs at least two length prefixes (8 bytes); don't trust
    // `count` beyond what the buffer could possibly hold.
    let mut identities = Vec::with_capacity(count.min(rest.len() / 8));
    for _ in 0..count {
        let blob = read_string(&mut rest)?.to_vec();
        let comment = String::from_utf8_lossy(read_string(&mut rest)?).into_owned();
        identities.push((blob, comment));
    }

    if !rest.is_empty() {
        return Err(invalid("trailing bytes after identities"));
    }
    Ok(identities)
}

/// Read an SSH `string` (u32 length + bytes), advancing `buf` past it.
pub fn read_string<'a>(buf: &mut &'a [u8]) -> io::Result<&'a [u8]> {
    let len = read_u32(buf)? as usize;
    if buf.len() < len {
        return Err(invalid("string length exceeds buffer"));
    }
    let (s, rest) = buf.split_at(len);
    *buf = rest;
    Ok(s)
}

fn read_u32(buf: &mut &[u8]) -> io::Result<u32> {
    let (head, rest) = buf
        .split_first_chunk::<4>()
        .ok_or_else(|| invalid("truncated u32"))?;
    *buf = rest;
    Ok(u32::from_be_bytes(*head))
}

fn write_message<W: Write>(w: &mut W, body: &[u8]) -> io::Result<()> {
    let len = u32::try_from(body.len()).map_err(|_| invalid("message too large"))?;
    w.write_all(&len.to_be_bytes())?;
    w.write_all(body)?;
    w.flush()
}

fn read_message<R: Read>(r: &mut R) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 || len > MAX_MESSAGE_LEN {
        return Err(invalid(format!("agent reply length {len} out of range")));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    Ok(body)
}

pub fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Test helpers for building agent replies; shared with the other modules' tests.
#[cfg(test)]
pub mod testutil {
    pub fn put_string(buf: &mut Vec<u8>, s: &[u8]) {
        buf.extend_from_slice(&(s.len() as u32).to_be_bytes());
        buf.extend_from_slice(s);
    }

    /// Build an `SSH_AGENT_IDENTITIES_ANSWER` body (type byte included).
    pub fn identities_answer(keys: &[(&[u8], &str)]) -> Vec<u8> {
        let mut body = vec![super::SSH_AGENT_IDENTITIES_ANSWER];
        body.extend_from_slice(&(keys.len() as u32).to_be_bytes());
        for (blob, comment) in keys {
            put_string(&mut body, blob);
            put_string(&mut body, comment.as_bytes());
        }
        body
    }

    /// Wrap a body in its u32 length prefix, as it travels on the wire.
    pub fn frame(body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_zero_keys() {
        assert!(parse_identities(&identities_answer(&[])).unwrap().is_empty());
    }

    #[test]
    fn parses_multiple_keys() {
        let body = identities_answer(&[(b"blob-one", "first"), (b"blob-two", "")]);
        let ids = parse_identities(&body).unwrap();
        assert_eq!(
            ids,
            vec![
                (b"blob-one".to_vec(), "first".to_string()),
                (b"blob-two".to_vec(), String::new()),
            ]
        );
    }

    #[test]
    fn rejects_truncated_reply() {
        let body = identities_answer(&[(b"blob-one", "first")]);
        for cut in 1..body.len() {
            assert!(parse_identities(&body[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn rejects_inflated_count() {
        let mut body = identities_answer(&[(b"blob", "c")]);
        body[1..5].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(parse_identities(&body).is_err());
    }

    #[test]
    fn rejects_trailing_bytes() {
        let mut body = identities_answer(&[(b"blob", "c")]);
        body.push(0);
        assert!(parse_identities(&body).is_err());
    }

    #[test]
    fn maps_agent_failure() {
        let err = parse_identities(&[SSH_AGENT_FAILURE]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn rejects_unexpected_type() {
        assert!(parse_identities(&[42]).is_err());
        assert!(parse_identities(&[]).is_err());
    }

    #[test]
    fn rejects_oversized_message() {
        let mut wire = Cursor::new(((MAX_MESSAGE_LEN + 1) as u32).to_be_bytes().to_vec());
        assert!(read_message(&mut wire).is_err());
    }

    #[test]
    fn request_round_trip() {
        /// Fake stream: records writes, serves a canned reply for reads.
        struct Fake {
            written: Vec<u8>,
            reply: Cursor<Vec<u8>>,
        }
        impl Read for Fake {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.reply.read(buf)
            }
        }
        impl Write for Fake {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.written.write(buf)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let mut fake = Fake {
            written: Vec::new(),
            reply: Cursor::new(frame(&identities_answer(&[(b"k", "c")]))),
        };
        let ids = request_identities(&mut fake).unwrap();
        assert_eq!(fake.written, vec![0, 0, 0, 1, SSH_AGENTC_REQUEST_IDENTITIES]);
        assert_eq!(ids, vec![(b"k".to_vec(), "c".to_string())]);
    }
}
