//! `POST /register`: the registration, once.

use axum::Json;
use axum::http::StatusCode;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::shared::containers::request::Which;
use diverge_sdk::civilization::key;
use serde_json::{Value, json};

use crate::Arguments;

/// `POST /register`: `204`, where the arguments are [`Arguments`] and the
/// tool is one agent's own, which its image's scope makes it. `400` and why,
/// where they are not. There is nothing to keep of it.
pub async fn register(Json(request): Json<Request>) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    let refused = |kind: &str, why: String| (StatusCode::BAD_REQUEST, Json(json!({ "kind": kind, "error": why })));
    let Arguments {} = serde_json::from_value(request.arguments.clone()).map_err(|error| refused("arguments", error.to_string()))?;
    match &request.which {
        Which::Owner(key::Owner::Agent(_)) => Ok(StatusCode::NO_CONTENT),
        _ => Err(refused("owner", "Git-Explorer is one agent's own, and this registration names no agent as its owner".to_string())),
    }
}
