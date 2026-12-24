// SPDX-License-Identifier: Apache-2.0
//! `X-Wenlan-Space` HTTP header extractor (dual-read for backward compat).
//!
//! Accepts both `X-Wenlan-Space: <name>` (new, preferred) and `X-Origin-Space: <name>` (legacy).
//! Prefers the new header; falls back to legacy if only that is present.
//! Most handlers use it as a fallback applied only when the request body omits the `space` field.
//! Repair preparation handlers instead require body/report scope to match a present header.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::HeaderMap;

use crate::error::ServerError;

pub const HEADER_NAME: &str = "x-wenlan-space";
pub const HEADER_NAME_LEGACY: &str = "x-origin-space";

#[derive(Debug, Clone, Default)]
pub struct SpaceHeader(pub Option<String>);

impl<S> FromRequestParts<S> for SpaceHeader
where
    S: Send + Sync,
{
    type Rejection = ServerError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        space_from_headers(&parts.headers).map(SpaceHeader)
    }
}

/// The id of the Space a web connection was allowed into, sent next to its name.
pub const SPACE_ID_HEADER: &str = "x-wenlan-space-id";

/// Refuses a web connection whose Space name now belongs to another Space, or
/// to none. Callers that send no id (every local tool, the app) pass through.
pub(crate) async fn guard_space_id(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let Some(id) = req.headers().get(SPACE_ID_HEADER).cloned() else {
        return next.run(req).await;
    };
    let name = req
        .headers()
        .get(HEADER_NAME)
        .and_then(|value| std::str::from_utf8(value.as_bytes()).ok())
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    let db = state.read().await.db.clone();
    let now = match db {
        Some(db) => match db.get_space_without_private_counts(&name).await {
            Ok(space) => space.map(|space| space.id),
            Err(error) => return ServerError::from(error).into_response(),
        },
        None => None,
    };
    if now.is_some_and(|now| now.as_bytes() == id.as_bytes()) {
        return next.run(req).await;
    }
    ServerError::ValidationError(
        "web_access_space_gone: The Space this connection was allowed into was renamed or deleted, so nothing was read \
         or saved. To go on, connect again in Wenlan and choose a Space."
            .to_string(),
    )
    .into_response()
}

/// Refuses a caller limited to one Space on a route that names items by raw id
/// or time across the whole library. Only the person's app uses those.
pub(crate) fn refuse_space_limit(headers: &HeaderMap) -> Result<(), ServerError> {
    match space_from_headers(headers)? {
        Some(space) if !space.trim().is_empty() => Err(ServerError::ValidationError(
            "This connection is limited to one Space, and this step works on the whole library. \
             Nothing was changed. Do it in Wenlan, or without the limit."
                .into(),
        )),
        _ => Ok(()),
    }
}

/// The Space a request names in its header, for a handler that already takes
/// the whole header map.
pub fn space_from_headers(headers: &HeaderMap) -> Result<Option<String>, ServerError> {
    Ok(headers
        .get(HEADER_NAME)
        .or_else(|| headers.get(HEADER_NAME_LEGACY))
        .map(|value| {
            std::str::from_utf8(value.as_bytes())
                .map_err(|_| ServerError::ValidationError("invalid Space header".to_string()))
        })
        .transpose()?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    fn build_parts(headers: &[(&str, &str)]) -> Parts {
        let mut req = Request::builder();
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        req.body(()).unwrap().into_parts().0
    }

    #[tokio::test]
    async fn missing_header_yields_none() {
        let mut parts = build_parts(&[]);
        let SpaceHeader(val) = SpaceHeader::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(val, None);
    }

    #[tokio::test]
    async fn present_header_yields_some() {
        let mut parts = build_parts(&[("X-Origin-Space", "career")]);
        let SpaceHeader(val) = SpaceHeader::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(val.as_deref(), Some("career"));
    }

    #[tokio::test]
    async fn empty_header_yields_none() {
        let mut parts = build_parts(&[("X-Origin-Space", "   ")]);
        let SpaceHeader(val) = SpaceHeader::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(val, None);
    }

    #[tokio::test]
    async fn legacy_origin_header_still_read() {
        let mut parts = build_parts(&[("X-Origin-Space", "career")]);
        let SpaceHeader(val) = SpaceHeader::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(val.as_deref(), Some("career"));
    }

    #[tokio::test]
    async fn wenlan_header_read() {
        let mut parts = build_parts(&[("X-Wenlan-Space", "health")]);
        let SpaceHeader(val) = SpaceHeader::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(val.as_deref(), Some("health"));
    }

    #[tokio::test]
    async fn wenlan_header_accepts_valid_utf8_space_names() {
        let mut parts = build_parts(&[]);
        parts.headers.insert(
            HEADER_NAME,
            axum::http::HeaderValue::from_bytes("研究空間".as_bytes()).unwrap(),
        );

        let SpaceHeader(val) = SpaceHeader::from_request_parts(&mut parts, &())
            .await
            .unwrap();

        assert_eq!(val.as_deref(), Some("研究空間"));
    }

    #[tokio::test]
    async fn wenlan_header_wins_when_both_names_are_present() {
        let mut parts = build_parts(&[
            ("X-Origin-Space", "legacy"),
            ("X-Wenlan-Space", "preferred"),
        ]);
        let SpaceHeader(val) = SpaceHeader::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(val.as_deref(), Some("preferred"));
    }

    #[tokio::test]
    async fn malformed_preferred_header_is_rejected_instead_of_falling_back() {
        let mut parts = build_parts(&[("X-Origin-Space", "legacy")]);
        parts.headers.insert(
            HEADER_NAME,
            axum::http::HeaderValue::from_bytes(&[0xff]).unwrap(),
        );

        let result = SpaceHeader::from_request_parts(&mut parts, &()).await;

        assert!(
            result.is_err(),
            "a malformed preferred selector must not become Global or use the legacy selector"
        );
    }
}
