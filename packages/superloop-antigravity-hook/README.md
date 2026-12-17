# Antigravity hook adapter · `guide:superloopantigravityhook:adapter`

This private tier 3 executable accepts `stop` and `pre-tool-use` Antigravity lifecycle events. It decodes camelCase protojson, filters derived and headless sessions before state access, and uses the tier 1 `session-core` heartbeat graph. Its internal source edges point to tier 0 `superloop-machine-output` for version output and tier 1 `loop-home` for registry resolution alongside tier 1 `session-core`. The adapter owns only Antigravity transcript interpretation and response encoding; it does not register hooks in a user customization root.

`Stop` accepts a top-level `NO_TOOL_CALL` event. A silent allow is `{}` followed by LF. An intentional block is a status-zero `continue` decision with `Stop hook feedback:` in its reason. A visible allow is a status-zero `stop` decision. `PreToolUse` allows quietly except when an unprompted `schedule` call is refused by the shared core, in which case it returns a status-zero `deny` decision. Malformed input and failures allow without exposing the payload or any inherited credential.

The state root is the Antigravity child of the shared hook directory. Installation places the binary in `libexec/superloop/hooks` with the `harness-private` tag and places its build record in the ordinary build-record directory. The [heartbeat guide](docs/heartbeat.md) explains the scheduler handshake.

System-message headers are read from the first line of each sequential envelope block, with top-level sender metadata taking precedence. A body that reproduces a complete closing `</SYSTEM_MESSAGE>` and reopening `<SYSTEM_MESSAGE>` boundary cannot be distinguished from two coalesced blocks because the harness does not escape that boundary.
