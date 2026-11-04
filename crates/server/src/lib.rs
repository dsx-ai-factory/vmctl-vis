// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Local host service for the shared launcher UI.
mod apply;
mod browser_security;
mod error;
mod network;
mod observe;
mod prepare;
mod shutdown;
mod terminal;
mod watch;
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as ApiPath, Request, State},
    http::{HeaderValue, Method, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use error::{ApiError, ApiJson};
pub use shutdown::ShutdownSignals;
use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::{Mutex, Notify, Semaphore},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tower_http::{cors::CorsLayer, services::ServeDir};
use vmctl_viz_api::*;
use vmctl_viz_core::Document;

#[derive(Clone)]
pub struct Config {
    pub vm_bin: PathBuf,
    pub capture_bin: Option<PathBuf>,
    pub stacks: Vec<PathBuf>,
    /// An empty token disables API authentication.
    pub token: String,
    pub dist: Option<PathBuf>,
    pub origins: Vec<String>,
    pub poll_interval: Duration,
    pub read_timeout: Duration,
    pub action_timeout: Duration,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            vm_bin: "vm".into(),
            capture_bin: None,
            stacks: vec![],
            token: String::new(),
            dist: None,
            origins: vec![
                "http://127.0.0.1:8080".into(),
                "http://localhost:8080".into(),
            ],
            poll_interval: Duration::from_secs(2),
            read_timeout: Duration::from_secs(15),
            action_timeout: Duration::from_secs(1800),
        }
    }
}

struct Data {
    paths: BTreeMap<String, PathBuf>,
    snapshot: Snapshot,
    jobs: BTreeMap<String, Job>,
}
pub struct Service {
    config: Config,
    data: Mutex<Data>,
    // Serialize mutations even across stacks: networks and images can be shared.
    actions: Arc<Semaphore>,
    refresh: Notify,
    terminals: terminal::Sessions,
    captures: network::Captures,
    closing: std::sync::Mutex<bool>,
    stop: CancellationToken,
    tasks: TaskTracker,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn id(name: &str) -> String {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut hash);
    format!("{:016x}", hash.finish())
}
fn document(path: &Path) -> Result<Document> {
    Document::load(path).map_err(|e| ApiError::manifest(e).into())
}

impl Service {
    pub fn new(mut config: Config) -> Result<Arc<Self>> {
        for origin in &config.origins {
            browser_security::validate_origin(origin)?;
        }
        if config.vm_bin.components().count() > 1 {
            config.vm_bin =
                std::fs::canonicalize(&config.vm_bin).context("cannot resolve vm executable")?;
        }
        let service = Arc::new(Self {
            config,
            data: Mutex::new(Data {
                paths: BTreeMap::new(),
                snapshot: Snapshot::default(),
                jobs: BTreeMap::new(),
            }),
            actions: Arc::new(Semaphore::new(1)),
            refresh: Notify::new(),
            terminals: terminal::Sessions::default(),
            captures: network::Captures::default(),
            closing: std::sync::Mutex::new(false),
            stop: CancellationToken::new(),
            tasks: TaskTracker::new(),
        });
        Ok(service)
    }

    pub async fn initialize(self: &Arc<Self>) -> Result<()> {
        for path in &self.config.stacks {
            self.register(path).await?;
        }
        Ok(())
    }

    pub fn router(self: &Arc<Self>) -> Result<Router> {
        let origins = self
            .config
            .origins
            .iter()
            .map(|s| s.parse::<HeaderValue>())
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let api = Router::new()
            .route("/snapshot", get(snapshot))
            .route("/stacks", post(register))
            .route("/stacks/{id}/manifest", get(manifest))
            .route("/stacks/{id}/actions", post(action))
            .route(
                "/stacks/{id}/apply",
                post(apply).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
            )
            .route("/stacks/{id}/resources/actions", post(resource_action))
            .route("/stacks/{id}/terminals", post(terminal::create))
            .route("/stacks/{id}/network", post(network::create))
            .route("/network/{id}", get(network::read))
            .route("/network/{id}/close", post(network::close))
            .route("/terminals/{id}", get(terminal::read))
            .route("/terminals/{id}/input", post(terminal::input))
            .route("/terminals/{id}/close", post(terminal::close))
            .layer(middleware::from_fn_with_state(self.clone(), authenticate))
            .layer(DefaultBodyLimit::max(16 * 1024))
            .layer(
                CorsLayer::new()
                    .allow_origin(origins)
                    .allow_methods([Method::GET, Method::POST])
                    .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
            )
            .with_state(self.clone());
        let mut router = Router::new().nest("/api", api);
        if let Some(dist) = &self.config.dist {
            router = router.fallback_service(ServeDir::new(dist));
        }
        Ok(router.layer(middleware::from_fn_with_state(
            self.clone(),
            browser_security::guard,
        )))
    }

    pub async fn poll(self: Arc<Self>) {
        let mut watcher = watch::Manifests::new();
        while !self.stop.is_cancelled() {
            self.terminals.reap().await;
            self.captures.reap().await;
            self.observe().await;
            {
                let data = self.data.lock().await;
                watcher.sync(
                    data.paths.values().cloned().chain(
                        data.snapshot
                            .stacks
                            .iter()
                            .filter_map(|s| s.path.as_ref().map(PathBuf::from)),
                    ),
                );
            }
            tokio::select! {
                _ = self.stop.cancelled() => break,
                _ = tokio::time::sleep(self.config.poll_interval) => {},
                _ = self.refresh.notified() => {},
                _ = watcher.changed() => {},
            }
        }
    }

    async fn register(&self, path: &Path) -> Result<String> {
        let doc = document(path)?;
        let name = doc.name();
        ensure!(
            !name.is_empty() && !name.starts_with('-'),
            ApiError::invalid("invalid stack name")
        );
        let path = doc.source.context("manifest has no source")?;
        let mut data = self.data.lock().await;
        if let Some(existing) = data.paths.get(&name) {
            ensure!(
                existing == &path,
                ApiError::conflict(format!(
                    "stack {name} is already registered from {}; use a distinct stack name",
                    existing.display()
                ))
            );
        }
        if let Some(existing) = data
            .snapshot
            .stacks
            .iter()
            .find(|s| s.name == name && s.discovered)
            && let Some(source) = &existing.path
        {
            ensure!(
                Path::new(source) == path,
                ApiError::conflict(format!(
                    "existing deployment {name} uses {source}; register that manifest to manage it"
                ))
            );
        }
        data.paths.insert(name.clone(), path);
        drop(data);
        self.refresh.notify_one();
        Ok(id(&name))
    }

    async fn read(&self, args: &[&str]) -> Result<String> {
        self.command(args, None, None, self.config.read_timeout)
            .await
            .context(ApiError::unavailable("vmctl observation unavailable"))
    }

    async fn observe(&self) {
        let (catalog, machines, devices, volumes, networks) = tokio::join!(
            self.read(&["stack", "list"]),
            self.read(&["ps", "--format", "json"]),
            self.read(&["device", "list"]),
            self.read(&["volume", "ls", "--format", "json"]),
            self.read(&["network", "list"]),
        );
        let catalog = catalog.and_then(|s| observe::catalog(&s));
        let network_table = networks.as_ref().ok().cloned();
        let inv = observe::Inventory {
            machines: machines.and_then(|s| observe::json_list(&s, Some("machines"))),
            devices: devices.and_then(|s| observe::json_list(&s, None)),
            volumes: volumes.and_then(|s| observe::json_list(&s, None)),
            networks: networks.and_then(|s| observe::networks(&s)),
        };
        let mut warnings = Vec::new();
        for (source, error) in [
            ("Stack discovery", catalog.as_ref().err()),
            ("VMs", inv.machines.as_ref().err()),
            ("Devices", inv.devices.as_ref().err()),
            ("Volumes", inv.volumes.as_ref().err()),
            ("Networks", inv.networks.as_ref().err()),
        ] {
            if let Some(error) = error {
                warnings.push(format!("{source}: {error:#}"));
            }
        }
        let data = self.data.lock().await;
        let mut paths: BTreeMap<String, Option<PathBuf>> = data
            .paths
            .iter()
            .map(|(n, p)| (n.clone(), Some(p.clone())))
            .collect();
        // Retain discovered entries during outages rather than making them disappear.
        if catalog.is_err() {
            for s in &data.snapshot.stacks {
                paths
                    .entry(s.name.clone())
                    .or_insert_with(|| s.path.as_ref().map(PathBuf::from));
            }
        }
        drop(data);
        let mut deployments = BTreeMap::new();
        let discovery_available = catalog.is_ok();
        if let Ok(catalog) = catalog {
            for mut d in catalog {
                if let (Some(Some(registered)), Some(recorded)) = (paths.get(&d.name), &d.path)
                    && registered != Path::new(recorded)
                {
                    warnings.push(format!("{} was applied from {}. Observing that deployment; library manifest {} is a different file.", d.name, recorded, registered.display()));
                }
                paths.insert(d.name.clone(), d.path.as_ref().map(PathBuf::from));
                match self
                    .read(&["stack", "inspect", &d.name])
                    .await
                    .and_then(|s| observe::inspect_networks(&s))
                {
                    Ok(networks) => d.networks = networks,
                    Err(error) => warnings.push(format!("{} ownership: {error:#}", d.name)),
                }
                deployments.insert(d.name.clone(), d);
            }
        }
        let mut stacks = Vec::new();
        for (name, path) in paths {
            let loaded = path.as_ref().map(|p| {
                document(p).and_then(|doc| {
                    ensure!(
                        doc.name() == name,
                        "manifest now names {}; expected {name}",
                        doc.name()
                    );
                    Ok(doc)
                })
            });
            let manifest_error = match &loaded {
                Some(Err(e)) => Some(format!("{e:#}")),
                None => Some("No recorded manifest. Resources can still be inspected and taken down by name.".into()),
                _ => None,
            };
            let doc = loaded.as_ref().and_then(|d| d.as_ref().ok());
            let resources = observe::resources(&name, doc, deployments.get(&name), &inv);
            stacks.push(Stack {
                id: id(&name),
                name: name.clone(),
                path: path.map(|p| p.display().to_string()),
                discovered: deployments.contains_key(&name),
                manifest_error,
                revision: doc.map(|doc| vmctl_viz_core::comparison::revision(&doc.config)),
                manifest_status: deployments
                    .get(&name)
                    .map(|d| d.manifest_status)
                    .unwrap_or_else(|| {
                        if discovery_available {
                            ManifestStatus::NotApplied
                        } else {
                            ManifestStatus::Unknown
                        }
                    }),
                state: if warnings.is_empty() {
                    observe::stack_state(&resources)
                } else {
                    "unknown".into()
                },
                resources,
                job: None,
            });
        }
        if let (Ok(machines), Some(networks)) = (&inv.machines, &network_table) {
            self.captures
                .reconcile(self, &stacks, machines, networks)
                .await;
        }
        self.data.lock().await.snapshot = Snapshot {
            observed_at: now(),
            age_seconds: 0,
            stacks,
            warnings,
        };
    }

    async fn stack(&self, stack_id: &str) -> Result<Stack> {
        self.data
            .lock()
            .await
            .snapshot
            .stacks
            .iter()
            .find(|s| s.id == stack_id)
            .cloned()
            .ok_or_else(|| ApiError::not_found("stack not found; refresh the library").into())
    }

    async fn start(self: &Arc<Self>, stack_id: &str, action: Action) -> Result<Job> {
        self.start_with_draft(stack_id, action, None).await
    }

    async fn start_with_draft(
        self: &Arc<Self>,
        stack_id: &str,
        action: Action,
        draft: Option<ApplyRequest>,
    ) -> Result<Job> {
        let _admission = self.tasks.token();
        let permit = self.acquire_action()?;
        let stack = self.stack(stack_id).await?;
        let path = stack.path.as_ref().map(PathBuf::from);
        // Re-read identity at the operation boundary; external edits cannot
        // silently make a displayed stack operate on another deployment.
        if action != Action::Down {
            let doc = document(path.as_deref().context(ApiError::conflict(
                "this operation needs the original manifest",
            ))?)?;
            ensure!(
                doc.name() == stack.name,
                ApiError::conflict("manifest stack name has changed; refresh before operating")
            );
            // Keep a connected deployment in the library after it is taken down.
            self.register(path.as_deref().context("manifest path is unavailable")?)
                .await?;
        } else if let Some(path) = &path
            && document(path).is_ok_and(|d| d.name() == stack.name)
        {
            self.register(path).await?;
        }
        let revision = if let Some(draft) = draft {
            Some(self.save_draft(&stack, draft).await?)
        } else {
            None
        };
        let job = Job {
            action,
            resource: None,
            state: JobState::Running,
            started_at: now(),
            finished_at: None,
            output: String::new(),
        };
        self.data
            .lock()
            .await
            .jobs
            .insert(stack_id.into(), job.clone());
        let service = self.clone();
        let stack_id = stack_id.to_owned();
        self.tasks.spawn(async move {
            let _permit = permit;
            let result = service.perform(&stack, action, revision.as_deref()).await;
            if let Some(job) = service.data.lock().await.jobs.get_mut(&stack_id) {
                job.finished_at = Some(now());
                match result {
                    Ok(()) => job.state = JobState::Succeeded,
                    Err(error) => {
                        job.state = if service.stop.is_cancelled() {
                            JobState::Interrupted
                        } else {
                            JobState::Failed
                        };
                        append(&mut job.output, &format!("\n{error:#}\n"));
                    }
                }
            }
            service.refresh.notify_one();
        });
        Ok(job)
    }

    // Resolve an observed member to its immutable VM ID immediately before use.
    // Never forward an arbitrary name from the browser to a host command.
    async fn resolve_vm(&self, stack_id: &str, name: &str) -> Result<(String, String)> {
        let stack = self.stack(stack_id).await?;
        let machines = observe::json_list(
            &self.read(&["ps", "--format", "json"]).await?,
            Some("machines"),
        )
        .context(ApiError::unavailable("VM inventory unavailable"))?;
        let vm = machines
            .iter()
            .find(|v| v["stack"] == stack.name && v["name"] == name)
            .context(ApiError::not_found(
                "VM is not an existing member of this stack; use stack Up to provision it",
            ))?;
        let id = vm["id"]
            .as_str()
            .filter(|s| !s.is_empty() && !s.starts_with('-'))
            .context(ApiError::unavailable("VM inventory omitted a usable ID"))?;
        let state = vm["state"]
            .as_str()
            .context(ApiError::unavailable("VM inventory omitted state"))?;
        Ok((id.into(), state.into()))
    }

    async fn start_resource(
        self: &Arc<Self>,
        stack_id: &str,
        request: ResourceActionRequest,
    ) -> Result<Job> {
        let _admission = self.tasks.token();
        let permit = self.acquire_action()?;
        let (vm, state) = self.resolve_vm(stack_id, &request.name).await?;
        let resource = Resource {
            kind: ResourceKind::Vm,
            name: request.name.clone(),
            state,
            detail: String::new(),
            declared: true,
            observed: None,
        };
        ensure!(
            resource.supports(request.action),
            ApiError::conflict(format!(
                "operation is unavailable while VM is {}",
                resource.state
            ))
        );
        let job = Job {
            action: request.action,
            resource: Some(request.name),
            state: JobState::Running,
            started_at: now(),
            finished_at: None,
            output: String::new(),
        };
        self.data
            .lock()
            .await
            .jobs
            .insert(stack_id.into(), job.clone());
        let service = self.clone();
        let stack_id = stack_id.to_owned();
        self.tasks.spawn(async move {
            let _permit = permit;
            let steps: &[&str] = match request.action {
                Action::Up => &["start"],
                Action::Down | Action::Stop => &["stop"],
                Action::Restart if resource.state == "stopped" => &["start"],
                Action::Restart => &["stop", "start"],
            };
            let result: Result<()> = async {
                for step in steps {
                    service.log(&stack_id, &format!("$ vm {step} {vm}\n")).await;
                    service
                        .command(
                            &[step, &vm],
                            None,
                            Some(&stack_id),
                            service.config.action_timeout,
                        )
                        .await?;
                    service.refresh.notify_one();
                }
                Ok(())
            }
            .await;
            if let Some(job) = service.data.lock().await.jobs.get_mut(&stack_id) {
                job.finished_at = Some(now());
                match result {
                    Ok(()) => job.state = JobState::Succeeded,
                    Err(error) => {
                        job.state = if service.stop.is_cancelled() {
                            JobState::Interrupted
                        } else {
                            JobState::Failed
                        };
                        append(&mut job.output, &format!("\n{error:#}\n"));
                    }
                }
            }
            service.refresh.notify_one();
        });
        Ok(job)
    }

    async fn perform(&self, stack: &Stack, action: Action, revision: Option<&str>) -> Result<()> {
        let path = stack.path.as_deref();
        let cwd = path.and_then(|p| Path::new(p).parent());
        let check_model = || -> Result<()> {
            if let Some(revision) = revision {
                let doc = document(Path::new(path.context("operation requires a manifest")?))?;
                ensure!(
                    vmctl_viz_core::comparison::revision(&doc.config) == revision,
                    "Host file changed during apply; operation stopped. Inspect live state before retrying."
                );
            }
            Ok(())
        };
        let steps: &[&str] = match action {
            Action::Up => &["up"],
            Action::Stop => &["stop"],
            Action::Restart if stack.manifest_status == ManifestStatus::NotApplied => &["up"],
            Action::Restart => &["stop", "up"],
            Action::Down => &["down"],
        };
        for step in steps {
            check_model()?;
            if *step == "up" {
                self.prepare_images(stack).await?;
                check_model()?;
                self.log(&stack.id, "Starting the stack with its prepared images…\n")
                    .await;
            }
            let mut args = vec!["stack", *step];
            if *step == "down" {
                args.push(&stack.name);
            } else {
                args.extend(["-f", path.context("operation requires a manifest")?]);
            }
            if matches!(*step, "up" | "down") {
                args.push("--force");
            }
            self.action_command(&args, if *step == "down" { None } else { cwd }, &stack.id)
                .await?;
        }
        self.log(&stack.id, &format!("{} completed.\n", action.label()))
            .await;
        Ok(())
    }

    async fn action_command(&self, args: &[&str], cwd: Option<&Path>, job: &str) -> Result<String> {
        let mut display = vec!["vm".to_owned()];
        display.extend(args.iter().map(|arg| (*arg).to_owned()));
        let display: Vec<_> = display.iter().map(|arg| prepare::quote(arg)).collect();
        self.log(job, &format!("$ {}\n", display.join(" "))).await;
        self.command(args, cwd, Some(job), self.config.action_timeout)
            .await
    }

    async fn log(&self, stack_id: &str, text: &str) {
        if let Some(job) = self.data.lock().await.jobs.get_mut(stack_id) {
            append(&mut job.output, text);
        }
    }

    async fn drain(&self, mut pipe: impl AsyncRead + Unpin, job: Option<&str>) -> Result<String> {
        let mut bytes = Vec::new();
        let mut buf = [0; 4096];
        let mut overflow = false;
        loop {
            let n = pipe.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            if let Some(job) = job {
                self.log(job, &String::from_utf8_lossy(&buf[..n])).await;
            }
            if bytes.len() + n <= 8 * 1024 * 1024 {
                bytes.extend_from_slice(&buf[..n]);
            } else {
                overflow = true;
            }
        }
        ensure!(
            !overflow || job.is_some(),
            "vmctl observation exceeded 8 MiB"
        );
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn command(
        &self,
        args: &[&str],
        cwd: Option<&Path>,
        job: Option<&str>,
        deadline: Duration,
    ) -> Result<String> {
        // Register before checking cancellation so shutdown cannot miss an
        // admitted command. Waiting for desktop close still permits reads and
        // the remaining steps of the already-admitted operation.
        let _tracked = self.tasks.token();
        ensure!(
            !self.stop.is_cancelled(),
            ApiError::unavailable(shutdown::INTERRUPTED)
        );
        let mut command = Command::new(&self.config.vm_bin);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn().with_context(|| {
            ApiError::unavailable(format!("cannot run {}", self.config.vm_bin.display()))
        })?;
        let stdout = child.stdout.take().context("stdout unavailable")?;
        let stderr = child.stderr.take().context("stderr unavailable")?;
        let result = tokio::select! {
            biased;
            _ = self.stop.cancelled() => None,
            result = tokio::time::timeout(deadline, async {
                tokio::try_join!(self.drain(stdout, job), self.drain(stderr, job), async {
                    Ok::<_, anyhow::Error>(child.wait().await?)
                })
            }) => Some(result),
        };
        match result {
            Some(Ok(Ok((stdout, stderr, status)))) => {
                if !status.success() {
                    return Err(prepare::CommandFailure {
                        command: args.join(" "),
                        status,
                        stderr,
                    }
                    .into());
                }
                Ok(stdout)
            }
            Some(Ok(Err(error))) => {
                shutdown::stop_child(&mut child).await?;
                Err(error)
            }
            Some(Err(_)) => {
                shutdown::stop_child(&mut child).await?;
                bail!(ApiError::unavailable(format!(
                    "vm {} exceeded {} seconds; inspect live state before retrying (changes are not rolled back)",
                    args.join(" "),
                    deadline.as_secs()
                )))
            }
            None => {
                shutdown::stop_child(&mut child).await?;
                bail!(ApiError::unavailable(shutdown::INTERRUPTED))
            }
        }
    }
}

fn append(output: &mut String, text: &str) {
    output.push_str(text);
    if output.len() > 64 * 1024 {
        let mut start = output.len() - 64 * 1024;
        while !output.is_char_boundary(start) {
            start += 1;
        }
        output.drain(..start);
    }
}

type ApiResult<T> = std::result::Result<Json<T>, ApiError>;
async fn authenticate(
    State(service): State<Arc<Service>>,
    request: Request,
    next: Next,
) -> Response {
    let _request = service.tasks.token();
    if !service.config.token.is_empty() {
        let expected = format!("Bearer {}", service.config.token);
        if request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            != Some(expected.as_str())
        {
            return ApiError::new(ErrorCode::Unauthorized, "Enter a valid connection token.")
                .into_response();
        }
    }
    if service.stop.is_cancelled() {
        return ApiError::unavailable("Backend is shutting down.").into_response();
    }
    next.run(request).await
}
async fn snapshot(State(service): State<Arc<Service>>) -> Json<Snapshot> {
    let data = service.data.lock().await;
    let mut snapshot = data.snapshot.clone();
    snapshot.age_seconds = now().saturating_sub(snapshot.observed_at);
    for stack in &mut snapshot.stacks {
        stack.job = data.jobs.get(&stack.id).cloned();
    }
    Json(snapshot)
}
async fn register(
    State(service): State<Arc<Service>>,
    ApiJson(request): ApiJson<RegisterRequest>,
) -> ApiResult<RegisterResponse> {
    let id = service.register(Path::new(&request.path)).await?;
    Ok(Json(RegisterResponse { id }))
}
async fn manifest(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Manifest> {
    let stack = service.stack(&id).await?;
    let path = stack
        .path
        .context(ApiError::not_found("stack has no recorded manifest"))?;
    document(Path::new(&path))?;
    Ok(Json(Manifest {
        yaml: String::from_utf8(
            vmctl_viz_core::document::read_manifest(Path::new(&path))
                .map_err(ApiError::manifest)?,
        )
        .map_err(ApiError::invalid)?,
        path,
    }))
}
async fn action(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
    ApiJson(request): ApiJson<ActionRequest>,
) -> ApiResult<Job> {
    Ok(Json(service.start(&id, request.action).await?))
}

async fn apply(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
    ApiJson(request): ApiJson<ApplyRequest>,
) -> ApiResult<Job> {
    Ok(Json(
        service
            .start_with_draft(&id, Action::Restart, Some(request))
            .await?,
    ))
}

async fn resource_action(
    State(service): State<Arc<Service>>,
    ApiPath(id): ApiPath<String>,
    ApiJson(request): ApiJson<ResourceActionRequest>,
) -> ApiResult<Job> {
    Ok(Json(service.start_resource(&id, request).await?))
}

/// Embedded desktop service: dropping this owner shuts down the HTTP server and polling.
pub struct Embedded {
    pub url: String,
    pub token: String,
    runtime: Option<tokio::runtime::Runtime>,
    service: Arc<Service>,
    task: Option<tokio::task::JoinHandle<Result<()>>>,
}
impl Embedded {
    pub fn start(config: Config) -> Result<Self> {
        let token = config.token.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (url, service, task) = runtime.block_on(async {
            let service = Service::new(config)?;
            service.initialize().await?;
            let listener =
                tokio::net::TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
                    .await?;
            let url = format!("http://{}", listener.local_addr()?);
            // Validate before returning a connection to the UI.
            let _ = service.router()?;
            let task = tokio::spawn(service.clone().serve(listener));
            Ok::<_, anyhow::Error>((url, service, task))
        })?;
        Ok(Self {
            url,
            token,
            runtime: Some(runtime),
            service,
            task: Some(task),
        })
    }
    pub fn service(&self) -> Arc<Service> {
        self.service.clone()
    }
}
impl Drop for Embedded {
    fn drop(&mut self) {
        self.service.request_shutdown();
        if let Some(runtime) = self.runtime.take() {
            if let Some(task) = self.task.take() {
                match runtime.block_on(task) {
                    Ok(Ok(())) => {}
                    result => eprintln!("embedded backend shutdown: {result:?}"),
                }
            }
            runtime.shutdown_timeout(Duration::from_secs(1));
        }
    }
}

// These service fixtures execute Unix shell/Python helpers and exercise PTYs.
#[cfg(all(test, unix))]
mod tests;

/// Internal subprocess entry point, shared by the desktop and standalone backend.
pub fn capture_worker() -> Option<Result<()>> {
    network::worker::maybe_run()
}
