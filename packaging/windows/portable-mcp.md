# Windows portable Skydive MCP

Build the fork from the repository root with the Windows Rust toolchain.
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

The portable build keeps Medium reasoning and a 4 FPS capture target. Local
dev and dist builds both optimize the screen processing crate at level 3.
For each task the server appends a short hint to group independent reversible
actions, enter whole strings, check new screens and verify values before
submission. The hint is omitted if it would exceed the encoded event size
limit. The caller's prompt, privacy restrictions and confirmation gates
remain in effect. The service determines how many commands arrive per batch.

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
