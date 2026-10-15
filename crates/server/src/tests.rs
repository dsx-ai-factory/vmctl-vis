use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request as HttpRequest,
};
use std::os::unix::fs::PermissionsExt;
use tower::ServiceExt;

#[tokio::test]
async fn resource_down_preserves_disk_and_restart_targets_only_member_vm() {
    let f = Fixture::with_state_dir(true).await;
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
        assert_eq!(status, StatusCode::BAD_REQUEST);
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
    assert_eq!(job.state, "succeeded");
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
    assert_eq!(f.finish().await.state, "succeeded");
    let (status, _) = f
        .api(
            "POST",
            &route,
            serde_json::json!({"name":"app","action":"restart"}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(f.finish().await.state, "succeeded");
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
    let f = Fixture::with_state_dir(true).await;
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
        StatusCode::BAD_REQUEST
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
        StatusCode::BAD_REQUEST
    );
    #[cfg(target_os = "linux")]
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "shell process survived disconnect"
    );
}

struct Fixture {
    dir: tempfile::TempDir,
    service: Arc<Service>,
}
impl Fixture {
    async fn new() -> Self {
        Self::with_state_dir(false).await
    }
    async fn with_state_dir(explicit: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("space ; literal.yaml");
        std::fs::write(&manifest, "version: '0.6'\nname: lab\nnetworks:\n  lan: {}\ndevices:\n  chip:\n    image: fixture/chip:latest\nvolumes:\n  data:\n    size: 1GiB\nvms:\n  app:\n    image: fixture/app:latest\n").unwrap();
        // A real subprocess with the same CLI contract, but no VM side effects.
        let script = dir.path().join("vm");
        std::fs::write(&script, include_str!("../tests/fake_vm.py")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("manifest"), manifest.to_str().unwrap()).unwrap();
        std::fs::write(dir.path().join("state"), "running").unwrap();
        let vm_state_dir = explicit.then(|| dir.path().join("selected catalog"));
        if let Some(path) = &vm_state_dir {
            std::fs::create_dir(path).unwrap();
            std::fs::write(
                dir.path().join("expected-state-dir"),
                path.to_str().unwrap(),
            )
            .unwrap();
        }
        let service = Service::new(Config {
            vm_bin: script,
            vm_state_dir,
            registry: Some(dir.path().join("registry.json")),
            token: "test-token".into(),
            action_timeout: Duration::from_secs(3),
            ..Default::default()
        })
        .unwrap();
        service.observe().await;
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
                    && job.state != "running"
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
async fn selected_state_directory_is_used_for_reads_and_operations() {
    let f = Fixture::with_state_dir(true).await;
    assert!(f.service.data.lock().await.snapshot.warnings.is_empty());
    assert_eq!(
        f.service.data.lock().await.snapshot.stacks[0].state,
        "running"
    );
    f.service.start(&id("lab"), Action::Restart).await.unwrap();
    assert_eq!(f.finish().await.state, "succeeded");
    let invocations = std::fs::read_to_string(f.dir.path().join("invocations")).unwrap();
    let expected = f.dir.path().join("selected catalog");
    let invocations: Vec<Vec<String>> = invocations
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(invocations.len() >= 8);
    assert!(
        invocations
            .iter()
            .all(|args| args[0] == "--state-dir" && args[1] == expected.to_str().unwrap())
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
    assert!(fixture.dir.path().join("registry.json").exists());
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
        StatusCode::UNPROCESSABLE_ENTITY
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
    assert_eq!(job.state, "succeeded");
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
    assert_eq!(job.state, "failed");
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
    assert_eq!(f.finish().await.state, "succeeded");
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
