"""The `lorefile` program that rides in the package: on the PATH as `lorefile`, and as `python -m
lorefile`. It reads the arguments it was given (not Python's own), passes its exit code through, and
Ctrl+C stops `lorefile serve`."""

import json
import os
import shutil
import signal
import subprocess
import sys
import time
import urllib.request

import lorefile
import pytest
from conftest import REPO, SHOP, free_port, program


def test_python_m_lorefile_says_its_version():
    out = subprocess.run(program("--version"), capture_output=True, text=True, check=True)
    assert out.stdout.startswith(f"lorefile {lorefile.VERSION} (file format {lorefile.FORMAT}")


def test_the_lorefile_command_is_on_the_path_beside_this_python():
    scripts = os.path.dirname(sys.executable)
    exe = shutil.which("lorefile", path=scripts) or shutil.which("lorefile")
    assert exe, "pip put no `lorefile` command beside this Python"
    out = subprocess.run([exe, "--version"], capture_output=True, text=True, check=True)
    assert out.stdout.startswith(f"lorefile {lorefile.VERSION}")


def test_validate_and_exit_codes_pass_through():
    ok = subprocess.run(program("validate", "--no-examples", "--dir", str(REPO / "examples" / "supply-chain")), capture_output=True, text=True)
    assert ok.returncode == 0, ok.stderr
    bad = subprocess.run(program("no-such-command"), capture_output=True, text=True)
    assert bad.returncode == 2 and "no-such-command" in bad.stderr  # clap's usage error, as the program's
    gone = subprocess.run(program("validate", "--dir", str(REPO / "no-such-folder")), capture_output=True, text=True)
    assert gone.returncode != 0


def test_mcp_starts_over_stdio_and_answers():
    p = subprocess.Popen(program("mcp", "--dir", str(SHOP)), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        hello = {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "pytest", "version": "1"}}}
        p.stdin.write(json.dumps(hello) + "\n")
        p.stdin.flush()
        line = p.stdout.readline()
        answer = json.loads(line)
        assert answer["id"] == 1 and "serverInfo" in answer["result"], line
    finally:
        p.stdin.close()
        try:
            p.wait(20)
        except subprocess.TimeoutExpired:  # pragma: no cover
            p.kill()
            raise
    assert p.returncode == 0, p.stderr.read()


@pytest.mark.skipif(sys.platform == "win32", reason="Ctrl+C is a console event on Windows, not a signal a test can send")
def test_ctrl_c_stops_lorefile_serve(shop):
    port = free_port()
    p = subprocess.Popen(program("serve", "--dir", str(shop), "--port", str(port), "--no-examples", "--no-auth", "--no-history"), stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    try:
        deadline = time.time() + 60
        while True:
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{port}/", timeout=2).read()
                break
            except OSError:
                assert p.poll() is None, p.stderr.read()
                assert time.time() < deadline, "the page never answered"
                time.sleep(0.25)
        p.send_signal(signal.SIGINT)
        p.wait(15)
    finally:
        if p.poll() is None:
            p.kill()
            pytest.fail("Ctrl+C did not stop `lorefile serve`")
    assert p.returncode == -signal.SIGINT
