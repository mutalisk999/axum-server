use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct RefreshTokenRequest {
    pub token: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    pub email: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateUserRequest {
    pub username: Option<String>,
    pub email: Option<String>,
}

/// Mirror of the Python `^[^@\s]+@[^@\s]+\.[^@\s]+$` check.
pub fn validate_email(email: &str) -> bool {
    let mut parts = email.splitn(2, '@');
    let local = parts.next().unwrap_or("");
    let domain = match parts.next() {
        Some(d) => d,
        None => return false,
    };
    if local.is_empty() || local.contains(char::is_whitespace) {
        return false;
    }
    if domain.is_empty() || domain.contains(char::is_whitespace) || domain.contains('@') {
        return false;
    }
    match domain.rfind('.') {
        Some(i) => i > 0 && i < domain.len() - 1,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_validation() {
        assert!(validate_email("a@b.com"));
        assert!(validate_email("user.name@sub.example.co"));
        assert!(!validate_email("a@b"));        // no dot in domain
        assert!(!validate_email("ab.com"));     // no @
        assert!(!validate_email("a b@c.com"));  // whitespace
        assert!(!validate_email("@b.com"));     // empty local
        assert!(!validate_email("a@.com"));     // domain starts with dot
        assert!(!validate_email("a@b."));       // domain ends with dot
    }
}
