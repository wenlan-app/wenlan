// SPDX-License-Identifier: Apache-2.0
//! The one check for "only the person may do this" (UX-WHO-17).
//!
//! `route_registry/who_may.txt` says for every request that changes something
//! who may make it. [`gate`] runs after `person_key::gate` has settled who is
//! asking and before any handler, so a `person` row needs no check of its own.

use axum::extract::{MatchedPath, Request};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::collections::HashSet;
use std::sync::OnceLock;

use crate::error::ServerError;

const TABLE: &str = include_str!("route_registry/who_may.txt");

/// The table's rows: method, path and who may.
fn rows() -> impl Iterator<Item = [&'static str; 3]> {
    TABLE
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<_> = line.split('|').collect();
            <[&str; 3]>::try_from(fields).unwrap_or_else(|_| panic!("who_may.txt: {line}"))
        })
}

fn is_the_persons(method: &Method, path: &str) -> bool {
    static PERSON: OnceLock<HashSet<(String, &'static str)>> = OnceLock::new();
    PERSON
        .get_or_init(|| {
            rows()
                .filter(|[_, _, who]| *who == "person")
                .map(|[method, path, _]| (method.to_uppercase(), path))
                .collect()
        })
        .contains(&(method.as_str().to_string(), path))
}

pub(crate) async fn gate(request: Request, next: Next) -> Response {
    let theirs = request
        .extensions()
        .get::<MatchedPath>()
        .is_some_and(|path| is_the_persons(request.method(), path.as_str()));
    if theirs {
        if let Err(refusal) = only_the_person(request.headers()) {
            return refusal.into_response();
        }
    }
    next.run(request).await
}

/// The same refusal for a handler whose answer depends on what it touches.
pub(crate) fn only_the_person(headers: &HeaderMap) -> Result<(), ServerError> {
    if crate::memory_routes::caller_is_person(headers) {
        return Ok(());
    }
    Err(ServerError::Structured {
        status: StatusCode::FORBIDDEN,
        body: serde_json::json!({
            "code": "needs_the_person",
            "error": "needs_the_person: only the person can do this. Ask them to do it in \
                      Wenlan. Nothing was changed.",
        }),
    })
}

#[cfg(test)]
#[path = "who_may_test.rs"]
mod who_may_test;
