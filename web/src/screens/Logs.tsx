import { useMemo, useState } from 'react';
import { ListTree, Search, Trash } from 'lucide-react';
import { useStudio } from '../lib/store';
import { cx, formatDateTime, formatNumber, formatTime } from '../lib/format';
import type { LogEntry } from '../lib/types';
import { DataTable } from '../components/DataTable';
import {
  Badge,
  Button,
  EmptyState,
  PageHeader,
  Select,
  Switch,
  Tabs,
} from '../components/ui';

const SOURCE_TABS = [
  { key: 'all', label: 'All' },
  { key: 'daemon', label: 'Daemon' },
  { key: 'proxy', label: 'Proxy' },
  { key: 'runtime', label: 'Runtime' },
  { key: 'workspace', label: 'Workspace' },
  { key: 'lan', label: 'LAN' },
  { key: 'web', label: 'Studio' },
];

const SOURCE_LABEL: Record<LogEntry['source'], string> = {
  daemon: 'daemon',
  proxy: 'proxy',
  runtime: 'runtime',
  lan: 'lan',
  web: 'studio',
  workspace: 'workspace',
};

const LEVELS: { value: string; label: string }[] = [
  { value: 'all', label: 'All levels' },
  { value: 'debug', label: 'Debug and above' },
  { value: 'info', label: 'Info and above' },
  { value: 'warn', label: 'Warnings and errors' },
  { value: 'error', label: 'Errors only' },
];

const LEVEL_RANK: Record<LogEntry['level'], number> = {
  debug: 0,
  info: 1,
  warn: 2,
  error: 3,
};

function LevelBadge({ level }: { level: LogEntry['level'] }) {
  const tone = level === 'error' ? 'error' : level === 'warn' ? 'warn' : 'neutral';
  return (
    <Badge tone={tone} className={cx('w-full justify-center font-mono uppercase', level === 'debug' && 'text-ink-3')}>
      {level}
    </Badge>
  );
}

export function LogsScreen() {
  const { logs, liveLogs, setLiveLogs, clearLogs, confirm } = useStudio();
  const [source, setSource] = useState('all');
  const [level, setLevel] = useState('all');
  const [query, setQuery] = useState('');

  const sourceCounts = useMemo(() => {
    const map: Record<string, number> = { all: logs.length };
    for (const entry of logs) map[entry.source] = (map[entry.source] ?? 0) + 1;
    return map;
  }, [logs]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    const minRank = level === 'all' ? 0 : LEVEL_RANK[level as LogEntry['level']];
    return logs.filter((entry) => {
      if (source !== 'all' && entry.source !== source) return false;
      if (LEVEL_RANK[entry.level] < minRank) return false;
      if (q) {
        const haystack = `${entry.message} ${entry.workspace ?? ''} ${entry.source} ${entry.level}`.toLowerCase();
        if (!haystack.includes(q)) return false;
      }
      return true;
    });
  }, [level, logs, query, source]);

  const filtersActive = source !== 'all' || level !== 'all' || query.trim() !== '';

  const resetFilters = () => {
    setSource('all');
    setLevel('all');
    setQuery('');
  };

  const askClear = () => {
    confirm({
      title: 'Clear the log view?',
      body: 'Entries are removed from this Studio buffer only. Log files written by the daemon stay on disk, and new events keep streaming in while live tail is on.',
      confirmLabel: 'Clear logs',
      onConfirm: clearLogs,
    });
  };

  const errorCount = logs.filter((entry) => entry.level === 'error').length;

  return (
    <>
      <PageHeader
        eyebrow="Daemon"
        title="Logs"
        description="Daemon, proxy, runtime, workspace, LAN and Studio events in one tail. New entries stream in over the events channel while live tail is on."
        actions={
          <>
            <label className="flex h-9 cursor-pointer items-center gap-2 rounded-ctl px-2 text-sm text-ink-2 select-none transition-colors duration-150 ease-out-soft hover:bg-sunk">
              <Switch checked={liveLogs} onChange={setLiveLogs} label="Live tail" />
              <span>Live tail</span>
            </label>
            <Button
              variant="danger"
              icon={<Trash aria-hidden />}
              onClick={askClear}
              disabled={logs.length === 0}
            >
              Clear logs
            </Button>
          </>
        }
      />

      <div className="flex flex-col gap-3">
        <Tabs
          active={source}
          onChange={setSource}
          tabs={SOURCE_TABS.map((tab) => ({
            key: tab.key,
            label: tab.label,
            count: sourceCounts[tab.key] ?? 0,
          }))}
        />
        <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
          <div className="relative w-full sm:w-72">
            <Search
              className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-ink-3"
              aria-hidden
            />
            <input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="Search messages, workspaces, sources"
              aria-label="Search log messages"
              className="h-9 w-full rounded-ctl border border-line bg-surface pr-2.5 pl-8 text-base text-ink placeholder:text-ink-3 md:text-xs"
            />
          </div>
          <div className="flex items-center gap-2">
            <label htmlFor="log-level" className="text-xs text-ink-3">
              Level
            </label>
            <Select
              id="log-level"
              value={level}
              onChange={(event) => setLevel(event.target.value)}
              className="h-9 w-48 text-xs"
            >
              {LEVELS.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.label}
                </option>
              ))}
            </Select>
          </div>
        </div>
      </div>

      {filtered.length === 0 ? (
        <EmptyState
          icon={<ListTree aria-hidden />}
          title={logs.length === 0 ? 'The log view is empty' : 'No log entries match these filters'}
          body={
            logs.length === 0
              ? 'New events from the daemon, proxy, runtime and Studio appear here as they happen. Turn live tail on to watch them stream in.'
              : 'Widen the level filter, pick another source tab, or clear the search text to see the rest of the buffer.'
          }
          action={
            filtersActive ? (
              <Button variant="primary" onClick={resetFilters}>
                Reset filters
              </Button>
            ) : undefined
          }
        />
      ) : (
        <DataTable
          rows={filtered}
          getRowKey={(entry) => String(entry.id)}
          minWidth="min-w-[860px]"
          maxHeight="calc(100dvh - 330px)"
          columns={[
            {
              key: 'ts',
              header: 'Time',
              render: (entry) => (
                <time dateTime={entry.ts} title={formatDateTime(entry.ts)} className="font-mono text-2xs whitespace-nowrap text-ink-2 tabular-nums">
                  {formatTime(entry.ts)}
                </time>
              ),
            },
            {
              key: 'level',
              header: 'Level',
              render: (entry) => <LevelBadge level={entry.level} />,
            },
            {
              key: 'source',
              header: 'Source',
              render: (entry) => (
                <span className="font-mono text-2xs whitespace-nowrap text-ink-3">{SOURCE_LABEL[entry.source]}</span>
              ),
            },
            {
              key: 'ws',
              header: 'Workspace',
              render: (entry) =>
                entry.workspace ? (
                  <span className="font-mono text-2xs whitespace-nowrap text-ink-2">{entry.workspace}</span>
                ) : (
                  <span className="text-2xs text-ink-3">-</span>
                ),
            },
            {
              key: 'message',
              header: 'Message',
              render: (entry) => (
                <span
                  className={cx(
                    'block min-w-[320px] max-w-[860px] font-mono text-xs break-words whitespace-pre-wrap',
                    entry.level === 'error' ? 'text-accent-strong' : entry.level === 'warn' ? 'text-warn' : 'text-ink',
                  )}
                >
                  {entry.message}
                </span>
              ),
            },
          ]}
          footer={
            <>
              <span>
                Showing {formatNumber(filtered.length)} of {formatNumber(logs.length)} buffered entries
                {filtersActive ? ' (filtered)' : ''}
              </span>
              <span className="flex items-center gap-3">
                {errorCount > 0 ? <span className="text-accent-strong">{errorCount} errors</span> : null}
                <span>{liveLogs ? 'Live tail on' : 'Live tail paused'}</span>
              </span>
            </>
          }
        />
      )}
    </>
  );
}
