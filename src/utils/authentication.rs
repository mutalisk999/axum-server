use chrono::Utc;
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

pub const ALGORITHM: Algorithm = Algorithm::HS256;
/// Default token lifetime: 7 days (matches AuthService.TOKEN_EXPIRES_IN).
pub const DEFAULT_EXPIRATION_SEC: i64 = 86400 * 7;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub exp: i64,
    pub iat: i64,
}

/// Pure JWT encode/decode. Blacklist checks live in the auth service (which
/// owns the Redis handle), mirroring the Python split.
#[derive(Clone, Default)]
pub struct AuthHandler {
    pub secret: Option<String>,
}

impl AuthHandler {
    pub fn new() -> Self {
        Self { secret: None }
    }

    pub fn initialize(&mut self, secret: String) {
        self.secret = Some(secret);
    }

    pub fn generate_token(&self, identity: &str, expiration_sec: i64) -> anyhow::Result<String> {
        let secret = self
            .secret
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Secret not initialized"))?;
        let now = Utc::now().timestamp();
        let claims = Claims {
            sub: identity.to_string(),
            exp: now + expiration_sec,
            iat: now,
        };
        Ok(encode(
            &Header::new(ALGORITHM),
            &claims,
            &EncodingKey::from_secret(secret.as_bytes()),
        )?)
    }

    /// Decode + verify signature and expiry. Returns None on any failure
    /// (expired or invalid), matching the Python decode_token.
    pub fn decode_token(&self, token: &str) -> Option<Claims> {
        let secret = self.secret.as_ref()?;
        let validation = Validation::new(ALGORITHM);
        match decode::<Claims>(
            token,
            &DecodingKey::from_secret(secret.as_bytes()),
            &validation,
        ) {
            Ok(data) => Some(data.claims),
            Err(e) => {
                tracing::warn!("Invalid or expired token: {e}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handler() -> AuthHandler {
        let mut h = AuthHandler::new();
        h.initialize("a-test-secret-key-at-least-32-bytes!!".to_string());
        h
    }

    #[test]
    fn jwt_roundtrip() {
        let h = handler();
        let t = h.generate_token("alice", 3600).unwrap();
        let c = h.decode_token(&t).unwrap();
        assert_eq!(c.sub, "alice");
    }

    #[test]
    fn tampered_rejected() {
        let h = handler();
        let t = h.generate_token("bob", 3600).unwrap();
        assert!(h.decode_token(&format!("{t}x")).is_none());
    }

    #[test]
    fn expired_rejected() {
        let h = handler();
        // -120s is beyond jsonwebtoken's default 60s leeway.
        let t = h.generate_token("bob", -120).unwrap();
        assert!(h.decode_token(&t).is_none());
    }
}
