// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Enforce the local server boundary before CORS or any request handler runs.
use super::{ApiError, Service};
use axum::{
    extract::{Request, State},
    http::{Uri, header, uri::Authority},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::{net::IpAddr, sync::Arc};

fn authority(value: &str) -> Result<Authority, ApiError> {
    let authority: Authority = value
        .parse()
        .map_err(|_| ApiError::invalid("Invalid backend address."))?;
    if value.contains('@') || (value != authority.host() && authority.port_u16().is_none()) {
        return Err(ApiError::invalid("Invalid backend address."));
    }
    Ok(authority)
}

pub(super) fn validate_origin(value: &str) -> Result<Uri, ApiError> {
    let uri: Uri = value
        .parse()
        .map_err(|_| ApiError::invalid("Invalid browser origin."))?;
    let Some(scheme @ ("http" | "https")) = uri.scheme_str() else {
        return Err(ApiError::invalid("Browser origins must use HTTP or HTTPS."));
    };
    let Some(host) = uri.authority() else {
        return Err(ApiError::invalid("Browser origin needs a host."));
    };
    authority(host.as_str())?;
    if value != format!("{scheme}://{host}") {
        return Err(ApiError::invalid(
            "Browser origins must not include a path, query, or fragment.",
        ));
    }
    Ok(uri)
}

fn validate(request: &Request, service: &Service) -> Result<(), ApiError> {
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = hosts.next();
    if hosts.next().is_some() {
        return Err(ApiError::invalid(
            "Multiple backend addresses are not allowed.",
        ));
    }
    let host = host
        .map(|value| {
            value
                .to_str()
                .map_err(|_| ApiError::invalid("Invalid backend address."))
        })
        .transpose()?;
    // HTTP/2 carries :authority in the URI instead of requiring a Host header.
    let uri_host = request.uri().authority();
    if let (Some(host), Some(uri_host)) = (host, uri_host)
        && !host.eq_ignore_ascii_case(uri_host.as_str())
    {
        return Err(ApiError::invalid("Backend addresses do not match."));
    }
    let host = authority(
        host.or(uri_host.map(Authority::as_str))
            .ok_or_else(|| ApiError::invalid("Backend address is missing."))?,
    )?;
    let hostname = host.host().trim_start_matches('[').trim_end_matches(']');
    if !hostname.eq_ignore_ascii_case("localhost")
        && !matches!(hostname.parse::<IpAddr>(), Ok(ip) if ip.is_loopback())
    {
        return Err(ApiError::invalid(
            "Use a localhost or loopback backend address.",
        ));
    }

    let mut origins = request.headers().get_all(header::ORIGIN).iter();
    if let Some(origin) = origins.next() {
        if origins.next().is_some() {
            return Err(ApiError::invalid(
                "Multiple browser origins are not allowed.",
            ));
        }
        let origin = origin
            .to_str()
            .map_err(|_| ApiError::invalid("Invalid browser origin."))?;
        let uri = validate_origin(origin)?;
        let same_origin = uri.scheme_str() == Some("http")
            && uri.authority().is_some_and(|value| {
                value.host().eq_ignore_ascii_case(host.host())
                    && value.port_u16().unwrap_or(80) == host.port_u16().unwrap_or(80)
            });
        if !same_origin
            && !service
                .config
                .origins
                .iter()
                .any(|allowed| allowed == origin)
        {
            return Err(ApiError::invalid("Browser origin is not allowed."));
        }
    }
    Ok(())
}

pub(super) async fn guard(
    State(service): State<Arc<Service>>,
    request: Request,
    next: Next,
) -> Response {
    match validate(&request, &service) {
        Ok(()) => next.run(request).await,
        Err(error) => error.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;
    use axum::{body::Body, http::StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn local_clients_same_origin_and_explicit_origins_remain_available() {
        let service = Service::new(Config {
            origins: vec![
                "http://127.0.0.1:8080".into(),
                "https://editor.example".into(),
            ],
            ..Default::default()
        })
        .unwrap();
        for (host, origin) in [
            ("localhost:8787", None),
            ("127.0.0.1:8787", None),
            ("[::1]:8787", None),
            ("127.0.0.1:49152", Some("http://127.0.0.1:49152")),
            ("localhost:8787", Some("http://localhost:8787")),
            ("[::1]:8787", Some("http://[::1]:8787")),
            ("localhost:80", Some("http://localhost")),
            ("127.0.0.1:8787", Some("http://127.0.0.1:8080")),
            ("127.0.0.1:8787", Some("https://editor.example")),
        ] {
            let mut request = Request::builder()
                .uri("/api/snapshot")
                .header(header::HOST, host);
            if let Some(origin) = origin {
                request = request.header(header::ORIGIN, origin);
            }
            let response = service
                .router()
                .unwrap()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "host={host}, origin={origin:?}"
            );
        }
        // A browser preflight must still receive the explicit CORS grant.
        let response = service
            .router()
            .unwrap()
            .oneshot(
                Request::builder()
                    .method("OPTIONS")
                    .uri("/api/stacks")
                    .header(header::HOST, "127.0.0.1:8787")
                    .header(header::ORIGIN, "https://editor.example")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(response.status().is_success());
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "https://editor.example"
        );
    }

    #[test]
    fn malformed_and_ambiguous_authorities_and_origins_are_rejected() {
        let service = Service::new(Config::default()).unwrap();
        for host in [
            "evil.example",
            "localhost.evil.example",
            "127.0.0.1.evil.example",
            "user@localhost:8787",
            "localhost:99999",
            "localhost:invalid",
            "192.0.2.1:8787",
        ] {
            let request = Request::builder()
                .uri("/api/snapshot")
                .header(header::HOST, host)
                .body(Body::empty())
                .unwrap();
            assert!(validate(&request, &service).is_err(), "accepted {host}");
        }
        for request in [
            Request::builder()
                .uri("/api/snapshot")
                .body(Body::empty())
                .unwrap(),
            Request::builder()
                .uri("http://evil.example/api/snapshot")
                .header(header::HOST, "localhost:8787")
                .body(Body::empty())
                .unwrap(),
            Request::builder()
                .uri("/api/snapshot")
                .header(header::HOST, "localhost:8787")
                .header(header::HOST, "evil.example")
                .body(Body::empty())
                .unwrap(),
            Request::builder()
                .uri("/api/snapshot")
                .header(header::HOST, "localhost:8787")
                .header(header::ORIGIN, "http://localhost:8787")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        ] {
            assert!(validate(&request, &service).is_err());
        }
        let request = Request::builder()
            .uri("http://localhost:8787/api/snapshot")
            .body(Body::empty())
            .unwrap();
        validate(&request, &service).unwrap();
        for origin in [
            "null",
            "*",
            "file://localhost",
            "https://editor.example/path",
            "https://editor.example?query",
            "https://editor.example#fragment",
            "https://user@editor.example",
        ] {
            assert!(
                Service::new(Config {
                    origins: vec![origin.into()],
                    ..Default::default()
                })
                .is_err(),
                "accepted {origin}"
            );
        }
    }

    #[test]
    fn rejection_diagnostics_are_specific_and_deterministic() {
        let service = Service::new(Config::default()).unwrap();
        for (headers, uri, expected) in [
            (vec![], "/api/snapshot", "Backend address is missing."),
            (
                vec![("host", "localhost:invalid")],
                "/api/snapshot",
                "Invalid backend address.",
            ),
            (
                vec![("host", "rebound.example")],
                "/api/snapshot",
                "Use a localhost or loopback backend address.",
            ),
            (
                vec![("host", "localhost"), ("host", "localhost")],
                "/api/snapshot",
                "Multiple backend addresses are not allowed.",
            ),
            (
                vec![("host", "localhost")],
                "http://rebound.example/api/snapshot",
                "Backend addresses do not match.",
            ),
            (
                vec![
                    ("host", "localhost"),
                    ("origin", "http://localhost"),
                    ("origin", "http://localhost"),
                ],
                "/api/snapshot",
                "Multiple browser origins are not allowed.",
            ),
            (
                vec![
                    ("host", "localhost"),
                    ("origin", "https://untrusted.example"),
                ],
                "/api/snapshot",
                "Browser origin is not allowed.",
            ),
        ] {
            let mut request = Request::builder().uri(uri);
            for (name, value) in headers {
                request = request.header(name, value);
            }
            assert_eq!(
                validate(&request.body(Body::empty()).unwrap(), &service)
                    .unwrap_err()
                    .to_string(),
                expected
            );
        }
        for (origin, expected) in [
            ("\n", "Invalid browser origin."),
            ("null", "Browser origins must use HTTP or HTTPS."),
            (
                "https://editor.example/path",
                "Browser origins must not include a path, query, or fragment.",
            ),
        ] {
            assert_eq!(validate_origin(origin).unwrap_err().to_string(), expected);
        }
    }
}
