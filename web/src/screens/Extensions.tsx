import { Info, Puzzle, SquareTerminal } from 'lucide-react';
import { useStudio } from '../lib/store';
import type { Workspace } from '../lib/types';
import { NoWorkspace } from '../components/Shell';
import {
  Badge,
  Button,
  Callout,
  EmptyState,
  PageHeader,
  Panel,
  Switch,
} from '../components/ui';

export function ExtensionsScreen() {
  const { currentWorkspace } = useStudio();
  if (!currentWorkspace) return <NoWorkspace />;
  return <ExtensionsView key={currentWorkspace.name} ws={currentWorkspace} />;
}

function ExtensionsView({ ws }: { ws: Workspace }) {
  const { extensions, toggleExtension, confirm, navigate } = useStudio();
  const bundled = extensions.filter((ext) => ext.bundled);
  const pending = extensions.filter((ext) => !ext.bundled);

  const install = (name: string) => {
    toggleExtension(ws.name, name);
  };

  const askRemove = (name: string) => {
    confirm({
      title: `Remove ${name} from ${ws.name}?`,
      body: `DROP EXTENSION ${name} runs on this workspace only. Tables, indexes or views that depend on its types or functions block the drop until they are removed or altered.`,
      confirmLabel: 'Remove extension',
      onConfirm: () => toggleExtension(ws.name, name),
    });
  };

  return (
    <>
      <PageHeader
        eyebrow="Workspace"
        title="Extensions"
        description={`Extensions are installed per workspace. Switching one on runs CREATE EXTENSION inside ${ws.name} only, so other workspaces keep their own list.`}
        actions={
          <Button icon={<SquareTerminal aria-hidden />} onClick={() => navigate('sql')}>
            Open SQL editor
          </Button>
        }
      />

      <Panel
        title={`Installed in ${ws.name}`}
        description="Objects in this workspace can use these extensions right away."
        actions={<span className="mono-label">{ws.extensions.length} installed</span>}
      >
        {ws.extensions.length === 0 ? (
          <p className="text-sm text-ink-2 text-pretty">
            No extensions installed yet. Add one from the catalog below, for example pgcrypto for
            gen_random_uuid() and digest().
          </p>
        ) : (
          <div className="flex flex-wrap gap-1.5">
            {ws.extensions.map((name) => {
              const info = extensions.find((ext) => ext.name === name);
              return (
                <Badge key={name} tone="accent" className="gap-1.5 px-2 py-1 font-mono">
                  {name}
                  {info ? <span className="font-normal text-accent-strong/80">v{info.version}</span> : null}
                </Badge>
              );
            })}
          </div>
        )}
      </Panel>

      <section aria-labelledby="catalog-title" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-end justify-between gap-2">
          <div>
            <h2 id="catalog-title" className="text-md font-semibold tracking-[-0.01em] text-ink">
              Catalog
            </h2>
            <p className="mt-0.5 max-w-[70ch] text-sm text-ink-2 text-pretty">
              Every bundled extension ships inside the PGlite artifacts. Installing one is a DDL
              statement, so it can be rolled back or repeated from SQL as well.
            </p>
          </div>
          <span className="mono-label">{bundled.length} available</span>
        </div>

        {bundled.length === 0 ? (
          <EmptyState
            icon={<Puzzle aria-hidden />}
            title="No bundled extensions found"
            body="The artifact bundle reported no extensions. Run doctor to verify the extracted PGlite files."
            action={
              <Button variant="primary" onClick={() => navigate('doctor')}>
                Open doctor
              </Button>
            }
          />
        ) : (
          <ul className="overflow-hidden rounded-panel border border-line bg-surface">
            {bundled.map((ext) => {
              const installed = ws.extensions.includes(ext.name);
              return (
                <li
                  key={ext.name}
                  className="flex flex-col gap-3 border-b border-line px-4 py-3.5 transition-colors duration-150 ease-out-soft last:border-b-0 hover:bg-sunk/30 md:flex-row md:items-center md:justify-between md:gap-6"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-mono text-sm font-medium text-ink">{ext.name}</span>
                      <Badge tone="neutral" className="font-mono">
                        v{ext.version}
                      </Badge>
                      {installed ? <Badge tone="ok">Installed</Badge> : null}
                    </div>
                    <p className="mt-1 max-w-[72ch] text-sm text-ink-2 text-pretty">{ext.description}</p>
                    {ext.note ? <p className="mt-1 text-xs text-warn text-pretty">{ext.note}</p> : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-3 md:w-44 md:justify-end">
                    <span className={installed ? 'text-xs font-medium text-ok' : 'text-xs text-ink-3'}>
                      {installed ? 'Installed here' : 'Not installed'}
                    </span>
                    <Switch
                      checked={installed}
                      label={installed ? `Remove ${ext.name} from ${ws.name}` : `Install ${ext.name} in ${ws.name}`}
                      onChange={() => {
                        if (installed) askRemove(ext.name);
                        else install(ext.name);
                      }}
                    />
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {pending.length > 0 ? (
        <section aria-labelledby="pending-title" className="flex flex-col gap-3">
          <div className="flex flex-wrap items-end justify-between gap-2">
            <div>
              <h2 id="pending-title" className="text-md font-semibold tracking-[-0.01em] text-ink">
                Not in the default bundle
              </h2>
              <p className="mt-0.5 max-w-[70ch] text-sm text-ink-2 text-pretty">
                These extensions need their own WebAssembly builds and archives, so they are not part
                of the shipped artifacts yet.
              </p>
            </div>
            <Badge tone="warn">Planned for M4</Badge>
          </div>
          <ul className="overflow-hidden rounded-panel border border-line bg-surface">
            {pending.map((ext) => (
              <li key={ext.name} className="flex flex-col gap-2 border-b border-line px-4 py-3.5 last:border-b-0 md:flex-row md:items-center md:justify-between md:gap-6">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-mono text-sm font-medium text-ink-2">{ext.name}</span>
                    <Badge tone="neutral" className="font-mono">
                      v{ext.version}
                    </Badge>
                  </div>
                  <p className="mt-1 max-w-[72ch] text-sm text-ink-2 text-pretty">{ext.description}</p>
                  {ext.note ? <p className="mt-1 text-xs text-ink-3 text-pretty">{ext.note}</p> : null}
                </div>
                <div className="flex shrink-0 items-center gap-3 md:w-44 md:justify-end">
                  <span className="text-xs text-ink-3">Not available yet</span>
                  <Switch
                    checked={false}
                    disabled
                    label={`${ext.name} is not available in the default bundle`}
                    onChange={() => undefined}
                  />
                </div>
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      <Callout tone="info" icon={<Info aria-hidden />}>
        Extension defaults for new workspaces live in Settings. Changing the defaults does not touch
        existing workspaces; use the switches on this screen for those. You can also run{' '}
        <code className="font-mono text-xs">CREATE EXTENSION</code> or{' '}
        <code className="font-mono text-xs">DROP EXTENSION</code> from the SQL editor and come back
        here to see the result.
      </Callout>

    </>
  );
}
