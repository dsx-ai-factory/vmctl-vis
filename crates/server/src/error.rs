// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use vmctl_viz_api::{ErrorCode, ErrorResponse};

/// Classify expected failures at their source, before adding anyhow context.
#[derive(Debug)]
pub(super) struct ApiError {
    pub code: ErrorCode,
    message: String,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl std::fmt::Display) -> Self {
        Self {
            code,
            message: format!("{message:#}"),
        }
    }

    pub fn invalid(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorCode::InvalidRequest, message)
    }

    pub fn not_found(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn conflict(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorCode::Conflict, message)
    }

    pub fn unavailable(message: impl std::fmt::Display) -> Self {
        Self::new(ErrorCode::Unavailable, message)
    }

    /// Reading a user-selected manifest differs from arbitrary backend I/O.
    pub fn manifest(error: anyhow::Error) -> Self {
        let code = match error
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind)
        {
            Some(std::io::ErrorKind::NotFound) => ErrorCode::NotFound,
            Some(std::io::ErrorKind::PermissionDenied) => ErrorCode::Unavailable,
            Some(std::io::ErrorKind::InvalidData) | None => ErrorCode::InvalidRequest,
            Some(_) => ErrorCode::Internal,
        };
        Self::new(code, error)
    }

    fn status(&self) -> StatusCode {
        match self.code {
            ErrorCode::InvalidRequest => StatusCode::BAD_REQUEST,
            ErrorCode::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            ErrorCode::Unauthorized => StatusCode::UNAUTHORIZED,
            ErrorCode::NotFound => StatusCode::NOT_FOUND,
            ErrorCode::Conflict => StatusCode::CONFLICT,
            ErrorCode::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

/// Keep extractor failures in the same JSON error contract as domain failures.
pub(super) struct ApiJson<T>(pub T);

impl<S, T> axum::extract::FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: serde::de::DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(
        request: axum::extract::Request,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<T>::from_request(request, state)
            .await
            .map_err(|error| {
                let code = if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    ErrorCode::PayloadTooLarge
                } else {
                    ErrorCode::InvalidRequest
                };
                ApiError::new(code, error.body_text())
            })?;
        Ok(Self(value))
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        let code = error
            .downcast_ref::<Self>()
            .map_or(ErrorCode::Internal, |error| error.code);
        Self::new(code, error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status(),
            Json(ErrorResponse {
                code: self.code,
                error: self.message,
            }),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::{Body, to_bytes},
        extract::DefaultBodyLimit,
        http::Request,
        routing::post,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn typed_errors_keep_their_code_through_context_and_unclassified_errors_are_internal() {
        for (code, status) in [
            (ErrorCode::InvalidRequest, StatusCode::BAD_REQUEST),
            (ErrorCode::PayloadTooLarge, StatusCode::PAYLOAD_TOO_LARGE),
            (ErrorCode::Unauthorized, StatusCode::UNAUTHORIZED),
            (ErrorCode::NotFound, StatusCode::NOT_FOUND),
            (ErrorCode::Conflict, StatusCode::CONFLICT),
            (ErrorCode::Unavailable, StatusCode::SERVICE_UNAVAILABLE),
            (ErrorCode::Internal, StatusCode::INTERNAL_SERVER_ERROR),
        ] {
            let error = anyhow::Error::new(ApiError::new(code, "cause")).context("outer context");
            let response = ApiError::from(error).into_response();
            assert_eq!(response.status(), status);
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            let error: ErrorResponse = serde_json::from_slice(&body).unwrap();
            assert_eq!(error.code, code);
            assert_eq!(error.error, "outer context: cause");
        }
        let unexpected =
            anyhow::anyhow!("invalid input: conflict: unavailable").context("unexpected failure");
        assert_eq!(
            ApiError::from(unexpected).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        let io = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(
            ApiError::from(anyhow::Error::from(io)).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[tokio::test]
    async fn invalid_json_and_oversized_bodies_use_the_json_error_contract() {
        let router = Router::new()
            .route(
                "/",
                post(|ApiJson(_): ApiJson<vmctl_viz_api::ActionRequest>| async { Json(true) }),
            )
            .layer(DefaultBodyLimit::max(128));
        for (body, status, code) in [
            (
                "{".to_owned(),
                StatusCode::BAD_REQUEST,
                ErrorCode::InvalidRequest,
            ),
            (
                r#"{"action":"unknown"}"#.into(),
                StatusCode::BAD_REQUEST,
                ErrorCode::InvalidRequest,
            ),
            (
                r#"{"action":"up","unexpected":true}"#.into(),
                StatusCode::BAD_REQUEST,
                ErrorCode::InvalidRequest,
            ),
            (
                "x".repeat(129),
                StatusCode::PAYLOAD_TOO_LARGE,
                ErrorCode::PayloadTooLarge,
            ),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::post("/")
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), status);
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let error: ErrorResponse = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(error.code, code);
            assert!(!error.error.is_empty());
        }
    }
}
