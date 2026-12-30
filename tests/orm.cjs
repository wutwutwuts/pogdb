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
    await exercise({ host: '127.0.0.1', port, user: 'postgres', database: 'default' });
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

async function exercise(connection) {
  if (process.env.POGDB_PRISMA_TEST) {
    const { PrismaClient } = require('@prisma/client');
    const db = new PrismaClient({
      datasourceUrl: 'postgresql://postgres@127.0.0.1:' + connection.port + '/default',
    });
    try {
      await db.$executeRawUnsafe('CREATE TABLE "Soak" (id int PRIMARY KEY, payload text NOT NULL)');
      await db.$transaction(async (tx) => {
        await tx.soak.create({ data: { id: 1, payload: 'ทดสอบ' } });
        assert.equal((await tx.soak.findUniqueOrThrow({ where: { id: 1 } })).payload, 'ทดสอบ');
      });
      assert.equal(await db.soak.count(), 1);
      console.log('PASS Prisma 6');
    } finally {
      await db.$disconnect();
    }
  }
  const knex = require('knex')({ client: 'pg', connection });
  try {
    await knex.schema.createTable('sample', (t) => {
      t.increments('id');
      t.text('name').notNullable();
    });
    await knex('sample').insert({ name: 'ทดสอบ' });
    assert.equal((await knex('sample').columnInfo()).name.type, 'text');
    assert.ok(await knex.schema.hasTable('sample'));
    console.log('PASS Knex');
    const { Model } = require('objection');
    class Sample extends Model {
      static tableName = 'sample';
    }
    assert.equal((await Sample.query(knex).findById(1)).name, 'ทดสอบ');
    console.log('PASS Objection.js');
  } finally {
    await knex.destroy();
  }
  const { MikroORM, EntitySchema: MikroSchema } = require('@mikro-orm/postgresql');
  const Item = new MikroSchema({
    name: 'Item',
    properties: { id: { type: 'number', primary: true }, name: { type: 'string' } },
  });
  const orm = await MikroORM.init({
    entities: [Item],
    dbName: connection.database,
    host: connection.host,
    user: connection.user,
    port: connection.port,
  });
  try {
    await orm.schema.createSchema();
    const em = orm.em.fork();
    await em.persistAndFlush(em.create('Item', { name: 'local' }));
    em.clear();
    assert.equal((await em.findOneOrFail('Item', { name: 'local' })).name, 'local');
    const diff = await orm.schema.getUpdateSchemaSQL({ dropTables: false });
    assert.doesNotMatch(diff, /create table "item"/i);
    console.log('PASS MikroORM');
  } finally {
    await orm.close(true);
  }
  const { Sequelize, DataTypes } = require('sequelize');
  const db = new Sequelize({
    ...connection,
    username: connection.user,
    dialect: 'postgres',
    logging: false,
  });
  try {
    const parent = db.define('Parent', { name: DataTypes.STRING }, { timestamps: false });
    const child = db.define('Child', { name: DataTypes.STRING }, { timestamps: false });
    child.belongsTo(parent);
    await db.sync();
    await db.sync({ alter: true });
    assert.equal((await db.getQueryInterface().getForeignKeyReferencesForTable('Children')).length, 1);
    console.log('PASS Sequelize');
  } finally {
    await db.close();
  }
  const { DataSource, EntitySchema } = require('typeorm');
  const source = new DataSource({
    ...connection,
    username: connection.user,
    type: 'postgres',
    entities: [
      new EntitySchema({
        name: 'Book',
        columns: { id: { type: Number, primary: true, generated: true }, title: { type: String } },
      }),
    ],
  });
  await source.initialize();
  try {
    await source.synchronize();
    await source.synchronize();
    await source.getRepository('Book').save({ title: 'SQL' });
    assert.equal(await source.getRepository('Book').count(), 1);
    console.log('PASS TypeORM');
  } finally {
    await source.destroy();
  }
  const { Pool } = require('pg');
  const { Kysely, PostgresDialect } = require('kysely');
  const k = new Kysely({ dialect: new PostgresDialect({ pool: new Pool(connection) }) });
  try {
    assert.equal((await k.selectFrom('sample').selectAll().executeTakeFirst()).name, 'ทดสอบ');
    assert.ok((await k.introspection.getTables()).some((t) => t.name === 'sample'));
    console.log('PASS Kysely');
  } finally {
    await k.destroy();
  }
  const { drizzle } = require('drizzle-orm/node-postgres');
  const { pgTable, text } = require('drizzle-orm/pg-core');
  const pool = new Pool(connection);
  try {
    const table = pgTable('sample', { name: text('name') });
    await drizzle(pool).transaction(async (tx) => {
      const [row] = await tx.insert(table).values({ name: 'Drizzle' }).returning();
      assert.equal(row.name, 'Drizzle');
    });
    console.log('PASS Drizzle');
  } finally {
    await pool.end();
  }
  const sql = require('postgres')({ ...connection, username: connection.user });
  try {
    for (let i = 0; i < 2; i++)
      assert.equal((await sql`select name from sample where id = ${1}`)[0].name, 'ทดสอบ');
    console.log('PASS postgres.js');
  } finally {
    await sql.end();
  }
}
