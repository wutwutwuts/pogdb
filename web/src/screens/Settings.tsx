import { useEffect, useMemo, useState, type ReactNode } from 'react';
import {
  ArrowUpRight,
  Check,
  Download,
  Info,
  Radio,
  RotateCcw,
  X,
} from 'lucide-react';
import { useStudio } from '../lib/store';
import { configToToml, cx, downloadText } from '../lib/format';
import type { Config, ExtensionInfo } from '../lib/types';
import {
  Badge,
  Button,
  Callout,
  CopyButton,
  Field,
  IconButton,
  Input,
  PageHeader,
  Panel,
  Select,
  Switch,
} from '../components/ui';

const CLONE_METHODS = ['auto', 'reflink', 'copy', 'snapshot'] as const;
type CloneMethod = (typeof CLONE_METHODS)[number];

const CLONE_HINT: Record<CloneMethod, string> = {
  auto: 'Reflink when the data directory filesystem supports it, otherwise fall back to a full copy.',
  reflink: 'Always clone blocks through the filesystem reflink support. Creating a workspace fails where reflink is unavailable.',
  copy: 'Always copy every file. Works on every filesystem, slowest for large workspaces.',
  snapshot: 'Capture an in-memory snapshot of the source workspace and write it out as the new copy.',
};

const IDLE_RE = /^(0|[1-9]\d*(ms|s|m|h))$/;
const DIGITS_RE = /^\d+$/;

interface FormState {
  pg_host: string;
  pg_port: string;
  ui_host: string;
  ui_port: string;
  idle_timeout: string;
  max_open_workspaces: string;
  extensions: string[];
  shadow_db: boolean;
  mdns: boolean;
  broadcast_fallback: boolean;
  lan_port: string;
  require_tls: boolean;
  clone_method: string;
}

type ErrorKey =
  | 'pg_host'
  | 'pg_port'
  | 'ui_host'
  | 'ui_port'
  | 'idle_timeout'
  | 'max_open_workspaces'
  | 'lan_port'
  | 'clone_method';

const ERROR_KEYS: ErrorKey[] = [
  'pg_host',
  'pg_port',
  'ui_host',
  'ui_port',
  'idle_timeout',
  'max_open_workspaces',
  'lan_port',
  'clone_method',
];

function toForm(config: Config): FormState {
  return {
    pg_host: config.server.pg_host,
    pg_port: String(config.server.pg_port),
    ui_host: config.server.ui_host,
    ui_port: String(config.server.ui_port),
    idle_timeout: config.server.idle_timeout,
    max_open_workspaces: String(config.server.max_open_workspaces),
    extensions: [...config.workspace.extensions],
    shadow_db: config.workspace.shadow_db,
    mdns: config.lan.mdns,
    broadcast_fallback: config.lan.broadcast_fallback,
    lan_port: String(config.lan.port),
    require_tls: config.lan.require_tls,
    clone_method: config.clone.method,
  };
}

function parsePort(raw: string): number | null {
  const text = raw.trim();
  if (!DIGITS_RE.test(text)) return null;
  const value = Number(text);
  return value >= 1 && value <= 65535 ? value : null;
}

function validHost(raw: string): boolean {
  const text = raw.trim();
  return text.length > 0 && !/\s/.test(text);
}

function validate(form: FormState): Partial<Record<ErrorKey, string>> {
  const errors: Partial<Record<ErrorKey, string>> = {};

  if (!validHost(form.pg_host)) errors.pg_host = 'Enter a hostname or IP address without spaces.';
  if (!validHost(form.ui_host)) errors.ui_host = 'Enter a hostname or IP address without spaces.';

  const pgPort = parsePort(form.pg_port);
  if (pgPort === null) errors.pg_port = 'Use a port between 1 and 65535.';

  const uiPort = parsePort(form.ui_port);
  if (uiPort === null) {
    errors.ui_port = 'Use a port between 1 and 65535.';
  } else if (pgPort !== null && pgPort === uiPort) {
    errors.ui_port = 'Studio and Postgres need different ports.';
  }

  if (parsePort(form.lan_port) === null) {
    errors.lan_port = 'Use a UDP port between 1 and 65535.';
  }

  if (!IDLE_RE.test(form.idle_timeout.trim())) {
    errors.idle_timeout = 'Use a duration like 15m, 30s, 2h or 0 to disable.';
  }

  const maxRaw = form.max_open_workspaces.trim();
  const max = DIGITS_RE.test(maxRaw) ? Number(maxRaw) : NaN;
  if (!Number.isFinite(max) || max < 1 || max > 256) {
    errors.max_open_workspaces = 'Enter a whole number between 1 and 256.';
  }

  if (!(CLONE_METHODS as readonly string[]).includes(form.clone_method)) {
    errors.clone_method = 'Pick auto, reflink, copy or snapshot.';
  }

  return errors;
}

function toConfig(form: FormState, saved: Config): Config {
  return {
    server: {
      pg_host: form.pg_host.trim(),
      pg_port: Number(form.pg_port),
      ui_host: form.ui_host.trim(),
      ui_port: Number(form.ui_port),
      idle_timeout: form.idle_timeout.trim(),
      max_open_workspaces: Number(form.max_open_workspaces),
    },
    workspace: {
      extensions: [...form.extensions],
      shadow_db: form.shadow_db,
    },
    lan: {
      enabled: saved.lan.enabled,
      mdns: form.mdns,
      broadcast_fallback: form.broadcast_fallback,
      port: Number(form.lan_port),
      require_tls: form.require_tls,
    },
    clone: {
      method: form.clone_method,
    },
  };
}

function tomlScalar(raw: string): string {
  const text = raw.trim();
  return DIGITS_RE.test(text) ? text : JSON.stringify(text);
}

/** Mirrors configToToml for valid input, but keeps typing visible while a number is invalid. */
function previewToml(form: FormState, lanEnabled: boolean): string {
  const extensions =
    form.extensions.length === 0
      ? ['extensions = []']
      : [
          'extensions = [',
          ...form.extensions.map((name) => `    ${JSON.stringify(name)},`),
          ']',
        ];
  const lines = [
    '[server]',
    `pg_host = ${JSON.stringify(form.pg_host.trim())}`,
    `pg_port = ${tomlScalar(form.pg_port)}`,
    `ui_host = ${JSON.stringify(form.ui_host.trim())}`,
    `ui_port = ${tomlScalar(form.ui_port)}`,
    `idle_timeout = ${JSON.stringify(form.idle_timeout.trim())}`,
    `max_open_workspaces = ${tomlScalar(form.max_open_workspaces)}`,
    '',
    '[workspace]',
    ...extensions,
    `shadow_db = ${String(form.shadow_db)}`,
    '',
    '[lan]',
    `enabled = ${String(lanEnabled)}`,
    `mdns = ${String(form.mdns)}`,
    `broadcast_fallback = ${String(form.broadcast_fallback)}`,
    `port = ${tomlScalar(form.lan_port)}`,
    `require_tls = ${String(form.require_tls)}`,
    '',
    '[clone]',
    `method = ${JSON.stringify(form.clone_method)}`,
    '',
  ];
  return lines.join('\n');
}

export function SettingsScreen() {
  const { config, daemon, extensions, lan, saveConfig, navigate, toast } = useStudio();

  const [form, setForm] = useState<FormState>(() => toForm(config));
  const [touched, setTouched] = useState<Partial<Record<ErrorKey, boolean>>>({});
  const [attempted, setAttempted] = useState(false);

  const savedForm = useMemo(() => toForm(config), [config]);
  const dirty = useMemo(() => JSON.stringify(form) !== JSON.stringify(savedForm), [form, savedForm]);
  const errors = useMemo(() => validate(form), [form]);
  const hasErrors = Object.keys(errors).length > 0;

  // Sanity: the preview must match what the daemon would write once the form is valid.
  const preview = useMemo(() => {
    const text = previewToml(form, config.lan.enabled);
    if (hasErrors) return text;
    const expected = configToToml(toConfig(form, config));
    return expected === text ? text : expected;
  }, [config, form, hasErrors]);

  useEffect(() => {
    if (!dirty) return;
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = '';
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  }, [dirty]);

  const setField = <K extends keyof FormState>(key: K, value: FormState[K]) => {
    setForm((prev) => ({ ...prev, [key]: value }));
    if ((ERROR_KEYS as string[]).includes(key)) {
      setTouched((prev) => ({ ...prev, [key]: true }));
    }
  };

  const showError = (key: ErrorKey) => (attempted || touched[key] ? errors[key] : undefined);

  const discard = () => {
    setForm(toForm(config));
    setTouched({});
    setAttempted(false);
    toast('Discarded unsaved changes', 'info');
  };

  const save = () => {
    setAttempted(true);
    if (hasErrors) {
      toast('Fix the highlighted fields before saving.', 'error');
      return;
    }
    const next = toConfig(form, config);
    saveConfig(next);
    setForm(toForm(next));
    setTouched({});
    setAttempted(false);
  };

  const download = () => {
    downloadText('config.toml', preview, 'application/toml');
    toast('Downloaded config.toml');
  };

  const pgPortValid = parsePort(form.pg_port);
  const uiPortValid = parsePort(form.ui_port);
  const listenerChangePending =
    validHost(form.pg_host) &&
    validHost(form.ui_host) &&
    pgPortValid !== null &&
    uiPortValid !== null &&
    (form.pg_host.trim() !== daemon.pgHost ||
      pgPortValid !== daemon.pgPort ||
      form.ui_host.trim() !== daemon.uiHost ||
      uiPortValid !== daemon.uiPort);

  const bundledExt = extensions.filter((ext) => ext.bundled);
  const extraExt = form.extensions.filter(
    (name) => !extensions.some((ext) => ext.name === name && ext.bundled),
  );

  const toggleExtension = (name: string, next: boolean) => {
    setForm((prev) => ({
      ...prev,
      extensions: next
        ? prev.extensions.includes(name)
          ? prev.extensions
          : [...prev.extensions, name]
        : prev.extensions.filter((item) => item !== name),
    }));
  };

  return (
    <>
      <PageHeader
        eyebrow="Daemon"
        title="Settings"
        description="Every key in config.toml, with validation and a live preview of the file that will be written. Saving is atomic and the daemon reloads the file right away, except for listener addresses and ports which need a restart."
        actions={
          <>
            <Badge tone={dirty ? 'warn' : 'ok'} className="h-6 px-2">
              {dirty ? 'Unsaved changes' : 'Saved'}
            </Badge>
            <Button
              variant="ghost"
              icon={<RotateCcw aria-hidden />}
              disabled={!dirty}
              onClick={discard}
            >
              Discard
            </Button>
            <Button
              variant="primary"
              icon={<Check aria-hidden />}
              disabled={!dirty}
              onClick={save}
            >
              Save changes
            </Button>
          </>
        }
      />

      {listenerChangePending ? (
        <Callout tone="warn" icon={<Info aria-hidden />}>
          <span className="font-medium">Listener changes need a daemon restart.</span> The running
          daemon is still serving Postgres on{' '}
          <code className="font-mono text-xs">
            {daemon.pgHost}:{daemon.pgPort}
          </code>{' '}
          and the Studio on{' '}
          <code className="font-mono text-xs">
            {daemon.uiHost}:{daemon.uiPort}
          </code>
          . {dirty ? 'Save your edits, then run ' : 'Run '}
          <code className="font-mono text-xs">pogdb down</code> and then{' '}
          <code className="font-mono text-xs">pogdb up</code> to bind the new addresses.
        </Callout>
      ) : null}

      <div className="grid gap-5 xl:grid-cols-[minmax(0,1fr)_minmax(0,400px)] xl:items-start">
        <div className="flex min-w-0 flex-col gap-5">
          <Panel
            title="Postgres and Studio"
            description="Loopback listeners, idle unloading and the open workspace limit. Written to [server]."
          >
            <div className="grid gap-4 sm:grid-cols-2">
              <Field
                label="Postgres host"
                htmlFor="cfg-pg-host"
                hint="Address the Postgres wire listener binds to. 127.0.0.1 keeps it on this machine."
                error={showError('pg_host')}
              >
                <Input
                  id="cfg-pg-host"
                  value={form.pg_host}
                  onChange={(event) => setField('pg_host', event.target.value)}
                  className="font-mono"
                  spellCheck={false}
                  autoComplete="off"
                />
              </Field>
              <Field
                label="Postgres port"
                htmlFor="cfg-pg-port"
                hint="Wire protocol port for Prisma and other clients. Default 6767."
                error={showError('pg_port')}
              >
                <Input
                  id="cfg-pg-port"
                  value={form.pg_port}
                  onChange={(event) => setField('pg_port', event.target.value)}
                  inputMode="numeric"
                  className="font-mono"
                  spellCheck={false}
                  autoComplete="off"
                />
              </Field>
              <Field
                label="Studio host"
                htmlFor="cfg-ui-host"
                hint="Address the Studio and /api endpoints bind to. 127.0.0.1 keeps it on this machine."
                error={showError('ui_host')}
              >
                <Input
                  id="cfg-ui-host"
                  value={form.ui_host}
                  onChange={(event) => setField('ui_host', event.target.value)}
                  className="font-mono"
                  spellCheck={false}
                  autoComplete="off"
                />
              </Field>
              <Field
                label="Studio port"
                htmlFor="cfg-ui-port"
                hint="Port for the Studio you are reading right now. Default 58008."
                error={showError('ui_port')}
              >
                <Input
                  id="cfg-ui-port"
                  value={form.ui_port}
                  onChange={(event) => setField('ui_port', event.target.value)}
                  inputMode="numeric"
                  className="font-mono"
                  spellCheck={false}
                  autoComplete="off"
                />
              </Field>
              <Field
                label="Idle timeout"
                htmlFor="cfg-idle-timeout"
                hint="Unload unpinned workspaces after this long without a session. Use 0 to keep them loaded."
                error={showError('idle_timeout')}
              >
                <Input
                  id="cfg-idle-timeout"
                  value={form.idle_timeout}
                  onChange={(event) => setField('idle_timeout', event.target.value)}
                  className="font-mono"
                  placeholder="15m"
                  spellCheck={false}
                  autoComplete="off"
                />
              </Field>
              <Field
                label="Max open workspaces"
                htmlFor="cfg-max-open"
                hint="Above this count the least recently used workspace is unloaded to make room."
                error={showError('max_open_workspaces')}
              >
                <Input
                  id="cfg-max-open"
                  value={form.max_open_workspaces}
                  onChange={(event) => setField('max_open_workspaces', event.target.value)}
                  inputMode="numeric"
                  className="font-mono"
                  spellCheck={false}
                  autoComplete="off"
                />
              </Field>
            </div>
            <p className="mt-4 text-xs text-ink-3 text-pretty">
              Changing the host or port fields does not move the daemon by itself. Save first, then
              restart it from a terminal. The Studio reconnects on the new port.
            </p>
          </Panel>

          <Panel
            title="New workspaces"
            description="Defaults stamped onto every workspace created from the CLI or the Studio. Written to [workspace]."
          >
            <ToggleRow
              title="Shadow database by default"
              hint="Creates a virtual <name>~shadow database alongside each new workspace so Prisma Migrate can diff against a clean copy."
            >
              <Switch
                checked={form.shadow_db}
                onChange={(next) => setField('shadow_db', next)}
                label="Create a shadow database for new workspaces"
              />
            </ToggleRow>

            <div className="mt-4 border-t border-line pt-4">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h3 className="text-sm font-medium text-ink">Default extensions</h3>
                <span className="text-xs text-ink-3">
                  {form.extensions.length} selected / shipped with PGlite
                </span>
              </div>
              <p className="mt-0.5 max-w-[70ch] text-xs text-ink-3 text-pretty">
                Installed into a new workspace right after its data directory is created. Existing
                workspaces keep their own list on the Extensions screen.
              </p>
              <div className="mt-2 divide-y divide-line">
                {bundledExt.map((ext) => (
                  <ExtensionCheck
                    key={ext.name}
                    ext={ext}
                    checked={form.extensions.includes(ext.name)}
                    onChange={(next) => toggleExtension(ext.name, next)}
                  />
                ))}
              </div>
              {extraExt.length > 0 ? (
                <div className="mt-3 rounded-ctl bg-warn-soft px-3.5 py-3">
                  <p className="text-xs font-medium text-warn">
                    Not in the default bundle yet
                  </p>
                  <p className="mt-0.5 text-xs text-warn text-pretty">
                    {extraExt.join(', ')} {extraExt.length === 1 ? 'is' : 'are'} still listed in
                    your config, but new workspaces will not get {extraExt.length === 1 ? 'it' : 'them'} until
                    the extension ships. Remove from the list to keep the file clean, or leave as is
                    and it will start working when it lands.
                  </p>
                  <ul className="mt-2 flex flex-wrap gap-1.5">
                    {extraExt.map((name) => (
                      <li
                        key={name}
                        className="flex items-center gap-1 rounded-ctl bg-surface py-0.5 pr-0.5 pl-2"
                      >
                        <code className="font-mono text-2xs text-ink">{name}</code>
                        <IconButton
                          label={`Remove ${name} from default extensions`}
                          onClick={() => toggleExtension(name, false)}
                        >
                          <X />
                        </IconButton>
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </div>
          </Panel>

          <Panel
            title="LAN sharing"
            description="Share the default database with trusted devices."
          >
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-ctl bg-paper px-3.5 py-3">
              <div className="min-w-0">
                <p className="flex items-center gap-2 text-sm font-medium text-ink">
                  <Radio className="size-4 shrink-0 text-ink-3" aria-hidden />
                  LAN sharing is {lan.enabled ? 'on' : 'off'}
                  <Badge tone={lan.enabled ? 'ok' : 'neutral'}>{lan.enabled ? 'Live' : 'Off'}</Badge>
                </p>
                <p className="mt-1 max-w-[62ch] text-xs text-ink-3 text-pretty">
                  Sharing is private at startup. Manage the hostname and TLS access on the LAN screen.
                </p>
              </div>
              <Button
                size="sm"
                iconRight={<ArrowUpRight aria-hidden />}
                onClick={() => navigate('lan')}
              >
                Open LAN sharing
              </Button>
            </div>

          </Panel>

          <Panel
            title="Cloning"
            description="How new workspaces are copied from a template, snapshot or branch. Written to [clone]."
          >
            <div className="grid gap-4 sm:grid-cols-[minmax(0,220px)_minmax(0,1fr)] sm:items-start">
              <Field
                label="Clone method"
                htmlFor="cfg-clone-method"
                error={showError('clone_method')}
              >
                <Select
                  id="cfg-clone-method"
                  value={form.clone_method}
                  onChange={(event) => setField('clone_method', event.target.value)}
                  className="font-mono"
                >
                  {CLONE_METHODS.map((method) => (
                    <option key={method} value={method}>
                      {method}
                    </option>
                  ))}
                </Select>
              </Field>
              <div className="rounded-ctl bg-paper px-3.5 py-3 sm:mt-6">
                <p className="text-xs leading-relaxed text-ink-2 text-pretty">
                  {CLONE_HINT[(form.clone_method as CloneMethod) ?? 'auto'] ??
                    'Pick a clone method to see what it does.'}
                </p>
              </div>
            </div>
            <p className="mt-4 text-xs text-ink-3 text-pretty">
              Copy-on-write snapshots stay cheap with auto or reflink on filesystems that support
              block cloning, and fall back to full copies everywhere else. This setting applies to
              workspaces created after it is saved.
            </p>
          </Panel>
        </div>

        <aside className="flex min-w-0 flex-col gap-3 xl:sticky xl:top-0">
          <Panel
            title="config.toml"
            description={daemon.configPath}
            actions={
              <>
                <Badge tone={dirty ? 'warn' : 'ok'}>
                  {dirty ? 'Unsaved' : 'Saved'}
                </Badge>
                <CopyButton
                  text={preview}
                  label="Copy config.toml"
                  onCopied={(ok) =>
                    toast(ok ? 'config.toml copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
                  }
                />
                <Button size="sm" icon={<Download aria-hidden />} onClick={download}>
                  Download
                </Button>
              </>
            }
            className="overflow-hidden"
            flush
          >
            <pre
              aria-label="config.toml preview"
              className="max-h-[58dvh] overflow-auto bg-paper p-4 font-mono text-2xs leading-relaxed text-ink-2 whitespace-pre"
            >
              {preview}
            </pre>
          </Panel>
          <p className="flex items-start gap-2 px-1 text-xs text-ink-3 text-pretty">
            <Info className="mt-0.5 size-3.5 shrink-0" aria-hidden />
            <span>
              The preview updates as you type. Valid numbers stay plain, anything else is written as
              a quoted string so the mistake is easy to spot. Saving writes the file atomically and
              reloads it in the daemon.
            </span>
          </p>
          {hasErrors && (dirty || attempted) ? (
            <Callout tone="error" icon={<Info aria-hidden />}>
              <span className="font-medium">
                {Object.keys(errors).length} {Object.keys(errors).length === 1 ? 'field needs' : 'fields need'} attention.
              </span>{' '}
              Fix the highlighted inputs before saving.
            </Callout>
          ) : null}
        </aside>
      </div>
    </>
  );
}

function ToggleRow({
  title,
  hint,
  children,
}: {
  title: string;
  hint: string;
  children: ReactNode;
}) {
  return (
    <div className="flex items-start justify-between gap-4 py-3.5 first:pt-0 last:pb-0">
      <div className="min-w-0">
        <p className="text-sm font-medium text-ink">{title}</p>
        <p className="mt-0.5 max-w-[68ch] text-xs text-ink-3 text-pretty">{hint}</p>
      </div>
      <div className="mt-0.5 shrink-0">{children}</div>
    </div>
  );
}

function ExtensionCheck({
  ext,
  checked,
  onChange,
}: {
  ext: ExtensionInfo;
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <label
      className={cx(
        'flex cursor-pointer items-start gap-3 py-2.5 transition-colors duration-150 ease-out-soft first:pt-0 last:pb-0',
        'hover:bg-sunk/30',
      )}
    >
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
        className="mt-0.5 size-4 shrink-0 accent-accent"
      />
      <span className="min-w-0 flex-1">
        <span className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
          <span className="font-mono text-sm font-medium text-ink">{ext.name}</span>
          <span className="font-mono text-2xs text-ink-3">v{ext.version}</span>
        </span>
        <span className="mt-0.5 block text-xs text-ink-3 text-pretty">{ext.description}</span>
      </span>
    </label>
  );
}

