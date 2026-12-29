# Windows portable Skydive MCP

Build the fork from the repository root with the Windows Rust toolchain.
The hardware encoder adapter requires a C++17 compiler and Windows Media Foundation headers.
GNU builds also need MinGW-w64 with static C++ and winpthread archives. The ordinary build retains
the upstream CLI. The portable build accepts only `opendyv.exe mcp`.

```powershell
cargo build --locked -p opendyv-app --features portable-mcp --profile dist
python packaging/windows/test_portable.py target/dist/opendyv.exe
```

Place the executable in a user-owned directory. Register it with Codex
using the absolute path to the copy you intend to keep.

```powershell
codex mcp add skydive -- "$HOME\opendyv\opendyv.exe" mcp
```

Restart Codex and look for `skydive_task`. A tool call shares the desktop with
Skydive and can operate the mouse and keyboard. It negotiates an audio track
for service compatibility but opens neither the microphone nor the speakers.
Set `timeout_secs` on calls that need a deadline. Cancelling a task stops the
session. A timeout or disconnection does not confirm the task succeeded.

### Related tasks

For a multi-call workflow give each related call the same optional `session_key`.
Use an opaque identifier of 1–64 ASCII letters, digits, underscores or hyphens,
unique to that workflow. Calls without a key are independent. The key is local,
does not go in the prompt and is never saved to disk.

```json
{"session_key":"review_42","prompt":"Read the total on this invoice.","timeout_secs":30}
```

The server can hold one WebRTC session for 15 seconds after a clean result.
This retains remote context and may consume allowance while connected.
No audio devices, screen capturer or input executor stay active between calls.
The next call still checks sign-in, destination, display and privacy settings.
A changed key or scope, timeout, denial, late command or broken connection
prevents reuse. The optional `session_reused` result indicates whether the
call obtained the previous transport. Always give enough information to
proceed after a cold start. Commands received before the matching input
acknowledgement on a resumed session stop that session without replay.

### Performance

Reasoning stays at Medium. Local dev and dist builds optimize the screen
processing crate at level 3. The capture loop samples the masked picture
and targets 8 FPS during change, 4 FPS after half a second of quiet and
2 FPS after two seconds. Completed actions can wake the capture worker early.
Actual throughput depends on local processing and transport capacity.

The Windows build tries a hardware H.264 Media Foundation transform on the
capture thread. Frames must match the input timestamp and fit the negotiated
Annex B Constrained Baseline stream. On activation failure, delayed output
or incompatible keyframes, the session uses OpenH264. No external codec
installation or FFmpeg process is needed.

The server selects a short execution hint from the prompt. Ordinary forms
favor grouped reversible edits, observation tasks avoid input, interactive
tasks use short sequences, and consequential actions call for extra review.
Hints are suggestions to the model. The service decides batch sizes. The hint
is omitted if it would exceed the encoded event limit. Keep using privacy
restrictions and confirmation gates for enforcement.

Some sessions return a text annotation without sending `task.finish`.
After a successful text annotation, five quiet seconds return the reply
in `ink_text` with outcome `idle`. Status messages and trailing ink extend
this period. Wait and sleep events do not extend it. A new desktop action
disarms this timer until another text reply arrives. Check the reply before
treating an idle result as completion.

MCP uses standard input and output. During a desktop task, WebRTC binds
temporary UDP ports for ICE and media. The portable build disables WebRTC
mDNS discovery to avoid joining the LAN multicast group and listening on
UDP 5353. It cannot resolve peer candidates advertised only as local
`.local` names. The server does not change Windows Firewall settings.

The server reads the current ChatGPT login from `$CODEX_HOME/auth.json`
(default `~/.codex/auth.json`) on each task. Renew expired sessions through
Codex. There is no refresh helper, login copy, self-update or background
release check. Backend and signaling URL overrides are refused.

The server uses `temp/` and looks for privacy preferences under `config/`
beside the executable. No configuration file is needed. Its path settings
apply to this process only. This is application-level path selection, not
an operating system sandbox. Windows, Codex and programs operated on the
desktop maintain their own files.

To remove the integration, run `codex mcp remove skydive`, exit the
connected sessions and remove the portable directory.
