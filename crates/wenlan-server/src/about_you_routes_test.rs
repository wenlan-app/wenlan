use super::*;
use axum::http::HeaderValue;

/// What the team server puts on every call it passes on for a teammate.
fn teammate() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::team_actor::SECRET_HEADER,
        HeaderValue::from_static(crate::team_actor::secret()),
    );
    headers
}

#[tokio::test]
async fn ux_you_5_a_teammate_neither_reads_nor_changes_the_page() {
    assert!(require_owner(&HeaderMap::new()).is_ok());
    let refused = |error: ServerError| assert!(error.to_string().contains(ONLY_HERE), "{error}");
    refused(
        handle_read(teammate(), Query(ReadQuery::default()))
            .await
            .unwrap_err(),
    );
    refused(
        handle_save(teammate(), Json(AboutYouSaveRequest::default()))
            .await
            .unwrap_err(),
    );
    refused(
        handle_change(teammate(), Json(AboutYouChangeRequest::default()))
            .await
            .unwrap_err(),
    );
    refused(
        handle_undo(teammate(), Json(AboutYouUndoRequest::default()))
            .await
            .unwrap_err(),
    );
}

#[test]
fn ux_you_5_the_team_server_passes_no_call_for_the_page_on() {
    let passed: Vec<_> = crate::team_actor::member_routes()
        .filter(|(_, path)| path.contains("about-you"))
        .collect();
    assert!(passed.is_empty(), "{passed:?}");
}
