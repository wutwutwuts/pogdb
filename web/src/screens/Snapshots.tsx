import { useState, type FormEvent } from 'react';
import { Camera, Layers, RotateCcw, Trash } from 'lucide-react';
import { useStudio } from '../lib/store';
import { formatBytes, formatDateTime, formatNumber, timeAgo } from '../lib/format';
import type { Workspace } from '../lib/types';
import { DataTable } from '../components/DataTable';
import { NoWorkspace } from '../components/Shell';
import {
  Badge,
  Button,
  EmptyState,
  Field,
  IconButton,
  Input,
  PageHeader,
  Panel,
} from '../components/ui';

const LABEL_PATTERN = /^[a-z0-9][a-z0-9-]{1,38}[a-z0-9]$/;

export function SnapshotsScreen() {
  const { currentWorkspace } = useStudio();
  if (!currentWorkspace) return <NoWorkspace />;
  return <SnapshotsView key={currentWorkspace.name} ws={currentWorkspace} />;
}

function SnapshotsView({ ws }: { ws: Workspace }) {
  const { takeSnapshot, restoreSnapshot, deleteSnapshot, confirm } = useStudio();
  const [label, setLabel] = useState('');
  const [note, setNote] = useState('');
  const [touched, setTouched] = useState(false);

  const trimmed = label.trim();
  const labelError = !trimmed
    ? 'Enter a label for the snapshot.'
    : !LABEL_PATTERN.test(trimmed)
      ? 'Use 3 to 40 lowercase letters, digits or hyphens, starting and ending with a letter or digit.'
      : ws.snapshots.some((s) => s.label === trimmed)
        ? `A snapshot labelled ${trimmed} already exists. Pick another label.`
        : '';

  const submit = (event: FormEvent) => {
    event.preventDefault();
    setTouched(true);
    if (labelError) return;
    takeSnapshot(ws.name, trimmed, note);
    setLabel('');
    setNote('');
    setTouched(false);
  };

  const askRestore = (snapshotLabel: string, branch: string) => {
    confirm({
      title: `Restore ${ws.name} from ${snapshotLabel}?`,
      body: `Tables and rows return to the state captured on branch ${branch}. Open sessions are drained first, then the workspace reloads from the snapshot. Uncommitted data is lost.`,
      confirmLabel: 'Restore snapshot',
      onConfirm: () => restoreSnapshot(ws.name, snapshotLabel),
    });
  };

  const askDelete = (snapshotLabel: string) => {
    confirm({
      title: `Delete snapshot ${snapshotLabel}?`,
      body: 'The checkpoint pages are released. Restoring this snapshot later is no longer possible. Tables and branches are not affected.',
      confirmLabel: 'Delete snapshot',
      onConfirm: () => deleteSnapshot(ws.name, snapshotLabel),
    });
  };

  return (
    <>
      <PageHeader
        eyebrow="Workspace"
        title="Snapshots"
        description={`Snapshots are copy-on-write checkpoints of a branch in ${ws.name}. Capture one before a risky migration, then restore it in seconds if the change goes wrong.`}
      />

      <Panel
        title="Capture a snapshot"
        description={`Takes a checkpoint of the active branch, ${ws.currentBranch}, without stopping open sessions.`}
      >
        <form
          className="grid items-start gap-3 md:grid-cols-[minmax(0,220px)_minmax(0,1fr)_auto]"
          onSubmit={submit}
          noValidate
        >
          <Field
            label="Snapshot label"
            htmlFor="snapshot-label"
            error={touched && labelError ? labelError : undefined}
          >
            <Input
              id="snapshot-label"
              value={label}
              autoComplete="off"
              spellCheck={false}
              placeholder="before-price-index"
              aria-invalid={touched && Boolean(labelError)}
              onChange={(event) => setLabel(event.target.value)}
              onBlur={() => setTouched(true)}
            />
          </Field>
          <Field label="Note (optional)" htmlFor="snapshot-note">
            <Input
              id="snapshot-note"
              value={note}
              placeholder="What changed since this point"
              onChange={(event) => setNote(event.target.value)}
            />
          </Field>
          <div className="flex flex-col gap-1.5">
            <span aria-hidden className="hidden text-xs md:block">
              &nbsp;
            </span>
            <Button variant="primary" type="submit" icon={<Camera aria-hidden />}>
              Capture snapshot
            </Button>
          </div>
        </form>
      </Panel>

      <section aria-labelledby="snapshots-list-title" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-end justify-between gap-2">
          <div>
            <h2 id="snapshots-list-title" className="text-md font-semibold tracking-[-0.01em] text-ink">
              Stored snapshots
            </h2>
            <p className="mt-0.5 text-sm text-ink-2 text-pretty">
              Restoring replaces the workspace contents with the checkpoint. Delete only frees space.
            </p>
          </div>
          <span className="mono-label">
            {ws.snapshots.length} {ws.snapshots.length === 1 ? 'checkpoint' : 'checkpoints'}
          </span>
        </div>

        {ws.snapshots.length === 0 ? (
          <EmptyState
            icon={<Layers aria-hidden />}
            title="No snapshots yet"
            body="Capture a snapshot before running a migration or a batch update. It is fast and copy-on-write, so keeping several around costs little."
          />
        ) : (
          <DataTable
            rows={ws.snapshots}
            getRowKey={(snapshot) => `${snapshot.branch}-${snapshot.label}`}
            minWidth="min-w-[760px]"
            columns={[
              {
                key: 'label',
                header: 'Snapshot',
                render: (snapshot) => (
                  <div className="min-w-0">
                    <span className="flex flex-wrap items-center gap-2">
                      <span className="font-mono text-xs font-medium text-ink">{snapshot.label}</span>
                      {snapshot.label === ws.snapshots[0]?.label ? (
                        <Badge tone="neutral">Latest</Badge>
                      ) : null}
                    </span>
                    {snapshot.note ? (
                      <span className="mt-0.5 block max-w-[42ch] text-xs text-ink-3 text-pretty">
                        {snapshot.note}
                      </span>
                    ) : (
                      <span className="mt-0.5 block text-xs text-ink-3">No note</span>
                    )}
                  </div>
                ),
              },
              {
                key: 'branch',
                header: 'Branch',
                render: (snapshot) => (
                  <Badge tone={snapshot.branch === ws.currentBranch ? 'accent' : 'neutral'} className="font-mono">
                    {snapshot.branch}
                  </Badge>
                ),
              },
              {
                key: 'created',
                header: 'Captured',
                render: (snapshot) => (
                  <div>
                    <span className="block text-xs text-ink">{formatDateTime(snapshot.createdAt)}</span>
                    <span className="block text-2xs text-ink-3">{timeAgo(snapshot.createdAt)}</span>
                  </div>
                ),
              },
              {
                key: 'size',
                header: 'Size',
                align: 'right',
                render: (snapshot) => (
                  <span className="font-mono text-xs text-ink-2">{formatBytes(snapshot.sizeBytes)}</span>
                ),
              },
              {
                key: 'actions',
                header: <span className="sr-only">Actions</span>,
                align: 'right',
                render: (snapshot) => (
                  <div className="flex items-center justify-end gap-1.5">
                    <Button
                      size="sm"
                      icon={<RotateCcw aria-hidden />}
                      onClick={() => askRestore(snapshot.label, snapshot.branch)}
                    >
                      Restore
                    </Button>
                    <IconButton
                      label={`Delete snapshot ${snapshot.label}`}
                      tone="danger"
                      onClick={() => askDelete(snapshot.label)}
                    >
                      <Trash />
                    </IconButton>
                  </div>
                ),
              },
            ]}
            footer={
              <>
                <span>{formatNumber(ws.snapshots.length)} snapshots on {ws.name}</span>
                <span className="font-mono text-2xs">
                  active branch {ws.currentBranch}
                </span>
              </>
            }
          />
        )}
      </section>
    </>
  );
}
