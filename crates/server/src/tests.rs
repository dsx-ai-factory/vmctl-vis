// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

use super::*;
use axum::{
    body::{Body, to_bytes},
    http::{Request as HttpRequest, StatusCode},
};
use std::os::unix::fs::PermissionsExt;
use tower::ServiceExt;

fn assert_api_error(
    response: (StatusCode, serde_json::Value),
    status: StatusCode,
    code: ErrorCode,
) {
    assert_eq!(response.0, status, "{}", response.1);
    let error: ErrorResponse = serde_json::from_value(response.1).unwrap();
    assert_eq!(error.code, code);
    assert!(!error.error.is_empty());
}

#[tokio::test]
async fn browser_requests_reject_rebound_hosts_and_untrusted_origins_before_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("lab.yaml");
    std::fs::write(&manifest, "version: '0.6'\nname: lab\n").unwrap();
    for token in ["", "test-token"] {
        for (host, origin) in [
            ("rebound.example:8787", None),
            ("rebound.example:8787", Some("http://rebound.example:8787")),
            ("127.0.0.1:8787", Some("https://untrusted.example")),
            ("127.0.0.1:8787", Some("http://127.0.0.1:4444")),
            ("localhost:8787", Some("http://localhost:4444")),
            ("localhost:8787", Some("https://localhost:8787")),
            ("127.0.0.1:8787", Some("null")),
        ] {
            let service = Service::new(Config {
                token: token.into(),
                ..Default::default()
            })
            .unwrap();
            for method in ["GET", "POST", "OPTIONS"] {
                let mut request = HttpRequest::builder()
                    .method(method)
                    .uri(if method == "GET" {
                        "/api/snapshot"
                    } else {
                        "/api/stacks"
                    })
                    .header(header::HOST, host)
                    .header(header::AUTHORIZATION, "Bearer test-token")
                    .header(header::CONTENT_TYPE, "application/json");
                if let Some(origin) = origin {
                    request = request.header(header::ORIGIN, origin);
                }
                let response = service
                    .router()
                    .unwrap()
                    .oneshot(
                        request
                            .body(Body::from(
                                serde_json::json!({"path": manifest}).to_string(),
                            ))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert!(
                    response.status().is_client_error(),
                    "accepted {method}, host={host}, origin={origin:?}, token={token:?}"
                );
                assert!(service.data.lock().await.paths.is_empty());
            }
        }
    }
}

#[tokio::test]
async fn connection_token_is_optional_and_enforced_only_when_configured() {
    assert!(Config::default().token.is_empty());
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("lab.yaml");
    std::fs::write(&manifest, "version: '0.6'\nname: lab\n").unwrap();
    for token in ["", "test-token"] {
        let service = Service::new(Config {
            token: token.into(),
            ..Default::default()
        })
        .unwrap();
        for authorization in [None, Some("Bearer wrong-token"), Some("Bearer test-token")] {
            let expected = if token.is_empty() || authorization == Some("Bearer test-token") {
                StatusCode::OK
            } else {
                StatusCode::UNAUTHORIZED
            };
            for (method, path, body) in [
                ("GET", "/api/snapshot", String::new()),
                (
                    "POST",
                    "/api/stacks",
                    serde_json::json!({"path": manifest}).to_string(),
                ),
            ] {
                let mut request = HttpRequest::builder()
                    .method(method)
                    .uri(path)
                    .header(header::HOST, "127.0.0.1:8787")
                    .header(header::CONTENT_TYPE, "application/json");
                if let Some(authorization) = authorization {
                    request = request.header(header::AUTHORIZATION, authorization);
                }
                let response = service
                    .router()
                    .unwrap()
                    .oneshot(request.body(Body::from(body)).unwrap())
                    .await
                    .unwrap();
                assert_eq!(
                    response.status(),
                    expected,
                    "{method} {path}, token={token:?}, authorization={authorization:?}"
                );
            }
        }
        service.request_shutdown();
        let response = service
            .router()
            .unwrap()
            .oneshot(
                HttpRequest::builder()
                    .header(header::HOST, "127.0.0.1:8787")
                    .uri("/api/snapshot")
                    .header(header::AUTHORIZATION, "Bearer test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[tokio::test]
async fn cors_origin_allowlist_applies_with_or_without_a_connection_token() {
    for token in ["", "test-token"] {
        let service = Service::new(Config {
            token: token.into(),
            ..Default::default()
        })
        .unwrap();
        for (origin, allowed) in [
            ("http://127.0.0.1:8080", true),
            ("https://untrusted.example", false),
        ] {
            let response = service
                .router()
                .unwrap()
                .oneshot(
                    HttpRequest::builder()
                        .header(header::HOST, "127.0.0.1:8787")
                        .method("OPTIONS")
                        .uri("/api/stacks")
                        .header(header::ORIGIN, origin)
                        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                        .header(
                            header::ACCESS_CONTROL_REQUEST_HEADERS,
                            "authorization,content-type",
                        )
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN),
                allowed.then_some(&HeaderValue::from_static(origin)),
                "token={token:?}, origin={origin}"
            );
        }
    }
}

#[tokio::test]
async fn http_errors_distinguish_invalid_input_conflicts_missing_resources_and_outages() {
    let f = Fixture::new().await;
    let stack = f.service.stack(&id("lab")).await.unwrap();
    let path = Path::new(stack.path.as_deref().unwrap());
    let original = std::fs::read_to_string(path).unwrap();
    let apply = format!("/api/stacks/{}/apply", stack.id);
    let actions = format!("/api/stacks/{}/actions", stack.id);
    let resources = format!("/api/stacks/{}/resources/actions", stack.id);
    let valid = serde_json::json!({"yaml":original, "expected_revision":stack.revision});
    assert_api_error(
        f.api("POST", &apply, valid.clone(), false).await,
        StatusCode::UNAUTHORIZED,
        ErrorCode::Unauthorized,
    );
    for (body, status, code) in [
        (
            serde_json::json!({"yaml":"invalid: [", "expected_revision":stack.revision}),
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
        ),
        (
            serde_json::json!({"yaml":original, "expected_revision":"old"}),
            StatusCode::CONFLICT,
            ErrorCode::Conflict,
        ),
        (
            serde_json::json!({"yaml":original.replace("name: lab", "name: other"), "expected_revision":stack.revision}),
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
        ),
    ] {
        assert_api_error(f.api("POST", &apply, body, true).await, status, code);
    }
    assert_api_error(
        f.api(
            "GET",
            "/api/stacks/unknown/manifest",
            serde_json::Value::Null,
            true,
        )
        .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    );
    assert_api_error(
        f.api(
            "GET",
            "/api/terminals/unknown?after=bad",
            serde_json::Value::Null,
            true,
        )
        .await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    );

    let duplicate = f.dir.path().join("duplicate.yaml");
    std::fs::write(&duplicate, &original).unwrap();
    assert_api_error(
        f.api(
            "POST",
            "/api/stacks",
            serde_json::json!({"path":duplicate}),
            true,
        )
        .await,
        StatusCode::CONFLICT,
        ErrorCode::Conflict,
    );

    // All operation routes share the atomic admission check, including Apply.
    let requests = [
        (&apply, valid.clone()),
        (&actions, serde_json::json!({"action":"up"})),
        (
            &resources,
            serde_json::json!({"name":"app", "action":"stop"}),
        ),
    ];
    let permit = f.service.acquire_action().unwrap();
    for (route, body) in &requests {
        assert_api_error(
            f.api("POST", route, body.clone(), true).await,
            StatusCode::CONFLICT,
            ErrorCode::Conflict,
        );
    }
    drop(permit);
    f.service.prepare_close();
    for (route, body) in &requests {
        assert_api_error(
            f.api("POST", route, body.clone(), true).await,
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::Unavailable,
        );
    }
    f.service.cancel_close();

    std::fs::write(f.dir.path().join("invalid"), "").unwrap();
    assert_api_error(
        f.api("POST", &apply, valid.clone(), true).await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    );
    std::fs::remove_file(f.dir.path().join("invalid")).unwrap();

    // Read the authoritative VM state at admission, rather than using the snapshot.
    std::fs::write(f.dir.path().join("state"), "stopped").unwrap();
    assert_api_error(
        f.api(
            "POST",
            &resources,
            serde_json::json!({"name":"app", "action":"stop"}),
            true,
        )
        .await,
        StatusCode::CONFLICT,
        ErrorCode::Conflict,
    );
    assert_api_error(
        f.api(
            "POST",
            &format!("/api/stacks/{}/terminals", stack.id),
            serde_json::json!({"name":"app", "size":{"rows":24,"cols":80}}),
            true,
        )
        .await,
        StatusCode::CONFLICT,
        ErrorCode::Conflict,
    );
    std::fs::remove_file(&f.service.config.vm_bin).unwrap();
    assert_api_error(
        f.api(
            "POST",
            &resources,
            serde_json::json!({"name":"app", "action":"up"}),
            true,
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Unavailable,
    );
    assert_api_error(
        f.api("POST", &apply, valid, true).await,
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Unavailable,
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    assert!(!f.dir.path().join("actions").exists());
    assert!(f.service.data.lock().await.jobs.is_empty());

    std::fs::remove_file(path).unwrap();
    assert_api_error(
        f.api(
            "GET",
            &format!("/api/stacks/{}/manifest", stack.id),
            serde_json::Value::Null,
            true,
        )
        .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    );
    f.service.request_shutdown();
    assert_api_error(
        f.api("GET", "/api/snapshot", serde_json::Value::Null, true)
            .await,
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Unavailable,
    );
}

#[tokio::test]
async fn external_manifest_edits_refresh_snapshots_without_running_actions() {
    // A long interval proves that notifications, not periodic polling, drive
    // these updates, including manifests discovered without registration.
    let f = Fixture::with_poll_interval(Duration::from_secs(60)).await;
    let initial = f.service.stack(&id("lab")).await.unwrap();
    let path = PathBuf::from(initial.path.unwrap());
    let original = std::fs::read_to_string(&path).unwrap();
    let poll = tokio::spawn(f.service.clone().poll());
    // Synchronize with completion of the initial observation without relying
    // on a fixed process-startup delay.
    f.service.data.lock().await.snapshot.observed_at = 0;
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.service.data.lock().await.snapshot.observed_at == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let changed = original + "  worker:\n    image: fixture/app:latest\n    cpus: 4\n";
    let replacement = f.dir.path().join(".external.yaml");
    std::fs::write(&replacement, &changed).unwrap();
    std::fs::rename(replacement, &path).unwrap();
    let expected = vmctl_vis_core::comparison::revision(&document(&path).unwrap().config);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let stack = f.service.stack(&id("lab")).await.unwrap();
            if stack.revision.as_deref() == Some(&expected) {
                assert!(
                    stack
                        .resources
                        .iter()
                        .any(|r| r.name == "worker" && r.declared)
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    for contents in [Some("vms: ["), None, Some(changed.as_str())] {
        match contents {
            Some(yaml) => std::fs::write(&path, yaml).unwrap(),
            None => std::fs::remove_file(&path).unwrap(),
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let stack = f.service.stack(&id("lab")).await.unwrap();
                let matched = match contents {
                    Some(yaml) if yaml == changed => stack.revision.as_deref() == Some(&expected),
                    Some(_) => stack.manifest_error.is_some() && stack.revision.is_none(),
                    None => stack
                        .manifest_error
                        .as_ref()
                        .is_some_and(|e| e.contains("No such file")),
                };
                if matched {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }
    // External runtime actions are still picked up by observation. No action
    // is inferred from either the file change or the resulting runtime state.
    std::fs::write(f.dir.path().join("state"), "stopped").unwrap();
    f.service.refresh.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !f
            .service
            .stack(&id("lab"))
            .await
            .unwrap()
            .resources
            .iter()
            .any(|r| r.name == "app" && r.state == "stopped")
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    f.service.request_shutdown();
    tokio::time::timeout(Duration::from_secs(2), poll)
        .await
        .unwrap()
        .unwrap();
    assert!(!f.dir.path().join("actions").exists());
    assert!(f.service.data.lock().await.jobs.is_empty());
}

#[tokio::test]
async fn apply_saves_the_current_model_and_restarts_using_the_original_host_path() {
    let f = Fixture::new().await;
    let stack = f.service.stack(&id("lab")).await.unwrap();
    let path = Path::new(stack.path.as_deref().unwrap());
    let mut config = document(path).unwrap().config;
    config.vms.get_mut("app").unwrap().cpus = Some(4);
    let yaml = vmctl_vis_core::document_yaml(&config).unwrap() + "\n# " + &"x".repeat(20_000);
    let body = serde_json::json!({"yaml":yaml, "expected_revision":stack.revision});
    let route = format!("/api/stacks/{}/apply", stack.id);
    assert_eq!(
        f.api("POST", &route, body.clone(), false).await.0,
        StatusCode::UNAUTHORIZED
    );
    let permissions = std::fs::metadata(path).unwrap().permissions().mode();
    let (status, result) = f.api("POST", &route, body, true).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(document(path).unwrap().config, config);
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode(),
        permissions
    );
    assert_eq!(f.finish().await.state, JobState::Succeeded);
    let actions: Vec<Vec<String>> = std::fs::read_to_string(f.dir.path().join("actions"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        actions,
        vec![
            vec!["stack", "stop", "-f", path.to_str().unwrap()],
            vec!["stack", "up", "-f", path.to_str().unwrap(), "--force"]
        ]
    );
    f.service.observe().await;
    assert_eq!(
        f.service.stack(&id("lab")).await.unwrap().revision,
        Some(vmctl_vis_core::comparison::revision(&config))
    );
}

#[tokio::test]
async fn apply_rejects_invalid_stale_renamed_or_busy_requests_without_writing_or_stopping() {
    let f = Fixture::new().await;
    let stack = f.service.stack(&id("lab")).await.unwrap();
    let path = Path::new(stack.path.as_deref().unwrap());
    let original = std::fs::read_to_string(path).unwrap();
    let request = |yaml: String, revision: String| ApplyRequest {
        yaml,
        expected_revision: revision,
    };
    let revision = stack.revision.unwrap();
    for draft in [
        request("invalid: [".into(), revision.clone()),
        request(
            original.replace("name: lab", "name: other"),
            revision.clone(),
        ),
        request(original.clone(), "outdated".into()),
    ] {
        assert!(
            f.service
                .start_with_draft(&stack.id, Action::Restart, Some(draft))
                .await
                .is_err()
        );
    }
    let permit = f.service.acquire_action().unwrap();
    assert!(
        f.service
            .start_with_draft(
                &stack.id,
                Action::Restart,
                Some(request(original.clone(), revision.clone()))
            )
            .await
            .is_err()
    );
    drop(permit);
    std::fs::write(f.dir.path().join("invalid"), "").unwrap();
    assert!(
        f.service
            .start_with_draft(
                &stack.id,
                Action::Restart,
                Some(request(original.clone(), revision))
            )
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    assert!(!f.dir.path().join("actions").exists());
}

#[tokio::test]
async fn apply_preserves_external_edits_made_during_validation() {
    let f = Fixture::new().await;
    let stack = f.service.stack(&id("lab")).await.unwrap();
    let path = PathBuf::from(stack.path.unwrap());
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(f.dir.path().join("validation-delay"), "0.3").unwrap();
    let service = f.service.clone();
    let draft = ApplyRequest {
        yaml: original.clone(),
        expected_revision: stack.revision.unwrap(),
    };
    let task = tokio::spawn(async move {
        service
            .start_with_draft(&stack.id, Action::Restart, Some(draft))
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !f.dir.path().join("validation-started").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let external = original + "\n# external edit\n";
    std::fs::write(&path, &external).unwrap();
    assert!(task.await.unwrap().is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), external);
    assert!(!f.dir.path().join("actions").exists());
}

#[tokio::test]
async fn applying_a_registered_but_undeployed_model_does_not_try_to_stop_missing_vms() {
    let f = Fixture::new().await;
    let stack = f.service.stack(&id("lab")).await.unwrap();
    let path = Path::new(stack.path.as_deref().unwrap());
    f.service.register(path).await.unwrap();
    std::fs::write(f.dir.path().join("state"), "absent").unwrap();
    f.service.observe().await;
    let stack = f.service.stack(&id("lab")).await.unwrap();
    assert_eq!(stack.manifest_status, ManifestStatus::NotApplied);
    f.service
        .start_with_draft(
            &stack.id,
            Action::Restart,
            Some(ApplyRequest {
                yaml: std::fs::read_to_string(path).unwrap(),
                expected_revision: stack.revision.unwrap(),
            }),
        )
        .await
        .unwrap();
    assert_eq!(f.finish().await.state, JobState::Succeeded);
    let actions = std::fs::read_to_string(f.dir.path().join("actions")).unwrap();
    assert_eq!(actions.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Vec<String>>(actions.trim()).unwrap()[1],
        "up"
    );
}

#[tokio::test]
async fn failed_restart_keeps_the_saved_model_and_does_not_run_up_after_failed_stop() {
    let f = Fixture::new().await;
    let stack = f.service.stack(&id("lab")).await.unwrap();
    let path = Path::new(stack.path.as_deref().unwrap());
    let mut config = document(path).unwrap().config;
    config.vms.get_mut("app").unwrap().cpus = Some(8);
    std::fs::write(f.dir.path().join("fail"), "stop").unwrap();
    f.service
        .start_with_draft(
            &stack.id,
            Action::Restart,
            Some(ApplyRequest {
                yaml: vmctl_vis_core::document_yaml(&config).unwrap(),
                expected_revision: stack.revision.unwrap(),
            }),
        )
        .await
        .unwrap();
    assert_eq!(f.finish().await.state, JobState::Failed);
    assert_eq!(document(path).unwrap().config, config);
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("actions"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[tokio::test]
async fn resource_down_preserves_disk_and_restart_targets_only_member_vm() {
    let f = Fixture::new().await;
    let route = format!("/api/stacks/{}/resources/actions", id("lab"));
    for name in ["other-stack-vm", "--force", "app; touch /tmp/never"] {
        let (status, _) = f
            .api(
                "POST",
                &route,
                serde_json::json!({"name":name,"action":"down"}),
                true,
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    assert!(!f.dir.path().join("actions").exists());
    let (status, _) = f
        .api(
            "POST",
            &route,
            serde_json::json!({"name":"app","action":"down"}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let job = f.finish().await;
    assert_eq!(job.resource.as_deref(), Some("app"));
    assert_eq!(job.state, JobState::Succeeded);
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("state")).unwrap(),
        "stopped"
    );
    let (status, _) = f
        .api(
            "POST",
            &route,
            serde_json::json!({"name":"app","action":"up"}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(f.finish().await.state, JobState::Succeeded);
    let (status, _) = f
        .api(
            "POST",
            &route,
            serde_json::json!({"name":"app","action":"restart"}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(f.finish().await.state, JobState::Succeeded);
    let actions: Vec<Vec<String>> = std::fs::read_to_string(f.dir.path().join("actions"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(
        actions,
        vec![
            vec!["stop", "fixture-app-id"],
            vec!["start", "fixture-app-id"],
            vec!["stop", "fixture-app-id"],
            vec!["start", "fixture-app-id"]
        ]
    );
}

#[tokio::test]
async fn terminal_requires_auth_and_membership_and_supports_pty_io_resize_and_close() {
    let f = Fixture::new().await;
    let route = format!("/api/stacks/{}/terminals", id("lab"));
    let body = serde_json::json!({"name":"app", "size":{"rows":24,"cols":80}});
    assert_eq!(
        f.api("POST", &route, body.clone(), false).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.api(
            "POST",
            &route,
            serde_json::json!({"name":"other", "size":{"rows":24,"cols":80}}),
            true
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, session) = f.api("POST", &route, body, true).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let terminal = format!("/api/terminals/{}", session["id"].as_str().unwrap());
    assert_eq!(
        f.api("GET", &terminal, serde_json::Value::Null, false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    async fn wait_text(f: &Fixture, route: &str, text: &str) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let (_, body) = f.api("GET", route, serde_json::Value::Null, true).await;
                let output: TerminalOutput = serde_json::from_value(body).unwrap();
                if String::from_utf8_lossy(&output.data).contains(text) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
    }
    wait_text(&f, &terminal, "Fixture shell ready").await;
    let input = format!("{terminal}/input");
    assert_eq!(
        f.api(
            "POST",
            &input,
            serde_json::json!({"data":b"hello\r".to_vec(),"size":null}),
            true
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_text(&f, &terminal, "fixture:hello").await;
    assert_eq!(
        f.api(
            "POST",
            &input,
            serde_json::json!({"data":b"size\r".to_vec(),"size":{"rows":7,"cols":55}}),
            true
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_text(&f, &terminal, "fixture:size=7x55").await;
    assert_eq!(
        f.api(
            "POST",
            &input,
            serde_json::json!({"data":[3],"size":null}),
            true
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_text(&f, &terminal, "^C").await;
    #[cfg(target_os = "linux")]
    let pid = std::fs::read_to_string(f.dir.path().join("shell-pid")).unwrap();
    assert_eq!(
        f.api(
            "POST",
            &format!("{terminal}/close"),
            serde_json::json!({}),
            true
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        f.api("GET", &terminal, serde_json::Value::Null, true)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    #[cfg(target_os = "linux")]
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "shell process survived disconnect"
    );
}

#[tokio::test]
async fn terminals_support_many_simultaneous_shells_with_independent_io_and_close() {
    let f = Fixture::new().await;
    let route = format!("/api/stacks/{}/terminals", id("lab"));
    let mut terminals = Vec::new();
    // Keep every shell open together: consecutive open/close cycles do not
    // detect a backend-wide count limit shared by multiple application windows.
    for _ in 0..12 {
        let (status, session) = f
            .api(
                "POST",
                &route,
                serde_json::json!({"name":"app", "size":{"rows":24,"cols":80}}),
                true,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{session}");
        let terminal = format!("/api/terminals/{}", session["id"].as_str().unwrap());
        assert!(!terminals.contains(&terminal));
        terminals.push(terminal);
    }
    for (index, terminal) in terminals.iter().enumerate() {
        // The child switches its PTY to raw mode before printing this banner.
        // Input sent before then can be flushed by that mode change.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let (_, body) = f.api("GET", terminal, serde_json::Value::Null, true).await;
                let output: TerminalOutput = serde_json::from_value(body).unwrap();
                if String::from_utf8_lossy(&output.data).contains("Fixture shell ready") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let marker = format!("shell-{index:02}");
        let (status, body) = f.api("POST", &format!("{terminal}/input"),
            serde_json::json!({"data":format!("{marker}\r").into_bytes(),"size":{"rows":10 + index,"cols":80}}), true).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let (status, body) = f.api("GET", terminal, serde_json::Value::Null, true).await;
                assert_eq!(status, StatusCode::OK);
                let output: TerminalOutput = serde_json::from_value(body).unwrap();
                assert!(output.running);
                let text = String::from_utf8_lossy(&output.data);
                if text.contains(&format!("fixture:{marker}")) {
                    assert_eq!(text.matches("fixture:shell-").count(), 1);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }
    for terminal in &terminals {
        let (status, _) = f
            .api(
                "POST",
                &format!("{terminal}/close"),
                serde_json::json!({}),
                true,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            f.api("GET", terminal, serde_json::Value::Null, true)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }
    assert!(!f.dir.path().join("actions").exists());
}

struct Fixture {
    dir: tempfile::TempDir,
    service: Arc<Service>,
}

#[cfg(target_os = "linux")]
async fn fixture_pid(f: &Fixture, file: &str) -> u32 {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(pid) = std::fs::read_to_string(f.dir.path().join(file))
                && let Ok(pid) = pid.parse()
            {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn closing_freezes_new_actions_waits_for_admitted_work_and_can_be_cancelled() {
    let f = Fixture::new().await;
    f.service.start(&id("lab"), Action::Restart).await.unwrap();
    assert!(f.service.prepare_close());
    assert!(f.service.start(&id("lab"), Action::Down).await.is_err());
    assert_eq!(f.finish().await.state, JobState::Succeeded);
    assert!(!f.service.prepare_close());
    assert!(f.service.start(&id("lab"), Action::Down).await.is_err());
    f.service.cancel_close();
    f.service.start(&id("lab"), Action::Stop).await.unwrap();
    assert_eq!(f.finish().await.state, JobState::Succeeded);
    f.service.shutdown().await.unwrap();
    f.service.cancel_close();
    assert!(f.service.start(&id("lab"), Action::Up).await.is_err());
}

#[cfg(target_os = "linux")]
async fn start_shutdown_fixture(f: &Fixture) -> (u32, u32) {
    let (status, _) = f
        .api(
            "POST",
            &format!("/api/stacks/{}/terminals", id("lab")),
            serde_json::json!({"name":"app", "size":{"rows":24,"cols":80}}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let shell = fixture_pid(f, "shell-pid").await;
    std::fs::write(f.dir.path().join("hang"), "").unwrap();
    std::fs::write(f.dir.path().join("ignore-term"), "").unwrap();
    f.service.start(&id("lab"), Action::Restart).await.unwrap();
    let action = fixture_pid(f, "action-pid").await;
    (shell, action)
}

#[cfg(target_os = "linux")]
fn assert_reaped(pids: (u32, u32)) {
    for pid in [pids.0, pids.1] {
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "child {pid} was not reaped"
        );
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn shutdown_reaps_stubborn_cli_and_shell_without_rolling_back_vm_changes() {
    let f = Fixture::new().await;
    let pids = start_shutdown_fixture(&f).await;
    f.service.shutdown().await.unwrap();
    assert_reaped(pids);
    let job = f.finish().await;
    assert_eq!(job.state, JobState::Interrupted);
    assert!(job.output.contains("completed VM changes remain"));
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("state")).unwrap(),
        "running"
    );
    let actions = std::fs::read_to_string(f.dir.path().join("actions")).unwrap();
    assert_eq!(
        actions.lines().count(),
        1,
        "Restart must not proceed to Up after cancellation"
    );
    assert_eq!(
        f.api("GET", "/api/snapshot", serde_json::Value::Null, true)
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[cfg(target_os = "linux")]
#[test]
fn dropping_embedded_owner_closes_listener_and_reaps_active_work_even_with_service_references() {
    let setup = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut f = setup.block_on(Fixture::new());
    let embedded = Embedded::start(f.service.config.clone()).unwrap();
    f.service = embedded.service();
    let address = embedded.url.strip_prefix("http://").unwrap().to_string();
    let pids = embedded.runtime.as_ref().unwrap().block_on(async {
        f.service.observe().await;
        start_shutdown_fixture(&f).await
    });
    drop(embedded);
    assert!(std::net::TcpStream::connect(address).is_err());
    assert_reaped(pids);
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("state")).unwrap(),
        "running"
    );
}
impl Fixture {
    async fn new() -> Self {
        Self::with_poll_interval(Duration::from_secs(2)).await
    }

    async fn with_poll_interval(poll_interval: Duration) -> Self {
        // vmctl records canonical host paths; macOS's temp root can be a symlink.
        let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let manifest = dir.path().join("space ; literal.yaml");
        std::fs::write(&manifest, "version: '0.6'\nname: lab\nnetworks:\n  lan: {}\ndevices:\n  chip:\n    image: fixture/chip:latest\nvolumes:\n  data:\n    size: 1GiB\nvms:\n  app:\n    image: fixture/app:latest\n").unwrap();
        // A real subprocess with the same CLI contract, but no VM side effects.
        let script = dir.path().join("vm");
        std::fs::write(&script, include_str!("../tests/fake_vm.py")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("manifest"), manifest.to_str().unwrap()).unwrap();
        std::fs::write(dir.path().join("state"), "running").unwrap();
        let service = Service::new(Config {
            vm_bin: script,
            token: "test-token".into(),
            poll_interval,
            action_timeout: Duration::from_secs(3),
            ..Default::default()
        })
        .unwrap();
        service.observe().await;
        let warnings = service.data.lock().await.snapshot.warnings.clone();
        assert!(
            warnings.is_empty(),
            "fixture observation failed: {warnings:?}"
        );
        Self { dir, service }
    }

    async fn api(
        &self,
        method: &str,
        path: &str,
        body: serde_json::Value,
        token: bool,
    ) -> (StatusCode, serde_json::Value) {
        let mut request = HttpRequest::builder()
            .header(header::HOST, "127.0.0.1:8787")
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if token {
            request = request.header("authorization", "Bearer test-token");
        }
        let response = self
            .service
            .router()
            .unwrap()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    async fn finish(&self) -> Job {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(job) = self.service.data.lock().await.jobs.get(&id("lab")).cloned()
                    && job.state.is_finished()
                {
                    return job;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn reads_and_operations_use_vmctl_defaults() {
    let f = Fixture::new().await;
    assert!(f.service.data.lock().await.snapshot.warnings.is_empty());
    assert_eq!(
        f.service.data.lock().await.snapshot.stacks[0].state,
        "running"
    );
    f.service.start(&id("lab"), Action::Restart).await.unwrap();
    assert_eq!(f.finish().await.state, JobState::Succeeded);
    let invocations = std::fs::read_to_string(f.dir.path().join("invocations")).unwrap();
    let invocations: Vec<Vec<String>> = invocations
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(invocations.len() >= 8);
    assert!(
        invocations
            .iter()
            .all(|args| !args.iter().any(|arg| arg == "--state-dir"))
    );
}

#[tokio::test]
async fn existing_cli_deployment_connects_without_mutation_and_tracks_external_changes() {
    let fixture = Fixture::new().await;
    let (_, snapshot) = fixture
        .api("GET", "/api/snapshot", serde_json::Value::Null, true)
        .await;
    let stack = &snapshot["stacks"][0];
    assert_eq!(stack["state"], "running");
    assert_eq!(stack["discovered"], true);
    assert_eq!(stack["resources"].as_array().unwrap().len(), 4);
    assert!(
        stack["resources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["declared"] == true)
    );
    assert!(!snapshot.to_string().contains("private-secret"));
    assert!(!fixture.dir.path().join("actions").exists());
    let manifest = fixture.dir.path().join("space ; literal.yaml");
    let name = fixture.service.register(&manifest).await.unwrap();
    assert_eq!(name, id("lab"));
    fixture.service.observe().await;
    assert_eq!(fixture.service.data.lock().await.snapshot.stacks.len(), 1);
    assert!(!fixture.dir.path().join("actions").exists());
    std::fs::write(fixture.dir.path().join("state"), "stopped").unwrap();
    fixture.service.observe().await;
    assert_eq!(
        fixture.service.data.lock().await.snapshot.stacks[0].state,
        "stopped"
    );
}

#[tokio::test]
async fn authenticated_api_rejects_unknown_actions_and_cross_origin_calls() {
    let f = Fixture::new().await;
    assert_eq!(
        f.api("GET", "/api/snapshot", serde_json::Value::Null, false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let route = format!("/api/stacks/{}/actions", id("lab"));
    assert_eq!(
        f.api(
            "POST",
            &route,
            serde_json::json!({"action":"destroy-everything"}),
            true
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        f.api("POST", &route, serde_json::json!({"action":"up"}), false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let response = f
        .service
        .router()
        .unwrap()
        .oneshot(
            HttpRequest::builder()
                .header(header::HOST, "127.0.0.1:8787")
                .method("OPTIONS")
                .uri("/api/stacks")
                .header("Origin", "https://untrusted.example")
                .header("Access-Control-Request-Method", "POST")
                .header(
                    "Access-Control-Request-Headers",
                    "authorization,content-type",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none()
    );
    assert!(!f.dir.path().join("actions").exists());
}

#[tokio::test]
async fn restart_serializes_streams_and_preserves_literal_path_arguments() {
    let f = Fixture::new().await;
    f.service.start(&id("lab"), Action::Restart).await.unwrap();
    assert!(f.service.start(&id("lab"), Action::Down).await.is_err());
    tokio::time::sleep(Duration::from_millis(100)).await;
    let output = f.service.data.lock().await.jobs[&id("lab")].output.clone();
    assert!(output.contains("begin stop"));
    let job = f.finish().await;
    assert_eq!(job.state, JobState::Succeeded);
    let actions = std::fs::read_to_string(f.dir.path().join("actions")).unwrap();
    let actions: Vec<Vec<String>> = actions
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(actions.len(), 2);
    assert_eq!(actions[0][1], "stop");
    assert_eq!(actions[1][1], "up");
    assert_eq!(
        actions[0][3],
        f.dir.path().join("space ; literal.yaml").to_str().unwrap()
    );
    assert!(!actions.iter().flatten().any(|s| s == "--volumes"));
}

#[tokio::test]
async fn failed_stop_aborts_restart_and_timeout_releases_lock() {
    let f = Fixture::new().await;
    std::fs::write(f.dir.path().join("fail"), "stop").unwrap();
    f.service.start(&id("lab"), Action::Restart).await.unwrap();
    let job = f.finish().await;
    assert_eq!(job.state, JobState::Failed);
    assert!(job.output.contains("fixture stop failed"));
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("actions"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    std::fs::remove_file(f.dir.path().join("fail")).unwrap();
    std::fs::write(f.dir.path().join("hang"), "").unwrap();
    f.service.start(&id("lab"), Action::Up).await.unwrap();
    assert!(f.finish().await.output.contains("exceeded"));
    assert_eq!(f.service.actions.available_permits(), 1);
}

#[tokio::test]
async fn missing_manifest_still_shows_owned_resources_and_supports_named_down() {
    let f = Fixture::new().await;
    let removed = f.dir.path().join("removed");
    std::fs::create_dir(&removed).unwrap();
    let source = removed.join("vm.yaml");
    std::fs::rename(f.dir.path().join("space ; literal.yaml"), &source).unwrap();
    std::fs::write(f.dir.path().join("manifest"), source.to_str().unwrap()).unwrap();
    f.service.observe().await;
    // Named Down must work even when the entire source directory is gone.
    std::fs::remove_dir_all(&removed).unwrap();
    f.service.observe().await;
    let stack = f.service.data.lock().await.snapshot.stacks[0].clone();
    assert!(stack.manifest_error.is_some());
    assert_eq!(stack.resources.len(), 4);
    assert!(f.service.start(&id("lab"), Action::Up).await.is_err());
    f.service.start(&id("lab"), Action::Down).await.unwrap();
    assert_eq!(f.finish().await.state, JobState::Succeeded);
    let line = std::fs::read_to_string(f.dir.path().join("actions")).unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<String>>(line.trim()).unwrap(),
        ["stack", "down", "lab", "--force"]
    );
}

#[tokio::test]
async fn identity_change_and_duplicate_names_are_rejected() {
    let f = Fixture::new().await;
    let other = f.dir.path().join("other.yaml");
    std::fs::write(&other, "version: '0.6'\nname: lab\n").unwrap();
    assert!(f.service.register(&other).await.is_err());
    std::fs::write(
        f.dir.path().join("space ; literal.yaml"),
        "version: '0.6'\nname: wrong\n",
    )
    .unwrap();
    assert!(f.service.start(&id("lab"), Action::Up).await.is_err());
    assert!(!f.dir.path().join("actions").exists());
}

#[tokio::test]
async fn large_network_captures_can_open_refresh_and_close_multiple_sessions() {
    let f = Fixture::new().await;
    let metadata = |count: usize| {
        serde_json::json!({
            "app": {"nics": (0..count).map(|i| serde_json::json!({
                "network_name": format!("lan-{i}")
            })).collect::<Vec<_>>()}
        })
    };
    std::fs::write(
        f.dir.path().join("capture-metadata.json"),
        metadata(129).to_string(),
    )
    .unwrap();
    let mut routes = Vec::new();
    for _ in 0..5 {
        let (status, capture) = f
            .api(
                "POST",
                &format!("/api/stacks/{}/network", id("lab")),
                serde_json::json!({}),
                true,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{capture}");
        let route = format!("/api/network/{}", capture["id"].as_str().unwrap());
        let (status, snapshot) = f.api("GET", &route, serde_json::Value::Null, true).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        assert_eq!(snapshot["links"].as_array().unwrap().len(), 130); // includes declared lan
        routes.push(route);
    }
    std::fs::write(
        f.dir.path().join("capture-metadata.json"),
        metadata(130).to_string(),
    )
    .unwrap();
    f.service.observe().await;
    for route in routes {
        let (status, snapshot) = f.api("GET", &route, serde_json::Value::Null, true).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        assert_eq!(snapshot["links"].as_array().unwrap().len(), 131);
        assert_eq!(
            f.api(
                "POST",
                &format!("{route}/close"),
                serde_json::json!({}),
                true
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            f.api("GET", &route, serde_json::Value::Null, true).await.0,
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn stack_capture_requires_auth_collects_all_links_and_closes_workers() {
    let mut f = Fixture::new().await;
    let capture = f.dir.path().join("tcpdump");
    std::fs::write(&capture, include_str!("../tests/fake_tcpdump.py")).unwrap();
    std::fs::set_permissions(&capture, std::fs::Permissions::from_mode(0o755)).unwrap();
    Arc::get_mut(&mut f.service).unwrap().config.capture_bin = Some(capture);
    std::fs::write(f.dir.path().join("worker-state"), "running").unwrap();
    let machine = |mac: &str| {
        serde_json::json!({
            "nics":[{"network_name":"lan","network_id":"n1","mac":mac},{"network_name":"fabric","network_id":"n2","mac":mac}],
            "runtime":{"nics":[{"network_id":"n1","namespace_pid":"backend"},{"network_id":"n2","namespace_pid":"backend"}]}
        })
    };
    std::fs::write(f.dir.path().join("capture-metadata.json"), serde_json::json!({"app":machine("02:00:00:00:00:01"),"worker":machine("02:00:00:00:00:02")}).to_string()).unwrap();
    let route = format!("/api/stacks/{}/network", id("lab"));
    assert_eq!(
        f.api("POST", &route, serde_json::json!({}), false).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.api(
            "POST",
            "/api/stacks/unknown/network",
            serde_json::json!({}),
            true
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, capture) = f.api("POST", &route, serde_json::json!({}), true).await;
    assert_eq!(status, StatusCode::OK, "{capture}");
    let route = format!("/api/network/{}", capture["id"].as_str().unwrap());
    assert_eq!(
        f.api("GET", &route, serde_json::Value::Null, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    let snapshot = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (_, body) = f.api("GET", &route, serde_json::Value::Null, true).await;
            let snapshot: NetworkSnapshot = serde_json::from_value(body).unwrap();
            if snapshot.links.len() == 2 && snapshot.links.iter().all(|l| l.packets >= 4) {
                break snapshot;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        snapshot
            .flows
            .iter()
            .any(|f| f.network == "fabric" && f.vni == Some(5001) && f.outer_source.is_some())
    );
    assert!(snapshot.flows.iter().any(|f| f.network == "lan"
        && f.vni.is_none()
        && f.source.vm.as_deref() == Some("app")
        && f.destination.vm.as_deref() == Some("worker")));
    assert!(
        !serde_json::to_string(&snapshot)
            .unwrap()
            .contains("private-secret")
    );
    assert!(!f.dir.path().join("actions").exists());
    let pids: Vec<u32> = ["br-lan", "br-fabric"]
        .iter()
        .map(|n| {
            std::fs::read_to_string(f.dir.path().join(format!("{n}.pid")))
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!(
        f.api(
            "POST",
            &format!("{route}/close"),
            serde_json::json!({}),
            true
        )
        .await
        .0,
        StatusCode::OK
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        while pids
            .iter()
            .any(|p| Path::new(&format!("/proc/{p}")).exists())
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        f.api("GET", &route, serde_json::Value::Null, true).await.0,
        StatusCode::NOT_FOUND
    );
}
