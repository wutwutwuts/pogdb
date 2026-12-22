import { useEffect, useMemo, useState, type FormEvent } from 'react';
import {
  Database,
  GitFork,
  Layers,
  CircleAlert,
} from 'lucide-react';
import { useStudio } from '../lib/store';
import { cx } from '../lib/format';
import { Button, Field, Input, Modal, Select } from './ui';

/* ------------------------ Create workspace dialog --------------------- */

type Source = 'empty' | 'snapshot' | 'branch';

const NAME_PATTERN = /^[a-z][a-z0-9-]{1,37}[a-z0-9]$/;

export function CreateWorkspaceDialog() {
  const {
    createOpen,
    setCreateOpen,
    workspaces,
    config,
    extensions,
    createWorkspace,
    toast,
    navigate,
  } = useStudio();

  const [name, setName] = useState('');
  const [touched, setTouched] = useState(false);
  const [source, setSource] = useState<Source>('empty');
  const [sourceWorkspace, setSourceWorkspace] = useState('');
  const [sourceSnapshot, setSourceSnapshot] = useState('');
  const [branchName, setBranchName] = useState('');
  const [picked, setPicked] = useState<string[]>(() => [...config.workspace.extensions]);
  const [busy, setBusy] = useState(false);

  const restore = () => {
    setName('');
    setTouched(false);
    setSource('empty');
    setSourceWorkspace('');
    setSourceSnapshot('');
    setBranchName('');
    setPicked([...config.workspace.extensions]);
    setBusy(false);
  };

  useEffect(() => {
    if (createOpen) restore();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [createOpen]);

  const snapshotSources = useMemo(
    () => workspaces.filter((ws) => ws.snapshots.length > 0),
    [workspaces],
  );
  const branchSources = useMemo(
    () => workspaces.filter((ws) => ws.branches.length > 0),
    [workspaces],
  );

  const activeSourceWs =
    source === 'snapshot'
      ? snapshotSources.find((ws) => ws.name === sourceWorkspace)
      : source === 'branch'
        ? branchSources.find((ws) => ws.name === sourceWorkspace)
        : undefined;

  const snapshots = activeSourceWs?.snapshots ?? [];
  const branches = activeSourceWs?.branches ?? [];

  useEffect(() => {
    if (source === 'snapshot' && snapshotSources.length > 0 && !sourceWorkspace) {
      setSourceWorkspace(snapshotSources[0].name);
    }
    if (source === 'branch' && branchSources.length > 0 && !sourceWorkspace) {
      setSourceWorkspace(branchSources[0].name);
    }
  }, [branchSources, snapshotSources, source, sourceWorkspace]);

  useEffect(() => {
    if (source === 'snapshot' && snapshots.length > 0 && !snapshots.some((s) => s.label === sourceSnapshot)) {
      setSourceSnapshot(snapshots[0].label);
    }
  }, [snapshots, sourceSnapshot, source]);

  useEffect(() => {
    if (source === 'branch' && activeSourceWs && !activeSourceWs.branches.some((b) => b.name === branchName)) {
      setBranchName(activeSourceWs.currentBranch || activeSourceWs.branches[0].name);
    }
  }, [activeSourceWs, branchName, source]);

  const trimmed = name.trim();
  const nameError = !trimmed
    ? 'Enter a name for the workspace.'
    : !NAME_PATTERN.test(trimmed)
      ? 'Use 3 to 39 lowercase letters, digits or hyphens, starting with a letter and ending with a letter or digit.'
      : workspaces.some((ws) => ws.name === trimmed)
        ? `${trimmed} already exists. Pick another name.`
        : '';

  const sourceMissing =
    source === 'snapshot'
      ? !activeSourceWs || !sourceSnapshot
      : source === 'branch'
        ? !activeSourceWs || !branchName
        : false;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setTouched(true);
    if (nameError || sourceMissing || busy) return;
    setBusy(true);
    await createWorkspace({
      name: trimmed,
      source,
      snapshotOf: source === 'snapshot' ? sourceWorkspace : undefined,
      snapshotLabel: source === 'snapshot' ? sourceSnapshot : undefined,
      branchOf: source === 'branch' ? sourceWorkspace : undefined,
      branchName: source === 'branch' ? branchName : undefined,
      extensions: picked,
    });
    setBusy(false);
    restore();
    navigate('overview');
    toast(`Workspace ${trimmed} created`);
  };

  const sourceOptions: {
    key: Source;
    title: string;
    body: string;
    icon: typeof Database;
    disabled?: boolean;
  }[] = [
    {
      key: 'empty',
      title: 'Empty workspace',
      body: 'A fresh data directory with the selected extensions.',
      icon: Database,
    },
    {
      key: 'snapshot',
      title: 'From a snapshot',
      body: 'Start with the tables and rows captured in a snapshot.',
      icon: Layers,
      disabled: snapshotSources.length === 0,
    },
    {
      key: 'branch',
      title: 'From a branch',
      body: 'Copy another workspace branch, then diverge from it.',
      icon: GitFork,
      disabled: branchSources.length === 0,
    },
  ];

  return (
    <Modal
      open={createOpen}
      onClose={() => !busy && setCreateOpen(false)}
      title="New workspace"
      description="Each workspace is an isolated Postgres data directory served by its own PGlite instance."
      width="sm:max-w-xl"
      footer={
        <>
          <Button variant="ghost" onClick={() => setCreateOpen(false)} disabled={busy}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="create-workspace-form" loading={busy}>
            {busy ? 'Creating workspace' : 'Create workspace'}
          </Button>
        </>
      }
    >
      <form id="create-workspace-form" className="flex flex-col gap-5" onSubmit={submit} noValidate>
        <Field
          label="Workspace name"
          htmlFor="ws-name"
          error={touched && nameError ? nameError : undefined}
          hint="Lowercase slug. It becomes the database name in the connection string."
        >
          <Input
            id="ws-name"
            value={name}
            autoFocus
            autoComplete="off"
            spellCheck={false}
            placeholder="ledger-service"
            aria-invalid={touched && Boolean(nameError)}
            onChange={(event) => setName(event.target.value)}
            onBlur={() => setTouched(true)}
          />
        </Field>

        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1.5 text-xs font-medium text-ink-2">Starting point</legend>
          <div className="grid gap-2 sm:grid-cols-3">
            {sourceOptions.map((option) => {
              const Icon = option.icon;
              const selected = source === option.key;
              return (
                <button
                  key={option.key}
                  type="button"
                  disabled={option.disabled}
                  aria-pressed={selected}
                  onClick={() => setSource(option.key)}
                  className={cx(
                    'flex flex-col items-start gap-1 rounded-ctl border p-3 text-left transition-[background-color,color,transform] duration-200 ease-out-soft active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-45',
                    selected
                      ? 'border-accent bg-accent-soft'
                      : 'border-line bg-surface hover:bg-sunk',
                  )}
                >
                  <Icon
                    aria-hidden
                    className={cx('size-4', selected ? 'text-accent-strong' : 'text-ink-2')}
                  />
                  <span className="mt-1 text-sm font-medium text-ink">{option.title}</span>
                  <span className="text-xs text-ink-2 text-pretty">{option.body}</span>
                </button>
              );
            })}
          </div>
        </fieldset>

        {source === 'snapshot' ? (
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Source workspace" htmlFor="src-ws-snapshot">
              <Select
                id="src-ws-snapshot"
                value={sourceWorkspace}
                onChange={(event) => {
                  setSourceWorkspace(event.target.value);
                  setSourceSnapshot('');
                }}
              >
                {snapshotSources.map((ws) => (
                  <option key={ws.name} value={ws.name}>
                    {ws.name}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Snapshot" htmlFor="src-snapshot">
              <Select
                id="src-snapshot"
                value={sourceSnapshot}
                onChange={(event) => setSourceSnapshot(event.target.value)}
              >
                {snapshots.map((snapshot) => (
                  <option key={snapshot.label} value={snapshot.label}>
                    {snapshot.label} ({snapshot.branch})
                  </option>
                ))}
              </Select>
            </Field>
          </div>
        ) : null}

        {source === 'branch' ? (
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Source workspace" htmlFor="src-ws-branch">
              <Select
                id="src-ws-branch"
                value={sourceWorkspace}
                onChange={(event) => {
                  setSourceWorkspace(event.target.value);
                  setBranchName('');
                }}
              >
                {branchSources.map((ws) => (
                  <option key={ws.name} value={ws.name}>
                    {ws.name}
                  </option>
                ))}
              </Select>
            </Field>
            <Field label="Branch" htmlFor="src-branch">
              <Select
                id="src-branch"
                value={branchName}
                onChange={(event) => setBranchName(event.target.value)}
              >
                {branches.map((branch) => (
                  <option key={branch.name} value={branch.name}>
                    {branch.name}
                  </option>
                ))}
              </Select>
            </Field>
          </div>
        ) : null}

        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1.5 text-xs font-medium text-ink-2">Extensions</legend>
          <div className="grid gap-1.5 sm:grid-cols-2">
            {extensions.map((ext) => {
              const checked = picked.includes(ext.name);
              const disabled = !ext.bundled;
              return (
                <label
                  key={ext.name}
                  className={cx(
                    'flex items-start gap-2.5 rounded-ctl border border-line px-3 py-2.5 transition-colors duration-150 ease-out-soft',
                    disabled ? 'cursor-not-allowed opacity-55' : 'cursor-pointer hover:bg-sunk/60',
                    checked && 'bg-paper',
                  )}
                >
                  <input
                    type="checkbox"
                    className="mt-0.5 size-4 shrink-0 accent-accent"
                    checked={checked}
                    disabled={disabled}
                    onChange={(event) =>
                      setPicked((list) =>
                        event.target.checked
                          ? [...list, ext.name]
                          : list.filter((item) => item !== ext.name),
                      )
                    }
                  />
                  <span className="min-w-0">
                    <span className="block font-mono text-xs text-ink">{ext.name}</span>
                    <span className="block text-xs text-ink-3 text-pretty">
                      {ext.bundled ? `Version ${ext.version}` : 'Not in the default bundle yet'}
                    </span>
                  </span>
                </label>
              );
            })}
          </div>
        </fieldset>

        {touched && sourceMissing ? (
          <p role="alert" className="flex items-start gap-2 text-xs text-accent-strong">
            <CircleAlert className="mt-0.5 size-3.5 shrink-0" aria-hidden />
            Pick a source workspace and a snapshot or branch to copy from.
          </p>
        ) : null}
      </form>
    </Modal>
  );
}

/* --------------------------- Confirm dialog --------------------------- */

export function ConfirmDialog() {
  const { confirmDialog, closeConfirm } = useStudio();
  if (!confirmDialog) return null;

  return (
    <Modal
      open
      onClose={closeConfirm}
      title={confirmDialog.title}
      width="sm:max-w-md"
      footer={
        <>
          <Button variant="ghost" onClick={closeConfirm}>
            Cancel
          </Button>
          <Button
            variant="primary"
            onClick={() => {
              const action = confirmDialog.onConfirm;
              closeConfirm();
              action();
            }}
          >
            {confirmDialog.confirmLabel}
          </Button>
        </>
      }
    >
      <p className="text-sm text-ink-2 text-pretty">{confirmDialog.body}</p>
    </Modal>
  );
}
