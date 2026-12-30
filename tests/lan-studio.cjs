const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const { spawn } = require('node:child_process');
const { once } = require('node:events');
const { setTimeout: delay } = require('node:timers/promises');
const { Client } = require('pg');
const net = require('node:net');
const exe = path.resolve(process.argv[2]);
async function main() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb-lan-'));
  const env = { ...process.env, POGDB_HOME: dir };
  const sockets = [net.createServer(), net.createServer()];
  for (const s of sockets) {
    s.listen(0, '127.0.0.1');
    await once(s, 'listening');
  }
  const [pg, ui] = sockets.map((s) => s.address().port);
  await Promise.all(sockets.map((s) => new Promise((resolve) => s.close(resolve))));
  const config = path.join(dir, 'config.toml');
  fs.writeFileSync(config, '[server]\npg_port = ' + pg + '\nui_port = ' + ui + '\n');
  const profiles = process.argv.includes('--profiles');
  const proc = spawn(exe, profiles ? ['up'] : ['up', '--ephemeral'], { env, stdio: 'inherit' });
  const done = once(proc, 'exit');
  const url = 'http://127.0.0.1:' + ui + '/api/lan';
  async function action(action, fields = {}) {
    const r = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-pogdb-local': '1' },
      body: JSON.stringify({ action, ...fields }),
    });
    if (!r.ok) throw Error(await r.text());
    return r.json();
  }
  try {
    let state;
    for (let i = 0; i < 900 && proc.exitCode === null; i++) {
      try {
        state = await (await fetch(url)).json();
        break;
      } catch {
        await delay(100);
      }
    }
    assert.equal(state.enabled, false);
    console.log('Default', state.host);

    const ip = state.addresses[0];
    const name = 'studio-test-' + process.pid;
    await action('rename', { name });
    const browser = await require('playwright').chromium.launch({ channel: 'chrome' });
    try {
      if (profiles) {
        const local = await browser.newPage();
        local.setDefaultTimeout(9000);
        const manage = async (action, name) => {
          const r = await local.request.post(url.replace('/lan', '/manage'), {
            headers: { 'x-pogdb-local': '1' },
            data: { action, name },
          });
          assert.ok(r.ok(), await r.text());
        };
        await manage('create', 'other');
        await manage('open', 'other');
        await local.goto('http://127.0.0.1:' + ui + '/#/overview');
        const button = (name) => local.getByRole('button', { name, exact: true });
        await button('New profile').click();
        const dialog = local.locator('.profiles dialog.sheet');
        await dialog.getByLabel('Workspace · main').selectOption('default');
        await dialog.getByLabel('Network address').selectOption(ip);
        await dialog.getByLabel('Username').fill('dev_team');
        const secret = require('node:crypto').randomBytes(24).toString('hex');
        await dialog.getByLabel('Password', { exact: true }).fill(secret);
        await button('Save profile').click();
        await button('Switch & share').waitFor();
        assert.equal((await (await fetch(url)).json()).enabled, false);
        assert.ok(!JSON.stringify(await action('profiles')).includes(secret));
        assert.ok(
          !fs.readFileSync(path.join(dir, 'workspaces/default/lan.json'), 'utf8').includes(secret),
        );
        await local.reload();
        await local.route('**/api/lan', async (route) => {
          if (route.request().postDataJSON()?.action === 'start-profile') await delay(300);
          await route.continue();
        });
        await button('Switch & share').click();
        await local.locator('.loading-top[open]').waitFor();
        await button('Stop sharing').waitFor();
        const active = await action('credentials');
        assert.ok(active.password === secret);
        assert.equal(active.workspace, 'default');
        assert.equal(active.user, 'dev_team');
        await button('Stop sharing').click();
        await button('Start sharing').click();
        await button('Stop sharing').waitFor();
        console.log('PASS saved LAN profile, switch, loading dialog and reconnect');
        await local.close();
      } else await action('on', { ip, user: 'dev_team', tls: true });
      const { password, host, certificate } = await action('credentials');
      const ctx = await browser.newContext({
        httpCredentials: { username: 'dev_team', password },
        ignoreHTTPSErrors: true,
        permissions: ['clipboard-read', 'clipboard-write'],
      });
      const page = await ctx.newPage();
      const errors = [];
      page.on('pageerror', (e) => errors.push(e.message));
      page.setDefaultTimeout(7000);
      for (const addr of [host, ip]) {
        await page.goto('http://' + addr + ':' + ui, { timeout: 12000 });
        assert.equal(new URL(page.url()).protocol, 'https:');
        const copy = page.getByRole('button', { name: 'Copy connection string' });
        await copy.click();
        await page.getByRole('button', { name: 'Copied', exact: true }).waitFor();
        const text = await page.evaluate(() => navigator.clipboard.readText());
        assert.equal(text, 'postgresql://dev_team@' + addr + ':' + pg + '/default?sslmode=verify-full');
        assert.ok(!(await page.locator('body').innerText()).includes('127.0.0.1'));
        const root = path.join(dir, 'root.crt');
        fs.writeFileSync(root, certificate);
        const conn = new URL(text);
        conn.password = password;
        conn.searchParams.set('sslrootcert', root);
        const db = new Client({ connectionString: conn.href, connectionTimeoutMillis: 5000 });
        await db.connect();
        try {
          assert.equal((await db.query('select 42 as n')).rows[0].n, 42);
          if (profiles) {
            const times = [];
            for (let i = 0; i < 110; i++) {
              const start = performance.now();
              await db.query('select 1');
              if (i >= 10) times.push(performance.now() - start);
            }
            times.sort((a, b) => a - b);
            console.log(
              'TLS loopback via',
              addr,
              'p50/p95 ms',
              times[49].toFixed(3),
              times[94].toFixed(3),
            );
          }
        } finally {
          await db.end();
        }
        await page.screenshot({ path: 'target/lan-overview.png' });
        console.log('PASS HTTPS, copy and SQL via', addr);
      }
      await page.goto('http://127.0.0.1:' + ui + '/#/lan');
      await page.locator('a[href="https://' + ip + ':' + ui + '"]').waitFor();
      await page.goto('http://127.0.0.1:' + ui + '/#/overview');
      await page.getByLabel('Connection address').selectOption('host');
      assert.ok((await page.locator('.connect-bar code').innerText()).includes(host));
      assert.deepEqual(errors, []);
    } finally {
      await browser.close();
    }
  } finally {
    proc.kill();
    await done;
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
  }
}
main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
