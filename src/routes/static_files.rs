use axum::extract::Path;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "web/"]
struct WebAssets;

pub async fn index() -> Response {
    serve_asset("index.html")
}

pub async fn asset(Path(path): Path<String>) -> Response {
    let trimmed = path.trim_start_matches('/');
    if trimmed.is_empty() {
        return serve_asset("index.html");
    }
    serve_asset(trimmed)
}

fn serve_asset(path: &str) -> Response {
    match WebAssets::get(path) {
        Some(content) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            let mut resp = (StatusCode::OK, content.data.into_owned()).into_response();
            if let Ok(ct) = HeaderValue::from_str(mime.as_ref()) {
                resp.headers_mut().insert(CONTENT_TYPE, ct);
            }
            let cache_val = if path == "index.html" {
                "no-cache"
            } else {
                "public, max-age=3600"
            };
            resp.headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static(cache_val));
            resp
        }
        None => (StatusCode::NOT_FOUND, "Kaynak bulunamadı").into_response(),
    }
}
