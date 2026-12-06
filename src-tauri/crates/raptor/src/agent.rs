//! Asking one agent for its public keys over the ssh-agent protocol
//! (draft-miller-ssh-agent): one request-identities message and its answer.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use serde::Serialize;
use sha2::{Digest, Sha256};

const REQUEST_IDENTITIES: u8 = 11;
const IDENTITIES_ANSWER: u8 = 12;
/// Keeps a broken agent from making the app allocate gigabytes.
const MAX_ANSWER_LENGTH: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PublicKey {
    /// `ssh-ed25519`, `ecdsa-sha2-nistp256`, …
    pub key_type: String,
    /// The key blob, as in a `.pub` file.
    pub base64: String,
    pub comment: String,
    /// `SHA256:…`, as `ssh-keygen -l` prints it.
    pub fingerprint: String,
}

/// `timeout` applies to each read and write, so a hung agent fails the call
/// instead of blocking it forever.
pub fn list_keys(socket_path: &Path, timeout: Duration) -> io::Result<Vec<PublicKey>> {
    let mut stream = UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(&[0, 0, 0, 1, REQUEST_IDENTITIES])?;

    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length > MAX_ANSWER_LENGTH {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut answer = vec![0; length];
    stream.read_exact(&mut answer)?;
    parse_identities(&answer)
}

fn parse_identities(mut answer: &[u8]) -> io::Result<Vec<PublicKey>> {
    if take(&mut answer, 1)? != [IDENTITIES_ANSWER] {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let count = take_u32(&mut answer)?;
    let mut keys = Vec::new();
    for _ in 0..count {
        let blob = take_string(&mut answer)?;
        let comment = take_string(&mut answer)?;
        // The blob starts with the key type, as a string of its own.
        let key_type = take_string(&mut &blob[..])?;
        keys.push(PublicKey {
            key_type: String::from_utf8_lossy(key_type).into_owned(),
            base64: STANDARD.encode(blob),
            comment: String::from_utf8_lossy(comment).into_owned(),
            fingerprint: format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(blob))),
        });
    }
    Ok(keys)
}

/// Splits `length` bytes off the front of `input`.
fn take<'a>(input: &mut &'a [u8], length: usize) -> io::Result<&'a [u8]> {
    let (head, rest) = input
        .split_at_checked(length)
        .ok_or(io::ErrorKind::InvalidData)?;
    *input = rest;
    Ok(head)
}

fn take_u32(input: &mut &[u8]) -> io::Result<u32> {
    let bytes = take(input, 4)?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// An SSH wire-format string: a u32 length, then that many bytes.
fn take_string<'a>(input: &mut &'a [u8]) -> io::Result<&'a [u8]> {
    let length = take_u32(input)? as usize;
    take(input, length)
}
