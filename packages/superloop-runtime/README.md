# Runtime environments · `guide:runtime:runtime-environments`

`superloop-runtime` is the tier 2 runtime release group. Its root `--version` emits the installed-name JSON version record. An agent version query follows a command, such as `superloop-runtime exec -- --version`; agent arguments, streams and exit status pass through without becoming runtime output.

## Commands and settings · `sec:runtime:commands-and-settings`

|Command|Effect|Settings|
|-------|------|--------|
|`create`|Create and prepare the named runtime container; adopt a matching container and raise a lower task limit without restarting a running lane.|`HOME`, optional `SUPERLOOP_RUNTIME_IMAGE`, `SUPERLOOP_RUNTIME_ENGINE_ARGV`, `SUPERLOOP_RUNTIME_PIDS_LIMIT`.|
|`status`|Read the running container's task count, effective limit and refusal count without changing it.|Engine selector.|
|`exec`|Start a stopped runtime container and execute the selected agent with the caller's cwd, uid, gid and streams.|`CODEX_REAL_BIN`, `HOME`, `CODEX_HOME`, `TMPDIR`, terminal dimensions and engine selector.|
|`run-host`|Escape a toolbox through the host portal when reachable, otherwise execute the selected agent in place.|Agent selector, home, cwd, agent environment and portal selector.|
|`run-toolbox`|Launch Claude through the selected toolbox on the host, directly from a host caller or through the portal from a container, forwarding its home and temporary root explicitly.|Required `CLAUDE_TOOLBOX` and `CLAUDE_CONFIG_DIR`, optional `TMPDIR` and portal selector for container callers.|

`CODEX_REAL_BIN` defaults beneath the current home to the installed standalone Codex program. `SUPERLOOP_RUNTIME_ENGINE_ARGV` is a JSON executable argument array; an empty or malformed array refuses. Without it, the engine is `podman` on the host and the host portal's `podman` inside a container. `SUPERLOOP_RUNTIME_PORTAL` selects the portal executable, default `flatpak-spawn`. `SUPERLOOP_RUNTIME_CONTAINER_MARKER` selects the container marker path, default `/run/.containerenv`. By default, only a Podman or Toolbox container exposing `/run/.containerenv` counts as a container; a Flatpak application sandbox without that marker takes the host branch. These selectors let the fixture exercise both execution environments without using a real engine. The default image is `registry.fedoraproject.org/fedora-toolbox:44`; a configured image is part of the container identity.

The container is named `superloop-runtime`. Creation binds its image, calling uid and gid, home and preparation payload into an identity label. A different existing configuration refuses before mutation. A matching ready container repeats without changing preparation; it may raise a lower task limit, starting a stopped container first. An interrupted matching preparation can finish before the readiness record is published. The private temporary mount, shared host PID namespace and caller watchdog preserve the agent's sandbox and ensure a killed runtime client does not leave its agent running. Embedded shell payloads execute inside the container and version with this package.

## Staged deployment and migration · `sec:runtime:staged-deployment-and-migration`

Build and test the workspace, then review two native staging installs. The binary installs into `bindir` with its build record in the data directory, and the user unit installs into `share/systemd/user`. No staging step starts a container or a unit.

|Retired installed form|Successor|
|----------------------|---------|
|`codex-rt ARG…`, its `codex ARG…` copy|`superloop-runtime exec -- ARG…`|
|`codex-host ARG…`|`superloop-runtime run-host -- ARG…`|
|`claude-in-loops ARG…`|`superloop-runtime run-toolbox -- ARG…`|
|`codex-rt-create` with no arguments|`superloop-runtime create`|
|`codex-rt-create --version`|`superloop-runtime --version`|
|``codex-rt.service`` and container `codex-rt`|``superloop-runtime.service`` and container `superloop-runtime`|

The three argument adapters had no dispatcher: their `--version` queried the agent. Those queries retain that meaning after the execution verb. The retired destination inventory includes `bin/codex-rt`, `bin/codex`, `bin/codex-host`, `bin/claude-in-loops`, `bin/codex-rt-create`, their `.provenance` siblings, and the old unit in the user unit directory. The retirement command consumes the old and new staged inventories, explicitly selects these destinations, and records verified recovery copies; a second invocation changes nothing.

For `exec` and `run-toolbox`, the runtime adopts a carried lane-driver niceness when supplied, or establishes the covered host chain for a standalone entry, then checks any inherited marker against its actual niceness and passes both to the entered shell. That shell requests the absolute niceness before starting the agent, since an exec into an existing container may start from its monitor rather than the engine client. `run-toolbox` starts `toolbox run` directly on the host or sends it through the portal from a container; both branches forward `CLAUDE_CONFIG_DIR`, `TMPDIR`, the checked marker and the absolute target to the same priority shell. An unavailable adjustment is reported and the agent continues; a later covered entry checks any marker against its actual niceness. For `run-host`, the runtime selects that same priority, sends its target and checked marker through the portal, and starts the host agent through the priority shell before exec; a direct host start inherits the runtime's resulting niceness.

`create` requests a shared-container task limit of 8,192 by default. `SUPERLOOP_RUNTIME_PIDS_LIMIT` selects another value of at least 128; a lower value would refuse every launch. An existing container is raised without restart when its configured limit is lower, and a higher or unlimited setting is retained. The limit is outside the preparation identity. `RUNTIME-READY` names the limit read from the container, or `unknown` when the diagnostic is unavailable. `status` reads the current task count, limit and cumulative kernel refusal count without starting a stopped container; a failed read gives an action to take. Before `exec` replaces itself with the engine, it makes one engine request to read those three cgroup values. Fewer than 128 free task slots refuse with the count, limit and a repair action; an unreadable count permits launch unless the engine reports that the probe could not start a process. That report may reflect a limit in the container or on the host. Several lanes can start together, so a launch that passes this check can still meet the limit later. The probe cost is one container-engine exec and three short cgroup file reads per `exec` launch.

The orchestrator drains every loop's lanes before the live switch. Record the old container and user unit states, the configured backend arrays, program hashes and recovery places. Install the new runtime, create its named container and switch the user unit to `superloop-runtime.service`. Set the owner's `$HOME/.config/loops/host-workers.toml` `backend_argv.codex` to the installed binary and `exec` or `run-host` as reviewed, and `backend_argv.claude` to the installed binary and `run-toolbox`; each loop's workers settings retains image backend vectors. Retire the five old wrapper destinations and their provenance siblings, the old user unit and container after the configured callers move; no alias or old name is read by the runtime.

Prove each command, an agent version query through all three execution commands, one lane step for each configured backend, and unchanged second creation and install. Restore only the recorded enabled and active unit states. Report old and new container and unit states, the absence of in-flight lanes, configured argv changes, digests and retirement recovery places. The runtime's repository tests use a fake engine and portal; actual container and per-loop deployment proofs belong to the orchestrator.
