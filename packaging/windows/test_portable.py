"""Offline checks for the portable binary. Never uses the real login or desktop."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def exercise(exe, root):
    home = root / "codex"
    home.mkdir()
    env = {k: v for k, v in os.environ.items() if not k.startswith(("OPENDYV_", "MYDIVE_"))}
    env.update(CODEX_HOME=str(home), CODEX_CLI_PATH=str(root / "missing.exe"),
               OPENDYV_CONFIG_DIR=str(root / "outside"), OPENDYV_NO_UPDATE_CHECK="0")
    if os.name == "nt":
        env["PATH"] = str(Path(os.environ["SYSTEMROOT"]) / "System32")
    assert subprocess.run([exe, "update"], env=env, capture_output=True, timeout=10).returncode != 0
    with subprocess.Popen([exe, "mcp"], cwd=root, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                          encoding="utf-8") as proc:
        def send(method, params, ident=None):
            message = dict(jsonrpc="2.0", method=method, params=params)
            if ident is not None:
                message["id"] = ident
            print(json.dumps(message), file=proc.stdin, flush=True)
            if ident is not None:
                reply = json.loads(proc.stdout.readline())
                assert reply["id"] == ident, reply
                return reply

        try:
            send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}}, 1)
            send("notifications/initialized", {})
            tools = send("tools/list", {}, 2)["result"]["tools"]
            assert [t["name"] for t in tools] == ["skydive_task"]
            assert "session_key" in tools[0]["inputSchema"]["properties"]
            for i, key in enumerate(["", "unsafe/path", "x"*65, 0], 20):
                bad = {"name": "skydive_task", "arguments": {"prompt":"offline", "session_key":key}}
                assert send("tools/call", bad, i)["error"]["code"] == -32602
            for i, name in enumerate(["opendyv_update", "opendyv_update_check",
                                      "opendyv_update_dismiss", "opendyv_doctor"], 3):
                assert send("tools/call", {"name": name}, i)["error"]["code"] == -32602
            task = {"name": "skydive_task", "arguments": {"prompt": "offline test"}}
            cold = {"name": "skydive_task", "arguments": {"prompt":"offline", "session_key":"test_001"}}
            unavailable = send("tools/call", cold, 30)["result"]
            assert unavailable["isError"] and unavailable["structuredContent"]["session_reused"] is False
            auth = home / "auth.json"
            for i, value in enumerate([None, "invalid", '{"auth_mode":"apikey"}',
                                       '{"tokens":{"access_token":"e30.eyJleHAiOjF9.eA"}}'], 10):
                if value is not None:
                    auth.write_text(value, encoding="utf-8")
                result = send("tools/call", task, i)["result"]
                assert result["isError"] and "Codex" in result["structuredContent"]["error"], result
                if value is None:
                    assert not auth.exists()
                else:
                    assert auth.read_text(encoding="utf-8") == value
            proc.stdin.close()
            assert proc.wait(timeout=10) == 0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
    assert {p.relative_to(root).as_posix() for p in root.rglob("*")} == {
        "codex", "codex/auth.json", "bin", "bin/opendyv.exe", "bin/temp"}


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--child":
        base = Path(sys.argv[2])
        exercise(base / "bin" / "opendyv.exe", base)
    else:
        binary = Path(sys.argv[1]).resolve(strict=True)
        with tempfile.TemporaryDirectory(dir=binary.parent) as work:
            destination = Path(work) / "bin"
            destination.mkdir()
            shutil.copyfile(binary, destination / "opendyv.exe")
            subprocess.run([sys.executable, __file__, "--child", work], check=True, timeout=45)
        print("Portable MCP offline checks passed")
