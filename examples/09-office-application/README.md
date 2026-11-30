<!--
SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
SPDX-License-Identifier: MIT
-->

# 09 — An office application

A browser-facing frontend calls an API backed by a persistent database.

Prerequisites: [course setup](../README.md#prepare-the-host-and-images).
Budget: **4 vCPUs, 2048 MiB guest RAM**, plus host overhead;
shared 8-GiB virtual root image with per-VM writable layers. Build VMs use 1 GiB.
This lesson additionally owns one sparse 1-GiB data volume.

```text
office 10.109.0.0/24: client .10 → frontend .20 → app .30
                                                │ backend NIC 10.109.1.1
backend 10.109.1.0/24:                         database .10 + data volume
```

## Learn

This combines the earlier concepts into a small functioning three-tier service.
The frontend forwards HTTP to the API; the API calls an HTTP storage service
backed by SQLite on the named volume. This intentionally small service exposes
the network hops without requiring a database administration course.

Every page request increments a persistent visit count. `/healthz` checks the
same dependencies without incrementing it. The guest first-boot hook waits for
the application path before marking readiness, so `depends_on` brings up the
database, API, frontend, and client in that order. Registered **health probes**
are explicit observations, not automatic restart policies.

The API VM also routes between office and backend for the diagnostic exercise.
The database accepts TCP 8080 only from the API's backend address. The API accepts
TCP 8080 only from the frontend. Loopback health requests and established replies
are allowed. ICMP remains available so a failed HTTP request can be distinguished
from a missing route. Only trusted disposable guests are modeled here.

## Run

From the repository root, after preparing the shared image:

```sh
examples/09-office-application/run.sh
just run examples/09-office-application/vm.yaml
```

`run.sh` explicitly builds the lesson image, performs Up, and verifies it. Guest configuration runs at first boot; vis Up can also build and start this manifest once the shared parent image exists.

## Observe

```sh
vm shell tutorial-09-client -- curl http://10.109.0.20:8080/
vm health tutorial-09-database tutorial-09-app tutorial-09-frontend
vm shell tutorial-09-client -- ping -c 2 10.109.1.10
vm shell tutorial-09-client -- curl --max-time 3 http://10.109.1.10:8080/
```

The frontend returns JSON containing `frontend`, `app`, and an increasing
`visits` count. Ping reaches the database, but the final direct HTTP command
must fail. Watch both network segments in vis and inspect the guest nftables
counters. `verify.sh` asserts successful requests and the expected denials.
Cached health in the UI updates after an explicit health check.

## Break and repair

Stop `tutorial-app` on the database. An explicit health check should fail,
and a frontend request should return HTTP 503. Restart the database service,
repeat the health check, and verify recovery. The VMs continue running during
the outage: running is not equivalent to healthy.

For a persistence exercise, record the visit count, run `down.sh` without
`--volumes`, then `run.sh`, and confirm the counter continues. The full check
also verifies a separate persisted marker across recreation.

## Verify and clean up

```sh
examples/09-office-application/verify.sh
examples/09-office-application/down.sh
```

Down deletes this lesson’s VMs and owned networks, and keeps cached images. It also keeps the data volume. Use `examples/09-office-application/down.sh --volumes` to delete that volume explicitly.

[Previous: 08](../08-persistent-data/README.md) · [Course index](../README.md) · [Continue: planned lessons 10–27](../ROADMAP.md)
