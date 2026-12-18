use crate::crypto::{generate_pkce_pair, generate_random_token};
use crate::error::{AppError, AppResult};
use crate::models::{OAuthAccountView, Platform, PrivateInsightsReport};
use crate::routes::AppState;
use axum::extract::{Path, Query, State};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Json;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::str::FromStr;

#[derive(Serialize)]
pub struct RedirectUris {
    pub youtube: String,
    pub instagram: String,
    pub tiktok: String,
}

#[derive(Serialize)]
pub struct OAuthAccountsResponse {
    pub accounts: Vec<OAuthAccountView>,
    pub redirect_uris: RedirectUris,
}

#[derive(Serialize)]
pub struct StartOAuthResponse {
    pub authorize_url: String,
}

#[derive(Deserialize)]
pub struct StartQuery {
    pub redirect: Option<u8>,
}

#[derive(Deserialize)]
pub struct InsightsQuery {
    pub days: Option<u32>,
}

#[derive(Serialize)]
pub struct DeleteOAuthResponse {
    pub deleted: bool,
}

pub async fn list_accounts(State(state): State<AppState>) -> AppResult<Json<OAuthAccountsResponse>> {
    let accounts = state.db.list_oauth_accounts().await?;
    let base = &state.config.public_base_url;
    Ok(Json(OAuthAccountsResponse {
        accounts,
        redirect_uris: RedirectUris {
            youtube: format!("{base}/oauth/youtube/callback"),
            instagram: format!("{base}/oauth/instagram/callback"),
            tiktok: format!("{base}/oauth/tiktok/callback"),
        },
    }))
}

pub async fn delete_account(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<DeleteOAuthResponse>> {
    let deleted = state.db.delete_oauth_account(&id).await?;
    if !deleted {
        return Err(AppError::not_found("Bağlı hesap bulunamadı."));
    }
    Ok(Json(DeleteOAuthResponse { deleted }))
}

pub async fn start(
    State(state): State<AppState>,
    Path(platform_str): Path<String>,
    Query(query): Query<StartQuery>,
) -> AppResult<Response> {
    let platform = Platform::from_str(&platform_str)
        .map_err(|msg| AppError::bad_request(msg, None))?;

    let state_token = generate_random_token(24);
    let (verifier, challenge) = generate_pkce_pair();
    state
        .db
        .save_oauth_state(&state_token, platform, &verifier)
        .await?;

    let authorize_url = state
        .providers
        .build_oauth_authorize_url(
            platform,
            &state_token,
            &challenge,
            &state.db,
            &state.cipher,
        )
        .await?;

    if query.redirect == Some(1) {
        Ok(Redirect::temporary(&authorize_url).into_response())
    } else {
        Ok(Json(StartOAuthResponse { authorize_url }).into_response())
    }
}

pub async fn callback(
    State(state): State<AppState>,
    Path(platform_str): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let Ok(platform) = Platform::from_str(&platform_str) else {
        return Html(render_oauth_result_html(
            false,
            "Geçersiz platform parametresi.",
        ))
        .into_response();
    };

    if let Some(err) = params.get("error") {
        let desc = params
            .get("error_description")
            .cloned()
            .unwrap_or_else(|| err.clone());
        return Html(render_oauth_result_html(
            false,
            &format!("{} yetkilendirme reddedildi: {}", platform.display_name(), desc),
        ))
        .into_response();
    }

    let (Some(code), Some(oauth_state)) = (params.get("code"), params.get("state")) else {
        return Html(render_oauth_result_html(
            false,
            "Eksik OAuth code veya state parametresi.",
        ))
        .into_response();
    };

    let verifier = match state.db.take_oauth_state(oauth_state, platform).await {
        Ok(Some(v)) => v,
        _ => {
            return Html(render_oauth_result_html(
                false,
                "OAuth güvenlik doğrulaması (state) geçersiz veya süresi dolmuş.",
            ))
            .into_response();
        }
    };

    match state
        .providers
        .exchange_oauth_code(platform, code, &verifier, &state.db, &state.cipher)
        .await
    {
        Ok(acct) => Html(render_oauth_result_html(
            true,
            &format!(
                "{} hesabı (@{}) başarıyla bağlandı.",
                platform.display_name(),
                acct.handle
            ),
        ))
        .into_response(),
        Err(err) => Html(render_oauth_result_html(false, &err.to_string())).into_response(),
    }
}

pub async fn insights(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<InsightsQuery>,
) -> AppResult<Json<PrivateInsightsReport>> {
    let account = state
        .db
        .get_oauth_account_secret(&id, &state.cipher)
        .await?
        .ok_or_else(|| AppError::not_found("Bağlı OAuth hesabı bulunamadı."))?;

    let days = query.days.unwrap_or(28);
    let report = state
        .providers
        .fetch_private_insights(&account, days, &state.db, &state.cipher)
        .await?;
    Ok(Json(report))
}

pub async fn demo_connect(
    State(state): State<AppState>,
    Path(platform_str): Path<String>,
) -> AppResult<Json<OAuthAccountView>> {
    let platform = Platform::from_str(&platform_str)
        .map_err(|msg| AppError::bad_request(msg, None))?;

    let (ext_id, handle, display_name, scopes) = match platform {
        Platform::Youtube => (
            "demo_yt_mine".to_string(),
            "studyo_tr".to_string(),
            "Stüdyo TR (Demo OAuth)".to_string(),
            "youtube.readonly yt-analytics.readonly".to_string(),
        ),
        Platform::Instagram => (
            "demo_ig_mine".to_string(),
            "studyo.tr".to_string(),
            "Stüdyo TR Business (Demo)".to_string(),
            "instagram_basic instagram_manage_insights".to_string(),
        ),
        Platform::Tiktok => (
            "demo_tt_mine".to_string(),
            "studyo.tr".to_string(),
            "Stüdyo TR TikTok (Demo)".to_string(),
            "user.info.stats video.list".to_string(),
        ),
    };

    let expires_at = Some((Utc::now() + Duration::days(30)).to_rfc3339());
    let view = state
        .db
        .upsert_oauth_account(
            platform,
            ext_id,
            handle,
            display_name,
            format!("demo-access-token-{}", platform.as_str()),
            Some(format!("demo-refresh-token-{}", platform.as_str())),
            scopes,
            true,
            expires_at,
            &state.cipher,
        )
        .await?;

    Ok(Json(view))
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn render_oauth_result_html(success: bool, message: &str) -> String {
    let safe_msg = escape_html(message);
    let title = if success {
        "Bağlantı Başarılı"
    } else {
        "Bağlantı Tamamlanamadı"
    };
    let redirect_meta = if success {
        r#"<meta http-equiv="refresh" content="2;url=/#oauth">"#
    } else {
        ""
    };
    format!(
        r#"<!doctype html>
<html lang="tr">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
{redirect_meta}
<title>{title} — SosyalPulse</title>
<style>
  body {{ font-family: system-ui, -apple-system, sans-serif; margin: 0; min-height: 100vh; display: grid; place-items: center; background: #f6f5f1; color: #15171a; padding: 1.5rem; }}
  .card {{ max-width: 460px; background: #fff; border: 1px solid #e5e3dc; border-radius: 12px; padding: 1.5rem; }}
  h1 {{ font-size: 1.125rem; margin: 0 0 0.5rem; }}
  p {{ margin: 0 0 1rem; color: #59606b; line-height: 1.5; }}
  a {{ display: inline-block; padding: 0.55rem 0.9rem; border-radius: 8px; background: #1d4ed8; color: #fff; text-decoration: none; font-weight: 600; font-size: 0.9rem; }}
</style>
</head>
<body>
  <main class="card">
    <h1>{title}</h1>
    <p>{safe_msg}</p>
    <a href="/#oauth">SosyalPulse Paneline Dön</a>
  </main>
</body>
</html>"#
    )
}
