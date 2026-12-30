"""Run with python tests/shutdown.py <pogdb binary>. Uses an isolated workspace."""
import ctypes
import json
import multiprocessing
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request


def ctrl_c(proc):
    if os.name != "nt":
        proc.send_signal(signal.SIGINT)
        return
    # Isolate console changes from the runner and all subsequent launches.
    sender = multiprocessing.Process(target=send_windows_ctrl_c, args=(proc.pid,))
    sender.start()
    sender.join(5)
    if sender.exitcode != 0:
        if sender.is_alive():
            sender.kill()
            sender.join()
        raise RuntimeError("Failed to send Ctrl+C to the test console")


def send_windows_ctrl_c(pid):
    # Windows broadcasts Ctrl+C to a console. Only join our private child console.
    kernel = ctypes.windll.kernel32
    kernel.FreeConsole()
    if not kernel.AttachConsole(pid):
        raise ctypes.WinError()
    try:
        ids = (ctypes.c_ulong * 3)()
        if kernel.GetConsoleProcessList(ids, 3) != 2 or set(ids[:2]) != {os.getpid(), pid}:
            raise RuntimeError("Unexpected console members, refusing to send Ctrl+C")
        if not kernel.SetConsoleCtrlHandler(None, True) or not kernel.GenerateConsoleCtrlEvent(0, 0):
            raise ctypes.WinError()
    finally:
        kernel.FreeConsole()


def run(home, exe):
    host = "127.0.0.1"
    with socket.socket() as pg, socket.socket() as ui:
        pg.bind((host, 0))
        ui.bind((host, 0))
        port = ui.getsockname()[1]
        (home / "config.toml").write_text(
            f"[server]\npg_port = {pg.getsockname()[1]}\nui_port = {port}\n"
        )
    base = f"http://{host}:{port}/api/"
    options = {}
    if os.name == "nt":
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = subprocess.SW_HIDE
        options.update(creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=startup)
        # Children inherit "ignore Ctrl+C", which some shells and CI runners set.
        ctypes.windll.kernel32.SetConsoleCtrlHandler(None, False)

    def query(sql):
        req = urllib.request.Request(base + "query", json.dumps({"sql": sql}).encode(),
                                     {"Content-Type": "application/json", "X-Pogdb-Local": "1"})
        with urllib.request.urlopen(req, timeout=10) as response:
            return json.load(response)["rows"]

    for cycle in range(3):
        # Exercise Ctrl+C with the double-click menu waiting for keyboard input.
        args = [exe] if cycle == 2 else [exe, "up"]
        proc = subprocess.Popen(args, env=dict(os.environ, POGDB_HOME=str(home)), **options)
        try:
            deadline = time.monotonic() + 120
            while True:
                if proc.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError(f"Startup failed, exit={proc.returncode}")
                try:
                    with urllib.request.urlopen(base + "health", timeout=1) as response:
                        if json.load(response)["pid"] != proc.pid:
                            raise RuntimeError("Unexpected server")
                    break
                except OSError:
                    time.sleep(0.1)
            if cycle == 0:
                query("create table saved(i int primary key)")
            if query("select i from saved order by i") != [[str(i)] for i in range(cycle)]:
                raise RuntimeError("Committed data missing after restart")
            query(f"insert into saved values ({cycle})")
            with socket.create_connection((host, port)) as sock:
                if cycle == 1:
                    sock.sendall(b"POST /api/query HTTP/1.1\r\nHost: 127.0.0.1\r\n"
                                 b"X-Pogdb-Local: 1\r\nContent-Type: application/json\r\n"
                                 b"Content-Length: 100\r\n\r\n{")
                    time.sleep(0.2)
                start = time.monotonic()
                ctrl_c(proc)
                if proc.wait(timeout=max(0, 8 - (time.monotonic() - start))) != 0:
                    raise RuntimeError(f"Abnormal shutdown: {proc.returncode}")
                print(f"PASS cycle {cycle + 1}, Ctrl+C {time.monotonic() - start:.2f}s", flush=True)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="pogdb-shutdown-") as tmp:
        run(Path(tmp), str(Path(sys.argv[1]).resolve()))
