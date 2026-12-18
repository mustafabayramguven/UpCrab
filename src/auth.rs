use crate::config::AppConfig;
use crate::crypto::{constant_time_eq, Cipher};
use crate::error::AppError;
use axum::body::Body;
use axum::extract::State;
use axum::http::header::{AUTHORIZATION, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, Request};
use axum::middleware::Next;
use axum::response::Response;
use chrono::Utc;
use std::sync::Arc;

pub const SESSION_COOKIE_NAME: &str = "sp_session";
const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;

#[derive(Clone)]
pub struct AuthContext {
    pub config: Arc<AppConfig>,
    pub cipher: Cipher,
}

impl AuthContext {
    pub fn issue_session_token(&self) -> String {
        let exp = Utc::now().timestamp() + SESSION_TTL_SECS;
        let payload = format!("admin:{exp}");
        let sig = self.cipher.hmac_sign(&payload);
        format!("{payload}.{sig}")
    }

    pub fn verify_session_token(&self, token: &str) -> bool {
        let Some((payload, sig)) = token.rsplit_once('.') else {
            return false;
        };
        if !self.cipher.hmac_verify(payload, sig) {
            return false;
        }
        let Some(("admin", exp_str)) = payload.split_once(':') else {
            return false;
        };
        let Ok(exp) = exp_str.parse::<i64>() else {
            return false;
        };
        Utc::now().timestamp() <= exp
    }

    pub fn is_request_authenticated(&self, headers: &HeaderMap) -> bool {
        if !self.config.auth_enabled() {
            return true;
        }

        if let Some(expected_api_token) = self.config.effective_api_token() {
            if let Some(x_api_key) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
                if constant_time_eq(x_api_key.trim().as_bytes(), expected_api_token.as_bytes()) {
                    return true;
                }
            }

            if let Some(auth_hdr) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) {
                if let Some(bearer) = auth_hdr
                    .strip_prefix("Bearer ")
                    .or_else(|| auth_hdr.strip_prefix("bearer "))
                {
                    if constant_time_eq(bearer.trim().as_bytes(), expected_api_token.as_bytes()) {
                        return true;
                    }
                }
            }
        }

        if let Some(cookie_hdr) = headers.get(COOKIE).and_then(|v| v.to_str().ok()) {
            for part in cookie_hdr.split(';') {
                let trimmed = part.trim();
                if let Some(val) = trimmed.strip_prefix(&format!("{SESSION_COOKIE_NAME}=")) {
                    if self.verify_session_token(val.trim()) {
                        return true;
                    }
                }
            }
        }

        false
    }

    pub fn verify_password(&self, candidate: &str) -> bool {
        let Some(expected) = self
            .config
            .app_admin_password
            .as_deref()
            .or(self.config.app_api_token.as_deref())
        else {
            return true;
        };
        constant_time_eq(candidate.as_bytes(), expected.as_bytes())
    }

    pub fn build_session_cookie(&self, token: &str, headers: &HeaderMap) -> HeaderValue {
        let is_https = self.config.public_base_url.starts_with("https://")
            || headers
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
                .map(|p| p.eq_ignore_ascii_case("https"))
                .unwrap_or(false);
        let secure_flag = if is_https { "; Secure" } else { "" };
        let val = format!(
            "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={SESSION_TTL_SECS}{secure_flag}"
        );
        HeaderValue::from_str(&val).unwrap_or_else(|_| {
            HeaderValue::from_static("sp_session=; HttpOnly; SameSite=Lax; Path=/")
        })
    }

    pub fn clear_session_cookie(&self, headers: &HeaderMap) -> HeaderValue {
        let is_https = self.config.public_base_url.starts_with("https://")
            || headers
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
                .map(|p| p.eq_ignore_ascii_case("https"))
                .unwrap_or(false);
        let secure_flag = if is_https { "; Secure" } else { "" };
        let val = format!(
            "{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{secure_flag}"
        );
        HeaderValue::from_str(&val).unwrap_or_else(|_| {
            HeaderValue::from_static("sp_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0")
        })
    }
}

pub async fn require_auth(
    State(auth): State<AuthContext>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, AppError> {
    let path = request.uri().path();
    if path == "/health"
        || path == "/api/v1/health"
        || path.starts_with("/auth/")
        || path.starts_with("/api/v1/auth/")
    {
        return Ok(next.run(request).await);
    }

    if auth.is_request_authenticated(request.headers()) {
        return Ok(next.run(request).await);
    }

    Err(AppError::unauthorized("Bu işlem için oturum veya API anahtarı gerekiyor."))
}

pub fn attach_cookie(resp: &mut Response, cookie: HeaderValue) {
    resp.headers_mut().append(SET_COOKIE, cookie);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EnvProviderDefaults;
    use std::path::PathBuf;

    fn make_auth(pw: Option<&str>, api_tok: Option<&str>) -> AuthContext {
        let cfg = AppConfig {
            bind_addr: "0.0.0.0:8080".into(),
            database_path: PathBuf::from("./test.db"),
            public_base_url: "http://localhost:8080".into(),
            app_admin_password: pw.map(str::to_string),
            app_api_token: api_tok.map(str::to_string),
            app_secret_key: Some("test-key".into()),
            tokio_worker_threads: 2,
            cache_ttl_minutes: 15,
            max_concurrent_upstream: 4,
            env_defaults: EnvProviderDefaults::default(),
        };
        AuthContext {
            config: Arc::new(cfg),
            cipher: Cipher::from_test_secret("test-key"),
        }
    }

    #[test]
    fn auth_token_and_session_cookie_checks() {
        let auth = make_auth(Some("gizli123"), Some("api-tok-99"));
        let mut headers = HeaderMap::new();
        assert!(!auth.is_request_authenticated(&headers));

        headers.insert("x-api-key", HeaderValue::from_static("api-tok-99"));
        assert!(auth.is_request_authenticated(&headers));

        let mut bearer_headers = HeaderMap::new();
        bearer_headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer api-tok-99"));
        assert!(auth.is_request_authenticated(&bearer_headers));

        let token = auth.issue_session_token();
        let mut cookie_headers = HeaderMap::new();
        cookie_headers.insert(
            COOKIE,
            HeaderValue::from_str(&format!("{SESSION_COOKIE_NAME}={token}")).unwrap(),
        );
        assert!(auth.is_request_authenticated(&cookie_headers));
    }
}
