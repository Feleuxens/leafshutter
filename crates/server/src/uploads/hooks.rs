//! The JSON tusd sends to its HTTP hook and expects back (tusd v2).
//! See https://tus.github.io/tusd/advanced-topics/hooks/.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct HookRequest {
    #[serde(rename = "Type")]
    pub kind: String,
    #[serde(rename = "Event")]
    pub event: HookEvent,
}

#[derive(Debug, Deserialize)]
pub struct HookEvent {
    #[serde(rename = "Upload")]
    pub upload: HookUpload,
    #[serde(rename = "HTTPRequest")]
    pub http_request: HookHttpRequest,
}

#[derive(Debug, Deserialize)]
pub struct HookUpload {
    /// Empty in the pre-create hook.
    #[serde(rename = "ID", default)]
    pub id: String,
    #[serde(rename = "Size")]
    pub size: Option<i64>,
    #[serde(rename = "SizeIsDeferred", default)]
    pub size_is_deferred: bool,
    #[serde(rename = "MetaData", default)]
    pub metadata: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct HookHttpRequest {
    #[serde(rename = "Header", default)]
    pub header: HashMap<String, Vec<String>>,
}

impl HookHttpRequest {
    /// The client's request headers, as an HTTP header map.
    pub fn headers(&self) -> axum::http::HeaderMap {
        let mut map = axum::http::HeaderMap::new();
        for (name, values) in &self.header {
            let Ok(name) = axum::http::HeaderName::try_from(name.as_str()) else {
                continue;
            };
            for value in values {
                if let Ok(value) = axum::http::HeaderValue::from_str(value) {
                    map.append(name.clone(), value);
                }
            }
        }
        map
    }
}

#[derive(Debug, Default, Serialize)]
pub struct HookResponse {
    #[serde(rename = "HTTPResponse", skip_serializing_if = "Option::is_none")]
    pub http_response: Option<HookHttpResponse>,
    #[serde(rename = "RejectUpload", skip_serializing_if = "std::ops::Not::not")]
    pub reject_upload: bool,
    #[serde(rename = "ChangeFileInfo", skip_serializing_if = "Option::is_none")]
    pub change_file_info: Option<ChangeFileInfo>,
}

#[derive(Debug, Serialize)]
pub struct HookHttpResponse {
    #[serde(rename = "StatusCode")]
    pub status_code: u16,
    #[serde(rename = "Body")]
    pub body: String,
    #[serde(rename = "Header")]
    pub header: HashMap<String, String>,
}

#[derive(Debug, Serialize)]
pub struct ChangeFileInfo {
    #[serde(rename = "ID")]
    pub id: String,
}

impl HookResponse {
    /// Answers the client with a JSON body and a status code.
    pub fn respond(status: u16, body: &impl Serialize) -> HookHttpResponse {
        HookHttpResponse {
            status_code: status,
            body: serde_json::to_string(body).expect("response bodies serialize"),
            header: HashMap::from([("Content-Type".to_owned(), "application/json".to_owned())]),
        }
    }

    /// Refuses to create the upload.
    /// The body has the shape of every API error: `error`, `message`, `params`.
    pub fn reject(status: u16, notice: &crate::api::error::Notice) -> Self {
        let mut body = serde_json::json!({ "error": notice.code, "message": notice.message });
        if !notice.params.is_empty() {
            body["params"] = serde_json::json!(notice.params);
        }
        Self {
            http_response: Some(Self::respond(status, &body)),
            reject_upload: true,
            change_file_info: None,
        }
    }
}
