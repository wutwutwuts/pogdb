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

const { chromium } = require('playwright');

async function browser(url) {
  const b = await chromium.launch({ channel: 'chrome' });
  try {
    const p = await b.newPage({ viewport: { width: 1240, height: 800 } });
    p.setDefaultTimeout(7500);
    const errors = [];
    p.on('pageerror', (e) => errors.push(e.message));
    p.on('dialog', (d) => d.accept());
    const go = async (path) => {
      await p.goto(url + path);
      await p.waitForTimeout(250);
    };
    const button = (name, root = p) => root.getByRole('button', { name, exact: true });
    const sheet = p.locator('dialog.sheet');
    const api = async (sql) => {
      const r = await p.request.post(new URL('/api/query', url).href, {
        headers: { 'X-Pogdb-Local': '1' },
        data: { sql },
      });
      assert.ok(r.ok(), await r.text());
      return (await r.json()).rows;
    };
    await api(
      'create table customers(id serial primary key,name text);create table orders(customer_id int references customers,amount numeric)',
    );
    for (const width of [1240, 390]) {
      await p.setViewportSize({ width, height: 800 });
      for (const route of 'overview sql schema diagram data workspaces snapshots branches migrations extensions transfer logs doctor settings lan'.split(
        ' ',
      )) {
        await go(route);
        await p.locator('main').waitFor();
        assert.equal(await p.locator('main [role=alert]').count(), 0, route);
        assert.ok(await p.locator('main').evaluate((m) => m.scrollWidth <= m.clientWidth + 1), route);
        const clipped = await p.locator('main select:visible').evaluateAll((all) =>
          all.some((e) => {
            const s = getComputedStyle(e);
            const room = e.clientHeight - parseFloat(s.paddingTop) - parseFloat(s.paddingBottom);
            return room < parseFloat(s.fontSize) * 1.15;
          }),
        );
        assert.ok(!clipped, route + ' has a clipped select');
        if (route === 'diagram') await p.locator('.relationship .linked').first().waitFor();
        await p.screenshot({ path: 'target/pages-' + width + route + '.png' });
      }
      console.log('PASS 15 screens', width);
    }
    await p.setViewportSize({ width: 1240, height: 800 });
    await go('schema');
    await button('Create table').click();
    await sheet.getByLabel('Table name in public').fill('teams');
    await button('Create table', sheet).click();
    await sheet.waitFor({ state: 'hidden' });
    await p.getByLabel('Table', { exact: true }).selectOption({ label: 'public.teams' });
    await button('Add column').click();
    await sheet.getByLabel('Column name').fill('title');
    await button('Add column', sheet).click();
    await sheet.waitFor({ state: 'hidden' });
    await button('Data').click();
    await button('Insert row').click();
    await sheet.getByLabel('title').fill('Alpha');
    await button('Save row').click();
    await button('Alpha').click();
    await sheet.locator('textarea').fill('Beta');
    await button('Save row').click();
    await button('Beta').waitFor();
    assert.deepEqual(await api('select title from teams'), [['Beta']]);
    console.log('PASS schema, insert, edit');
    await button('Edit grid').click();
    await sheet.getByLabel('title row 1').fill("O'Brien");
    await button('Duplicate', sheet).click();
    await sheet.getByLabel('title row 2').fill('Second');
    await button('Review (2)', sheet).click();
    await button('Save 2 rows', sheet).click();
    await sheet.waitFor({ state: 'hidden' }).catch(async (e) => {
      console.log(await sheet.innerText());
      throw e;
    });
    assert.deepEqual(await api('select title from teams order by title'), [["O'Brien"], ['Second']]);
    await button('Edit grid').click();
    await sheet.getByLabel('title row 1').fill('Not committed');
    await sheet.getByLabel('title row 2').fill('Conflict');
    await api("update teams set title='External' where title='Second'");
    await button('Review (2)', sheet).click();
    await button('Save 2 rows', sheet).click();
    await sheet.getByRole('alert').waitFor();
    assert.deepEqual(await api('select title from teams order by title'), [['External'], ["O'Brien"]]);
    await p.keyboard.press('Escape');
    await api("delete from teams;insert into teams(title) values ('Beta')");
    console.log('PASS atomic grid edits and stale-row rollback');
    await go('migrations');
    await p.getByPlaceholder('Migration name').fill('test');
    await p.locator('.work .cm-content').click();
    await p.keyboard.insertText('create table extra(i int);');
    await button('Apply migration').click();
    await p.locator('.migration summary').click();
    await p.locator('.migration pre').waitFor();
    await go('settings');
    await p.getByLabel('Studio port').fill(await p.getByLabel('PostgreSQL port').inputValue());
    await p.getByRole('alert').waitFor();
    await button('Discard changes').click();
    await go('snapshots');
    await p.getByLabel('Name', { exact: true }).fill('safe');
    await button('Save snapshot').click();
    await button('Restore').waitFor();
    await api('delete from teams');
    await button('Restore').click();
    await p.locator('.item').filter({ hasText: 'before-restore' }).waitFor();
    assert.deepEqual(await api('select title from teams'), [['Beta']]);
    await go('overview');
    await button('Take snapshot').click();
    await sheet.getByLabel('Name').fill('quick');
    await button('Save snapshot', sheet).click();
    await sheet.waitFor({ state: 'hidden' });
    await api("update teams set title='After snapshot'");
    await go('branches');
    await p.getByLabel('Branch source').selectOption('quick');
    await p.getByLabel('Name', { exact: true }).fill('forked');
    await button('Branch from snapshot').click();
    await p.locator('.lane').filter({ hasText: 'forked' }).getByText('main / quick').waitFor();
    await go('overview');
    await p.getByLabel('Active branch').selectOption('forked');
    await p.locator('.connect-bar code').filter({ hasText: 'default~forked' }).waitFor();
    assert.deepEqual(await api('select title from teams'), [['Beta']]);
    await p.getByLabel('Active branch').selectOption('main');
    await p.locator('.connect-bar code').filter({ hasText: 'default?' }).waitFor();
    assert.deepEqual(await api('select title from teams'), [['After snapshot']]);
    console.log('PASS Overview actions, snapshot fork and isolated branches');
    for (const [page, action, name] of [
      ['branches', 'Branch from current', 'trial'],
      ['workspaces', 'New workspace', 'demo'],
    ]) {
      await go(page);
      await p.getByLabel('Name', { exact: true }).fill(name);
      await button(action).click();
      const row = p.locator('.item').filter({ hasText: name });
      await button('Open', row).click();
      await row.getByText('Active').waitFor();
    }
    console.log('PASS migrations, port validation, snapshot restore, checkout, workspace switch');
    assert.deepEqual(errors, []);
  } finally {
    await b.close();
  }
}
