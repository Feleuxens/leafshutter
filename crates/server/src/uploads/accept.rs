//! Accepting finished uploads (#32).

use super::hooks::{HookRequest, HookResponse};
use crate::api::AppState;

/// Called by tusd once all bytes have arrived. Accepting files comes with
/// the next issue; until then a finished upload is answered as not handled.
pub async fn pre_finish(_state: &AppState, _request: &HookRequest) -> anyhow::Result<HookResponse> {
    Ok(HookResponse {
        http_response: Some(HookResponse::respond(
            501,
            &serde_json::json!({ "error": "not_implemented", "message": "uploads are received but not yet accepted" }),
        )),
        ..HookResponse::default()
    })
}
