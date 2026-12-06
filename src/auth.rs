use std::fs::File;
use std::io::Read;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthConfig {
    pub token: String,
    pub allowed_user: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AuthInput<'a> {
    pub tailscale_user: Option<&'a str>,
    pub bearer_token: Option<&'a str>,
    pub header_token: Option<&'a str>,
    pub path_token: Option<&'a str>,
    pub query_token: Option<&'a str>,
    pub is_mutation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthDecision {
    Allowed { identity: String },
    Unauthorized,
    Forbidden,
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn evaluate_auth(config: &AuthConfig, input: &AuthInput<'_>) -> AuthDecision {
    let ts_user = input
        .tailscale_user
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let ts_owner_ok = match (ts_user, config.allowed_user.as_deref().map(str::trim)) {
        (Some(actual), Some(expected)) if !expected.is_empty() => {
            if !actual.eq_ignore_ascii_case(expected) {
                return AuthDecision::Forbidden;
            }
            true
        }
        (Some(_), _) => true,
        (None, _) => false,
    };

    let token_candidates = [
        input.path_token,
        input.bearer_token,
        input.header_token,
        input.query_token,
    ];
    let has_valid_token = !config.token.is_empty()
        && token_candidates.iter().flatten().any(|cand| {
            let trimmed = cand.trim();
            ct_eq(trimmed.as_bytes(), config.token.as_bytes())
        });

    if input.is_mutation {
        if !has_valid_token {
            return AuthDecision::Unauthorized;
        }
        let identity = ts_user.unwrap_or("local").to_string();
        return AuthDecision::Allowed { identity };
    }

    if ts_owner_ok {
        return AuthDecision::Allowed {
            identity: ts_user.unwrap_or("owner").to_string(),
        };
    }

    if has_valid_token {
        return AuthDecision::Allowed {
            identity: "token".to_string(),
        };
    }

    AuthDecision::Unauthorized
}

pub fn generate_token() -> Result<String, String> {
    let mut f = File::open("/dev/urandom").map_err(|e| format!("open /dev/urandom: {e}"))?;
    let mut buf = [0u8; 24];
    f.read_exact(&mut buf)
        .map_err(|e| format!("read /dev/urandom: {e}"))?;
    let mut hex = String::with_capacity(buf.len() * 2);
    for b in buf {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AuthConfig {
        AuthConfig {
            token: "secret1234567890".to_string(),
            allowed_user: Some("alice@example.com".to_string()),
        }
    }

    #[test]
    fn tailnet_owner_can_read_without_token() {
        let d = evaluate_auth(
            &cfg(),
            &AuthInput {
                tailscale_user: Some("alice@example.com"),
                is_mutation: false,
                ..Default::default()
            },
        );
        assert_eq!(
            d,
            AuthDecision::Allowed {
                identity: "alice@example.com".to_string()
            }
        );
    }

    #[test]
    fn other_tailnet_user_is_forbidden_even_with_token() {
        let d = evaluate_auth(
            &cfg(),
            &AuthInput {
                tailscale_user: Some("stranger@example.com"),
                path_token: Some("secret1234567890"),
                is_mutation: true,
                ..Default::default()
            },
        );
        assert_eq!(d, AuthDecision::Forbidden);
    }

    #[test]
    fn mutation_requires_token_even_for_tailnet_owner() {
        let d = evaluate_auth(
            &cfg(),
            &AuthInput {
                tailscale_user: Some("alice@example.com"),
                is_mutation: true,
                ..Default::default()
            },
        );
        assert_eq!(d, AuthDecision::Unauthorized);
    }

    #[test]
    fn mutation_succeeds_for_owner_with_path_token() {
        let d = evaluate_auth(
            &cfg(),
            &AuthInput {
                tailscale_user: Some("Alice@example.com"),
                path_token: Some("secret1234567890"),
                is_mutation: true,
                ..Default::default()
            },
        );
        assert_eq!(
            d,
            AuthDecision::Allowed {
                identity: "Alice@example.com".to_string()
            }
        );
    }

    #[test]
    fn local_request_without_tailscale_header_requires_token() {
        let no_tok = evaluate_auth(
            &cfg(),
            &AuthInput {
                is_mutation: false,
                ..Default::default()
            },
        );
        assert_eq!(no_tok, AuthDecision::Unauthorized);

        let with_tok = evaluate_auth(
            &cfg(),
            &AuthInput {
                bearer_token: Some("secret1234567890"),
                is_mutation: true,
                ..Default::default()
            },
        );
        assert_eq!(
            with_tok,
            AuthDecision::Allowed {
                identity: "local".to_string()
            }
        );
    }

    #[test]
    fn ct_eq_works() {
        assert!(ct_eq(b"abcdef", b"abcdef"));
        assert!(!ct_eq(b"abcdef", b"abcdeg"));
        assert!(!ct_eq(b"abcdef", b"abcde"));
    }
}
