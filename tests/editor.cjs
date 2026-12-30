const assert = require('node:assert/strict');
const delay = (ms) => new Promise((r) => setTimeout(r, ms));
async function isolated() {
  const fs = require('node:fs'),
    os = require('node:os'),
    path = require('node:path');
  const { spawn } = require('node:child_process'),
    { once } = require('node:events'),
    net = require('node:net');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'pogdb-pool-'));
  const sockets = [net.createServer(), net.createServer()];
  for (const s of sockets) {
    s.listen(0, '127.0.0.1');
    await once(s, 'listening');
  }
  const [port, ui] = sockets.map((s) => s.address().port);

  process.env.UI_PORT = String(ui);
  fs.writeFileSync(
    path.join(dir, 'config.toml'),
    '[server]\npg_port = ' + port + '\nui_port = ' + ui + '\n',
  );
  await Promise.all(sockets.map((s) => new Promise((resolve) => s.close(resolve))));
  const proc = spawn(path.resolve(process.argv[2]), ['up'], {
    env: { ...process.env, POGDB_HOME: dir },
    stdio: 'inherit',
  });
  const done = once(proc, 'exit');
  try {
    const base = 'http://127.0.0.1:' + ui + '/api/';
    for (let i = 0; i < 900 && proc.exitCode === null; i++) {
      try {
        if ((await (await fetch(base + 'health')).json()).pid === proc.pid) break;
      } catch {}
      await delay(100);
    }
    assert.equal((await (await fetch(base + 'health')).json()).pid, proc.pid);
    await browser('http://127.0.0.1:' + ui + '/#/');
  } finally {
    proc.kill();
    await done;
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
  }
}
isolated().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});

const { chromium } = require('playwright'),
  fs = require('node:fs');
async function browser(url) {
  const b = await chromium.launch({ channel: 'chrome', headless: true });
  const p = await b.newPage({
    viewport: { width: 1280, height: 800 },
    permissions: ['clipboard-read', 'clipboard-write'],
  });
  p.setDefaultTimeout(5000);
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.message));
  p.on('dialog', (d) => d.accept());

  const btn = (name) => p.getByRole('button', { name, exact: true });
  const editor = p.locator('.query .cm-content');
  const set = async (s) => {
    await editor.click({ position: { x: 15, y: 15 } });
    await p.keyboard.press('Control+a');
    await p.keyboard.insertText(s);
  };
  const run = async (s) => {
    await set(s);
    await p.keyboard.press('Control+Enter');
  };
  try {
    await p.goto(url + 'sql');
    await p.locator('.query .run').click();
    await p.locator('.query td').first().waitFor();
    await run(
      "select 7 as a; select id, 'รายการ '||id as title, case when id%3=0 then null else id*124.55 end as amount, current_date as created from generate_series(1,501) id",
    );
    await btn('Next').waitFor();
    for (let i = 0; i < 5; i++) await btn('Next').click();
    assert.equal(await p.locator('.query tbody tr').count(), 1);
    await p.getByText('รายการ 501', { exact: true }).waitFor();
    await btn('Previous').click();
    await p.screenshot({ path: 'target/pro-results.png' });
    await p.getByLabel('Filter loaded rows').fill('รายการ 499');
    assert.equal(await p.locator('.query tbody tr').count(), 1);
    await btn('Copy rows').click();
    assert.ok((await p.evaluate(() => navigator.clipboard.readText())).includes('รายการ 499'));
    const [csv] = await Promise.all([p.waitForEvent('download'), btn('CSV').click()]);
    assert.ok(fs.readFileSync(await csv.path(), 'utf8').includes('รายการ 499'));
    await p.locator('.query td button').first().click();
    await btn('Copy value').click();
    assert.equal(await p.evaluate(() => navigator.clipboard.readText()), '499');
    await p.keyboard.press('Escape');
    await p.getByLabel('Statement result').selectOption('0');
    await p.getByText('7', { exact: true }).last().waitFor();
    await set('select 1/0;\nselect 77');
    await p.keyboard.press('Shift+Home');
    await p.getByText('Run selection', { exact: false }).first().waitFor();
    await p.keyboard.press('Control+Enter');
    await p.locator('.query td').getByText('77', { exact: true }).waitFor();
    await run('select 1/0');
    await p.getByRole('alert').getByText(/22012/).waitFor();
    await run('select pg_sleep(12)');
    await btn('Stop').click();
    await p.getByText(/57014/).waitFor();
    await run('select 42 as t');
    await p.locator('.query td').getByText('42').waitFor();
    await run('select generate_series(1,10001)');
    await p.locator('.sql-limit').waitFor();
    assert.equal(await p.locator('.query tbody tr').count(), 100);
    await run('select 42 as t');
    await p.locator('.query td').getByText('42').waitFor();
    await btn('History').click();
    await p.locator('.sql-history>button').nth(2).click();
    await editor.getByText(/pg_sleep/).waitFor();
    await p.setViewportSize({ width: 390, height: 844 });
    await p.screenshot({ path: 'target/pro-mobile.png' });
    await p.goto(url + 'extensions');
    await p.getByLabel('Search extensions').fill('bloom');
    await btn('Install bloom').click();
    await btn('Remove bloom').waitFor();
    await btn('Remove bloom').click();
    await btn('Install bloom').waitFor();
    await p.screenshot({ path: 'target/pro-ext.png' });
    await p.setViewportSize({ width: 1280, height: 800 });
    await p.goto(url + 'sql');
    await run('create table public."exact"(t text,n numeric,nums int[],obj jsonb);');
    await p.getByText('CREATE TABLE completed').waitFor();
    await p.goto(url + 'transfer');
    await p.getByLabel('Table', { exact: true }).selectOption({ label: 'public.exact' });
    const json =
      '[{"t":"ไทย","n":12345678901234567890.123456789,"nums":[1,2],"obj":{"n":9876543210987654321}}]';
    await p
      .locator('input[type=file]')
      .setInputFiles({ name: 'data.json', mimeType: 'application/json', buffer: Buffer.from(json) });
    await p.getByText('Import completed').waitFor();
    const [file] = await Promise.all([p.waitForEvent('download'), btn('Export JSON').click()]);
    const value = fs.readFileSync(await file.path(), 'utf8');
    assert.match(value, /12345678901234567890.123456789/);
    assert.match(value, /9876543210987654321/);
    assert.match(value, /ไทย/);
    await p.goto(url + 'data');
    await p.getByLabel('Table', { exact: true }).selectOption({ label: 'public.exact' });
    await p.getByLabel('View', { exact: true }).selectOption('JSON');
    await p
      .locator('.work pre')
      .filter({ hasText: /12345678901234567890/ })
      .waitFor();
    assert.deepEqual(errors, []);
    console.log('PASS Chrome');
  } catch (e) {
    console.log(
      errors,
      await p
        .locator('main')
        .innerText()
        .then((t) => t.slice(0, 600)),
    );
    throw e;
  } finally {
    await b.close();
  }
}
