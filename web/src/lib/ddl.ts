import { formatCell, formatNumber, quoteIdent, quoteLiteral } from './format';
import type { TableDef, Workspace } from './types';

/** CREATE TABLE statement for a table in the Studio schema model. */
export function tableDdl(table: TableDef): string {
  const lines: string[] = [];
  for (const col of table.columns) {
    let line = `  ${quoteIdent(col.name)} ${col.type}`;
    if (!col.nullable) line += ' NOT NULL';
    if (col.default !== undefined) line += ` DEFAULT ${col.default}`;
    lines.push(line);
  }
  for (const constraint of table.constraints) {
    lines.push(`  CONSTRAINT ${quoteIdent(constraint.name)} ${constraint.definition}`);
  }
  const body = lines.join(',\n');
  let ddl = `CREATE ${table.kind === 'view' ? 'VIEW' : 'TABLE'} ${quoteIdent(table.schema)}.${quoteIdent(table.name)} (\n${body}\n);`;
  if (table.kind === 'table') {
    for (const index of table.indexes) {
      if (index.definition.startsWith('PRIMARY KEY')) continue;
      ddl += `\n\nCREATE ${index.unique ? 'UNIQUE ' : ''}INDEX ${quoteIdent(index.name)}\n  ON ${quoteIdent(table.schema)}.${quoteIdent(table.name)} USING ${index.definition};`;
    }
  }
  return ddl;
}

function csvEscape(value: unknown): string {
  if (value === null || value === undefined) return '';
  const text = formatCell(value);
  return /[",\n\r]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text;
}

/** CSV with a header row, values in display form. */
export function tableCsv(table: TableDef): string {
  const header = table.columns.map((c) => csvEscape(c.name)).join(',');
  const lines = table.rows.map((row) => table.columns.map((c) => csvEscape(row[c.name])).join(','));
  return [header, ...lines].join('\n') + '\n';
}

export interface DumpOptions {
  includeSchema: boolean;
  includeData: boolean;
  dropFirst: boolean;
  branch?: string;
}

/**
 * SQL script for `pogdb dump`-shaped exports: one transaction, tables in
 * schema order, INSERT statements batched per table.
 */
export function dumpWorkspaceSql(ws: Workspace, opts: DumpOptions): string {
  const stamp = new Date().toISOString();
  const out: string[] = [
    `-- pogdb dump of ${ws.name}${opts.branch ? ` (branch ${opts.branch})` : ''}`,
    `-- captured ${stamp}`,
    '-- format: plain SQL, restorable with pogdb load',
    '',
    'BEGIN;',
    '',
  ];
  const tables = ws.tables.filter((t) => t.kind === 'table');
  if (opts.dropFirst) {
    for (const table of [...tables].reverse()) {
      out.push(`DROP TABLE IF EXISTS ${quoteIdent(table.schema)}.${quoteIdent(table.name)} CASCADE;`);
    }
    out.push('');
  }
  if (opts.includeSchema) {
    for (const table of tables) {
      out.push(tableDdl(table), '');
    }
  }
  if (opts.includeData) {
    for (const table of tables) {
      const cols = table.columns.map((c) => quoteIdent(c.name)).join(', ');
      for (const row of table.rows) {
        const values = table.columns.map((c) => quoteLiteral(row[c.name])).join(', ');
        out.push(
          `INSERT INTO ${quoteIdent(table.schema)}.${quoteIdent(table.name)} (${cols}) VALUES (${values});`,
        );
      }
      if (table.rows.length > 0) out.push('');
    }
  }
  out.push('COMMIT;', '');
  return out.join('\n');
}

export function workspaceTotals(ws: Workspace): { tables: number; rows: number } {
  const tables = ws.tables.filter((t) => t.kind === 'table');
  return {
    tables: tables.length,
    rows: tables.reduce((sum, table) => sum + table.rows.length, 0),
  };
}

/** Rough statement count for the import summary; real counting happens server-side. */
export function countStatements(sql: string): number {
  const stripped = sql
    .replace(/--[^\n]*/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/'(?:[^']|'')*'/g, "''");
  const parts = stripped
    .split(';')
    .map((part) => part.trim())
    .filter(Boolean);
  return parts.length;
}

/** Small non-cryptographic hash for stable per-table ids in preview UI. */
export function shortHash(input: string): string {
  let hash = 2166136261;
  for (let i = 0; i < input.length; i += 1) {
    hash ^= input.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return (hash >>> 0).toString(16).padStart(8, '0');
}

export function pluralize(count: number, singular: string, plural = `${singular}s`): string {
  return `${formatNumber(count)} ${count === 1 ? singular : plural}`;
}
