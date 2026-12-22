use axum::{
    Router,
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "web/dist"]
struct WebAssets;

pub fn router() -> Router {
    Router::new()
        .route("/", get(|| async { Redirect::temporary("/admin/") }))
        .route("/admin", get(|| async { Redirect::permanent("/admin/") }))
        .route("/admin/", get(index_html))
        .route("/admin/{*path}", get(static_or_spa))
}

async fn index_html() -> Response {
    serve_asset("index.html")
}

async fn static_or_spa(uri: Uri) -> Response {
    let raw = uri
        .path()
        .trim_start_matches("/admin/")
        .trim_start_matches('/');
    if raw.is_empty() {
        return serve_asset("index.html");
    }

    if WebAssets::get(raw).is_some() {
        return serve_asset(raw);
    }

    // Fall back to SPA index.html for client-side /admin/* routes.
    // Return 404 only for paths that look like missing API or asset files.
    if raw.starts_with("api/") || raw.contains('.') {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    serve_asset("index.html")
}

fn serve_asset(path: &str) -> Response {
    let Some(content) = WebAssets::get(path) else {
        return (
            StatusCode::NOT_FOUND,
            "Admin UI bundle missing; run `npm --prefix web run build`",
        )
            .into_response();
    };

    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path == "index.html" {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime.as_ref().to_string()),
            (header::CACHE_CONTROL, cache.to_string()),
        ],
        content.data.into_owned(),
    )
        .into_response()
}
