use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
use rand::RngCore;
use sha2::{Digest, Sha256};

/// AES-256-GCM, key derived as SHA-256(key_material). Ciphertext is
/// hex(nonce(12) ++ ciphertext ++ tag) — byte-compatible with the Python
/// `utils.crypto_tools.AesGcm`.
pub struct AesGcm {
    key: [u8; 32],
}

impl AesGcm {
    pub fn new(key_material: &[u8]) -> Self {
        let digest = Sha256::digest(key_material);
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        Self { key }
    }

    pub fn encrypt(&self, plaintext: &[u8]) -> anyhow::Result<String> {
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.key));
        let mut nonce_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ct = cipher
            .encrypt(nonce, plaintext)
            .map_err(|e| anyhow::anyhow!("AES-GCM encrypt failed: {e}"))?;
        let mut out = nonce_bytes.to_vec();
        out.extend_from_slice(&ct);
        Ok(hex::encode(out))
    }

    pub fn decrypt(&self, ciphertext_hex: &str) -> anyhow::Result<String> {
        let data = hex::decode(ciphertext_hex)
            .map_err(|e| anyhow::anyhow!("invalid hex: {e}"))?;
        if data.len() < 12 {
            anyhow::bail!("ciphertext too short");
        }
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.key));
        let nonce = Nonce::from_slice(&data[..12]);
        let pt = cipher
            .decrypt(nonce, &data[12..])
            .map_err(|e| anyhow::anyhow!("AES-GCM decrypt failed: {e}"))?;
        Ok(String::from_utf8(pt)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let a = AesGcm::new(b"config-password");
        let enc = a.encrypt(b"super secret").unwrap();
        assert_eq!(a.decrypt(&enc).unwrap(), "super secret");
    }

    #[test]
    fn wrong_password_fails() {
        let enc = AesGcm::new(b"p1").encrypt(b"x").unwrap();
        assert!(AesGcm::new(b"p2").decrypt(&enc).is_err());
    }

    #[test]
    fn bad_hex_fails() {
        assert!(AesGcm::new(b"p").decrypt("nothex!!").is_err());
    }
}
