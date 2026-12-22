import { useEffect, useState, type FormEvent } from 'react';
import { GitFork, SquareTerminal, Trash } from 'lucide-react';
import { useStudio } from '../lib/store';
import { formatBytes, formatDateTime, timeAgo } from '../lib/format';
import type { Workspace } from '../lib/types';
import { DataTable } from '../components/DataTable';
import { NoWorkspace } from '../components/Shell';
import {
  Badge,
  Button,
  CopyButton,
  Field,
  IconButton,
  Input,
  PageHeader,
  Panel,
  Select,
} from '../components/ui';

const BRANCH_PATTERN = /^[a-z0-9][a-z0-9-]{1,30}[a-z0-9]$/;

export function BranchesScreen() {
  const { currentWorkspace } = useStudio();
  if (!currentWorkspace) return <NoWorkspace />;
  return <BranchesView key={currentWorkspace.name} ws={currentWorkspace} />;
}

function BranchesView({ ws }: { ws: Workspace }) {
  const {
    createBranch,
    deleteBranch,
    setBranch,
    confirm,
    toast,
    navigate,
    connectionUrl,
  } = useStudio();
  const [name, setName] = useState('');
  const [from, setFrom] = useState(ws.currentBranch);
  const [touched, setTouched] = useState(false);

  useEffect(() => {
    if (!ws.branches.some((branch) => branch.name === from)) {
      setFrom(ws.currentBranch || 'main');
    }
  }, [from, ws.branches, ws.currentBranch]);

  const trimmed = name.trim();
  const nameError = !trimmed
    ? 'Enter a name for the branch.'
    : !BRANCH_PATTERN.test(trimmed)
      ? 'Use 3 to 32 lowercase letters, digits or hyphens, starting and ending with a letter or digit.'
      : ws.branches.some((branch) => branch.name === trimmed)
        ? `Branch ${trimmed} already exists in ${ws.name}.`
        : '';

  const submit = (event: FormEvent) => {
    event.preventDefault();
    setTouched(true);
    if (nameError) return;
    createBranch(ws.name, trimmed, from);
    setName('');
    setTouched(false);
  };

  const switchTo = (branch: string) => {
    setBranch(branch);
    toast(`Active branch for ${ws.name} is now ${branch}`, 'info');
  };

  const askDelete = (branch: string) => {
    const active = ws.currentBranch === branch;
    confirm({
      title: `Delete branch ${branch}?`,
      body: `The data directory for branch ${branch} is removed. Snapshots taken on it are no longer restorable.${
        active ? ' Queries and the Studio switch back to main.' : ''
      } The main branch and other branches are untouched.`,
      confirmLabel: 'Delete branch',
      onConfirm: () => deleteBranch(ws.name, branch),
    });
  };

  const activeUrl = connectionUrl(ws.name, { branch: ws.currentBranch });

  return (
    <>
      <PageHeader
        eyebrow="Workspace"
        title="Branches"
        description={`Branches are copy-on-write clones inside ${ws.name}. Use one to try a migration or a risky query on a copy of the data, then switch the active branch or point a client at the branch database name.`}
      />

      <Panel
        title="Create a branch"
        description="The new branch starts as a clone of the source branch at this moment."
      >
        <form
          className="flex flex-col gap-3 md:flex-row md:items-start"
          onSubmit={submit}
          noValidate
        >
          <Field
            label="Branch name"
            htmlFor="branch-name"
            className="md:w-[240px]"
            error={touched && nameError ? nameError : undefined}
          >
            <Input
              id="branch-name"
              value={name}
              autoComplete="off"
              spellCheck={false}
              placeholder="exp-2"
              aria-invalid={touched && Boolean(nameError)}
              onChange={(event) => setName(event.target.value)}
              onBlur={() => setTouched(true)}
            />
          </Field>
          <Field label="Copy from" htmlFor="branch-from" className="md:w-[200px]">
            <Select id="branch-from" value={from} onChange={(event) => setFrom(event.target.value)}>
              {ws.branches.map((branch) => (
                <option key={branch.name} value={branch.name}>
                  {branch.name}
                  {branch.name === ws.currentBranch ? ' (active)' : ''}
                </option>
              ))}
            </Select>
          </Field>
          <div className="flex flex-col gap-1.5">
            <span aria-hidden className="hidden text-xs md:block">
              &nbsp;
            </span>
            <Button variant="primary" type="submit" icon={<GitFork aria-hidden />} className="h-10 md:w-auto">
              Create branch
            </Button>
          </div>
        </form>
      </Panel>

      <section aria-labelledby="branches-list-title" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-end justify-between gap-2">
          <div>
            <h2 id="branches-list-title" className="text-md font-semibold tracking-[-0.01em] text-ink">
              Branches in {ws.name}
            </h2>
            <p className="mt-0.5 text-sm text-ink-2 text-pretty">
              The active branch is what the Studio queries, snapshots and dumps use.
            </p>
          </div>
          <span className="mono-label">{ws.branches.length} branches</span>
        </div>

        <DataTable
          rows={ws.branches}
          getRowKey={(branch) => branch.name}
          minWidth="min-w-[760px]"
          columns={[
            {
              key: 'name',
              header: 'Branch',
              render: (branch) => (
                <span className="flex flex-wrap items-center gap-2">
                  <span className="font-mono text-xs font-medium text-ink">{branch.name}</span>
                  {branch.name === ws.currentBranch ? <Badge tone="accent">Active</Badge> : null}
                  {branch.name === 'main' ? <Badge tone="neutral">Default</Badge> : null}
                </span>
              ),
            },
            {
              key: 'from',
              header: 'Copied from',
              render: (branch) =>
                branch.from ? (
                  <span className="font-mono text-xs text-ink-2">{branch.from}</span>
                ) : (
                  <span className="text-xs text-ink-3">origin</span>
                ),
            },
            {
              key: 'created',
              header: 'Created',
              render: (branch) => (
                <div>
                  <span className="block text-xs text-ink">{formatDateTime(branch.createdAt)}</span>
                  <span className="block text-2xs text-ink-3">{timeAgo(branch.createdAt)}</span>
                </div>
              ),
            },
            {
              key: 'size',
              header: 'Size',
              align: 'right',
              render: (branch) => (
                <span className="font-mono text-xs text-ink-2">{formatBytes(branch.sizeBytes)}</span>
              ),
            },
            {
              key: 'actions',
              header: <span className="sr-only">Actions</span>,
              align: 'right',
              render: (branch) => (
                <div className="flex items-center justify-end gap-1.5">
                  {branch.name === ws.currentBranch ? (
                    <Button
                      size="sm"
                      variant="ghost"
                      icon={<SquareTerminal aria-hidden />}
                      onClick={() => navigate('sql')}
                    >
                      Query
                    </Button>
                  ) : (
                    <Button
                      size="sm"
                      variant="secondary"
                      icon={<GitFork aria-hidden />}
                      onClick={() => switchTo(branch.name)}
                    >
                      Switch
                    </Button>
                  )}
                  {branch.name !== 'main' ? (
                    <IconButton
                      label={`Delete branch ${branch.name}`}
                      tone="danger"
                      onClick={() => askDelete(branch.name)}
                    >
                      <Trash />
                    </IconButton>
                  ) : null}
                </div>
              ),
            },
          ]}
        />
      </section>

      <Panel
        title="Connect to a branch"
        description="The main branch uses the workspace database name directly. Other branches add a tilde suffix."
      >
        <div className="flex flex-col gap-3">
          <div className="flex flex-col gap-1.5">
            <span className="text-xs font-medium text-ink-2">
              Active branch: <span className="font-mono text-ink">{ws.currentBranch}</span>
            </span>
            <div className="flex min-w-0 items-center gap-2 rounded-ctl bg-paper py-1.5 pr-1 pl-3">
              <code className="min-w-0 flex-1 font-mono text-xs break-all text-ink">{activeUrl}</code>
              <CopyButton
                text={activeUrl}
                label="Copy branch connection URL"
                onCopied={(ok) =>
                  toast(ok ? 'Connection string copied' : 'Clipboard is not available.', ok ? 'ok' : 'error')
                }
              />
            </div>
          </div>
          <p className="text-xs text-ink-3 text-pretty">
            Snapshots, resets and dumps from this screen follow the active branch. Switching the
            active branch does not move data between branches.
          </p>
        </div>
      </Panel>
    </>
  );
}
