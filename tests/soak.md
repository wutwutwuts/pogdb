# PogDB pool soak test

From the repository root on Windows, use Python 3 with psutil, Node.js, npm and Rust.
The commands below build a separate optimized binary and keep Prisma dependencies
and generated files in target. Run the test from a terminal with no other jobs
using the test binary. No existing database URL or project .env is needed.

```powershell
cargo build --config 'profile.soak.inherits="release"' --profile soak -p pogdb-cli
py -m pip install psutil
New-Item -ItemType Directory -Force target/soak-tools | Out-Null
Copy-Item tests/soak.prisma target/soak-tools/schema.prisma
Push-Location target/soak-tools
npm init -y
npm install prisma@6.19.3 @prisma/client@6.19.3 pg@8.23.1
node node_modules/prisma/build/index.js generate --schema schema.prisma
Pop-Location
py -B tests/soak.py target/soak/pogdb.exe 300
```

The last argument is the duration in seconds (default 300), excluding startup and restart.
Use 20 for a quick smoke check. Run the Python supervisor, not the Node worker
directly. The supervisor creates a fresh target/soak-* home, chooses loopback
ports, verifies the Studio PID and only signals processes it started.

The worker submits 12 parameterized reads through each of two six-connection
pools about every two seconds. It commits a Prisma interactive transaction
under an advisory lock about every 16 seconds, checks its contents using pg,
and disconnects a separate client with an uncommitted insert about once a
minute. After about 250 active seconds it pauses SQL for 40 seconds, with
one five-minute pause on the sixth cycle. Studio activity sampling continues
during these pauses. Resume latency measures a full burst. Timings include
pool wait and client overhead. The test checks all committed rows before and
after restart, rollback on disconnect, pool drainage and Ctrl+C within 8 seconds.

Each run prints its output folder. Keep client.log for progress and failures,
server.log for diagnostics, and samples.jsonl for five-second resource samples.
Snapshots can miss short spikes. workload.json is written before shutdown.
Only a complete run produces result.json. Compare memory and handle counts
at similar load levels after warmup. A passing result alone does not establish
a memory bound or guarantee behavior under a different application workload.
