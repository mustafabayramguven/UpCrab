use crate::auth::attach_cookie;
use crate::error::AppError;
use crate::routes::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub struct AuthStatusResponse {
    pub auth_enabled: bool,
    pub authenticated: bool,
}

#[derive(Deserialize)]
pub struct LoginRequest {
    pub password: String,
}

#[derive(Serialize)]
pub struct OkResponse {
    pub ok: bool,
}

pub async fn status(State(state): State<AppState>, headers: HeaderMap) -> Json<AuthStatusResponse> {
    Json(AuthStatusResponse {
        auth_enabled: state.config.auth_enabled(),
        authenticated: state.auth.is_request_authenticated(&headers),
    })
}

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<LoginRequest>,
) -> Result<Response, AppError> {
    if !state.config.auth_enabled() {
        return Ok(Json(OkResponse { ok: true }).into_response());
    }

    if !state.auth.verify_password(&payload.password) {
        return Err(AppError::unauthorized("Şifre veya erişim anahtarı hatalı."));
    }

    let token = state.auth.issue_session_token();
    let cookie = state.auth.build_session_cookie(&token, &headers);
    let mut resp = Json(OkResponse { ok: true }).into_response();
    attach_cookie(&mut resp, cookie);
    Ok(resp)
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let cookie = state.auth.clear_session_cookie(&headers);
    let mut resp = Json(OkResponse { ok: true }).into_response();
    attach_cookie(&mut resp, cookie);
    resp
}
