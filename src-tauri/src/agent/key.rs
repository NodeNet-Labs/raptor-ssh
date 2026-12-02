use std::io;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::protocol;

/// A public key as reported by an SSH agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshKey {
    /// Wire algorithm name, e.g. `ssh-ed25519`, `ecdsa-sha2-nistp256`,
    /// `sk-ssh-ed25519@openssh.com`. Kept verbatim for the `.pub` file.
    pub algorithm: String,
    /// Base64 of the key blob, exactly as it appears in a `.pub` file.
    pub public_key: String,
    /// `SHA256:<base64, no padding>`, matching `ssh-add -l` / `ssh-keygen -l`.
    /// This is the key's stable identity.
    pub fingerprint: String,
    /// Agent-provided comment; `None` when the agent sends an empty one.
    pub comment: Option<String>,
}

impl SshKey {
    /// Build a key from the raw blob and comment returned by the agent.
    pub fn from_blob(blob: &[u8], comment: &str) -> io::Result<Self> {
        // The blob itself starts with the algorithm name as an SSH string.
        let mut cursor = blob;
        let algorithm = std::str::from_utf8(protocol::read_string(&mut cursor)?)
            .map_err(|_| protocol::invalid("key algorithm is not UTF-8"))?;
        if algorithm.is_empty() {
            return Err(protocol::invalid("key algorithm is empty"));
        }

        Ok(Self {
            algorithm: algorithm.to_owned(),
            public_key: STANDARD.encode(blob),
            fingerprint: format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(blob))),
            comment: (!comment.is_empty()).then(|| comment.to_owned()),
        })
    }

    /// `<algorithm> <base64> [comment]` — the contents of a `.pub` file.
    pub fn to_openssh_line(&self) -> String {
        match &self.comment {
            Some(c) => format!("{} {} {}", self.algorithm, self.public_key, c),
            None => format!("{} {}", self.algorithm, self.public_key),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Throwaway keys generated with `ssh-keygen`; fingerprints from `ssh-keygen -lf`.
    const ED25519_PUB: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOiPmvqrx5cHNyNGmdiLwoPod9ZNdFlZPE6GICBZCaTq raptor-test@example";
    const ED25519_FP: &str = "SHA256:tZBZOoIMlzFXSw46wbIwAdXnu9xMK5z8BTYGL/z7uXw";
    const ECDSA_B64: &str = "AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBJjsaQwpYRYaJbyBOrTSuA3c3bnkejnwhXRkOQBhJ3pKNcSK1rHvPy1xlX3LEV/xc29/HjAm/H1eTilQghHRVaY=";
    const ECDSA_FP: &str = "SHA256:WrGbr/0d9PUeFZnPljgFIrFScyzRe/qgBfmUen28z8U";

    fn ed25519_blob() -> Vec<u8> {
        STANDARD.decode(ED25519_PUB.split(' ').nth(1).unwrap()).unwrap()
    }

    #[test]
    fn ed25519_matches_ssh_keygen() {
        let key = SshKey::from_blob(&ed25519_blob(), "raptor-test@example").unwrap();
        assert_eq!(key.algorithm, "ssh-ed25519");
        assert_eq!(key.fingerprint, ED25519_FP);
        assert_eq!(key.comment.as_deref(), Some("raptor-test@example"));
        assert_eq!(key.to_openssh_line(), ED25519_PUB);
    }

    #[test]
    fn ecdsa_without_comment() {
        let blob = STANDARD.decode(ECDSA_B64).unwrap();
        let key = SshKey::from_blob(&blob, "").unwrap();
        assert_eq!(key.algorithm, "ecdsa-sha2-nistp256");
        assert_eq!(key.fingerprint, ECDSA_FP);
        assert_eq!(key.comment, None);
        assert_eq!(key.to_openssh_line(), format!("ecdsa-sha2-nistp256 {ECDSA_B64}"));
    }

    #[test]
    fn rejects_garbage_blob() {
        assert!(SshKey::from_blob(b"", "").is_err());
        assert!(SshKey::from_blob(&[0, 0, 0, 0, 1, 2], "").is_err()); // empty algorithm
        assert!(SshKey::from_blob(&[0, 0, 0, 9, b'x'], "").is_err()); // truncated
    }

    #[test]
    fn serde_round_trip() {
        let key = SshKey::from_blob(&ed25519_blob(), "c").unwrap();
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(serde_json::from_str::<SshKey>(&json).unwrap(), key);
    }
}
