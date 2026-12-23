"""Isolated Pg/Prisma soak test. See tests/soak.md for setup."""
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

import psutil
from shutdown import ctrl_c


def api(base, name):
    with urllib.request.urlopen(base + name, timeout=4) as response:
        return json.load(response)


def cycle(exe, home, seconds, verify):
    host = '127.0.0.1'
    with socket.socket() as pg, socket.socket() as ui:
        pg.bind((host, 0))
        ui.bind((host, 0))
        port, web = pg.getsockname()[1], ui.getsockname()[1]
        (home / 'config.toml').write_text(f'[server]\npg_port = {port}\nui_port = {web}\n')
    base = f'http://{host}:{web}/api/'
    opts = {}
    if os.name == 'nt':
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = subprocess.SW_HIDE
        opts.update(creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=startup)
    with (home / 'server.log').open('a') as log:
        db = subprocess.Popen([exe, 'up'], env=dict(os.environ, POGDB_HOME=str(home)),
                              stdout=log, stderr=log, **opts)
    worker = None
    try:
        deadline = time.monotonic() + 150
        while True:
            if db.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError('Startup failed, inspect server.log')
            try:
                if api(base, 'health')['pid'] != db.pid:
                    raise RuntimeError('Unexpected Studio PID')
                break
            except OSError:
                time.sleep(.2)
        print(f'Ready pid={db.pid} pg={port} studio={web} verify={verify}', flush=True)
        env = dict(os.environ, NODE_PATH=str(Path('target/soak-tools/node_modules').resolve()),
                   SOAK_DIR=str(home), SOAK_PID=str(db.pid), SOAK_UI=base,
                   SOAK_URL=f'postgresql://postgres@{host}:{port}/postgres?connection_limit=6&pool_timeout=8')
        process = psutil.Process(db.pid)
        start = time.monotonic()
        metrics = []
        with (home / 'client.log').open('a') as log, (home / 'samples.jsonl').open('a') as samples:
            worker = subprocess.Popen(['node', 'tests/soak.cjs', str(seconds),
                                       'verify' if verify else 'load'], env=env, stdout=log, stderr=log)
            while worker.poll() is None:
                t = time.monotonic() - start
                if t > (0 if verify else seconds) + 45 or db.poll() is not None:
                    raise RuntimeError('Worker timeout or server exited')
                activity = api(base, 'activity')
                cpu = process.cpu_times()
                sample = dict(seconds=round(t, 2), pid=db.pid, rssMiB=round(process.memory_info().rss/2**20, 2),
                              cpuSeconds=round(cpu.user + cpu.system, 2), threads=process.num_threads(),
                              handles=process.num_handles() if os.name == 'nt' else process.num_fds(),
                              clients=len(activity['clients']), lastSuccess=activity['last_success_ms'],
                              queued=sum(c['state']=='Queued' for c in activity['clients']))
                metrics.append(sample)
                print(json.dumps(sample), file=samples, flush=True)
                try:
                    worker.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    pass
        if worker.returncode:
            raise RuntimeError('Workload failed, inspect client.log')
        stop = time.monotonic()
        ctrl_c(db)
        if db.wait(timeout=max(0, 8 - (time.monotonic() - stop))):
            raise RuntimeError('Nonzero shutdown status')
        return dict(duration=round(stop-start, 2), shutdown=round(time.monotonic()-stop, 3),
                    samples=len(metrics), first=metrics[0], last=metrics[-1],
                    peak={k:max(m[k] for m in metrics) for k in ['rssMiB','threads','handles','clients','queued']})
    finally:
        for child in (worker, db):
            if child is not None and child.poll() is None:
                child.kill()
                child.wait()


if __name__ == '__main__':
    exe = str(Path(sys.argv[1]).resolve(strict=True))
    seconds = int(sys.argv[2]) if len(sys.argv) > 2 else 300
    if seconds < 1:
        raise ValueError('Specify a positive duration in seconds')
    home = Path(tempfile.mkdtemp(prefix='soak-', dir='target')).resolve()
    print(home, flush=True)
    result = dict(binary=exe, seconds=seconds)
    result['load'] = cycle(exe, home, seconds, False)
    result['workload'] = json.loads((home / 'workload.json').read_text())
    result['restart'] = cycle(exe, home, seconds, True)
    (home / 'result.json').write_text(json.dumps(result, indent=2))
    print('PASS', json.dumps(result))
