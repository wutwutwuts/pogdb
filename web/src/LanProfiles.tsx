import { useEffect, useRef, useState } from 'react';
import {
  LoaderCircle,
  Radio,
  Settings2,
  WifiOff,
  KeyRound,
  RefreshCw,
  Play,
  ArrowRightLeft,
} from 'lucide-react';
import { Sheet } from './DatabaseTools';
import { manage, type Status } from './Tools';
import { request } from './screens/Lan';

type Profile = { workspace: string; user: string; ip: string; tls: boolean };
type Listing = { profiles: Profile[]; addresses: string[]; supported: boolean };
export function LoadingPopup({ message }: { message: string }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    return () => el.close();
  }, []);
  return (
    <dialog ref={ref} className="loading-top" aria-label={message} onCancel={(e) => e.preventDefault()}>
      <div role="status">
        <LoaderCircle />
        {message}
      </div>
    </dialog>
  );
}
export function LanProfiles({
  status,
  update,
  enabled,
  onShare,
}: {
  status: Status;
  update: (next: Status) => void;
  enabled: boolean;
  onShare: (active: boolean) => void;
}) {
  const [list, setList] = useState<Listing>();
  const [draft, setDraft] = useState<Profile>();
  const [secret, setSecret] = useState('');
  const [busy, setBusy] = useState('');
  const [message, tell] = useState('');
  const [problem, fail] = useState('');
  const [editing, edit] = useState(false);
  const [shown, show] = useState(false);
  const [cycle, reload] = useState(0);
  useEffect(() => {
    let live = true;
    request('/api/lan', { action: 'profiles' })
      .then((r) => {
        if (live) setList(r);
      })
      .catch((e) => {
        if (live) fail(String(e));
      });
    return () => {
      live = false;
    };
  }, [cycle, status.revision, enabled]);
  function close() {
    setDraft(undefined);
    setSecret('');
    show(false);
    fail('');
  }
  function configure(profile?: Profile) {
    edit(!!profile);
    fail('');
    tell('');
    setSecret('');
    show(false);
    const workspace = status.workspaces.find((n) => !list?.profiles.some((p) => p.workspace === n));
    setDraft(
      profile ?? {
        workspace: workspace ?? status.workspace,
        user: 'postgres',
        ip: list?.addresses[0] ?? '',
        tls: true,
      },
    );
  }
  async function perform(label: string, fn: () => Promise<void>) {
    if (busy) return;
    setBusy(label);
    fail('');
    tell('');
    try {
      await fn();
    } catch (e) {
      fail(String(e));
    } finally {
      setBusy('');
    }
  }
  async function start(profile: Profile) {
    let current = status;
    if (current.workspace !== profile.workspace || current.branch !== 'main') {
      current = await manage('open', { revision: status.revision, name: profile.workspace });
      update(current);
    }
    setBusy('Starting LAN sharing · ' + profile.workspace);
    await request('/api/lan', {
      action: 'start-profile',
      workspace: profile.workspace,
      revision: current.revision,
    });
    onShare(true);
    tell(
      'Sharing ' +
        profile.workspace +
        ' / main as ' +
        profile.user +
        '. Open LAN sharing for access details.',
    );
  }
  async function save(remove = false) {
    if (!draft) return;
    const result = await request('/api/lan', {
      ...draft,
      action: remove ? 'forget-profile' : 'save-profile',
      revision: status.revision,
      password: secret,
      reuse: editing && !secret,
    });
    setList(result);
    close();
    tell(remove ? 'Profile removed.' : 'Profile saved. Sharing stays off until you start it.');
  }
  if (list && !list.supported) return null;
  const options = status.workspaces.filter((n) => !list?.profiles.some((p) => p.workspace === n));
  return (
    <section className="profiles" aria-label="LAN profiles">
      <div className="rowtitle">
        <h2>LAN profiles</h2>
        <a href="#/lan">Access details</a>
        {enabled ? (
          <button
            disabled={!!busy}
            onClick={() =>
              void perform('Stopping LAN sharing', async () => {
                await request('/api/lan', { action: 'off' });
                onShare(false);
                tell('Sharing stopped.');
              })
            }
          >
            <WifiOff />
            Stop sharing
          </button>
        ) : (
          <button disabled={!!busy || !list || !options.length} onClick={() => configure()}>
            <Radio />
            New profile
          </button>
        )}
      </div>
      {!enabled && list && !list.profiles.length && (
        <p>Save a workspace, username and password for one-click sharing on a trusted network.</p>
      )}
      {list?.profiles.map((p) => (
        <div className="profile-row" key={p.workspace}>
          <div className="profile-name">
            <Radio />
            <b>{p.workspace} / main</b>
          </div>
          <code>
            {p.user} @ {p.ip}
          </code>
          <small className={p.tls ? '' : 'no-tls'}>{p.tls ? 'TLS' : 'Unencrypted PostgreSQL'}</small>
          {!enabled && (
            <div className="profile-actions">
              <button
                title={'Edit profile ' + p.workspace}
                aria-label={'Edit profile ' + p.workspace}
                disabled={!!busy}
                onClick={() => configure(p)}
              >
                <Settings2 />
              </button>
              <button
                className="primary"
                disabled={!!busy || !list.addresses.includes(p.ip)}
                onClick={() => void perform('Opening ' + p.workspace + ' / main', () => start(p))}
              >
                {!list.addresses.includes(p.ip) ? (
                  <>
                    <WifiOff />
                    IP unavailable
                  </>
                ) : p.workspace === status.workspace && status.branch === 'main' ? (
                  <>
                    <Play />
                    Start sharing
                  </>
                ) : (
                  <>
                    <ArrowRightLeft />
                    Switch &amp; share
                  </>
                )}
              </button>
            </div>
          )}
        </div>
      ))}
      {message && <p role="status">{message}</p>}
      {!draft && problem && <p role="alert">{problem}</p>}
      {draft && (
        <Sheet
          title={editing ? 'Edit LAN profile' : 'New LAN profile'}
          close={() => {
            if (!busy) close();
          }}
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void perform('Saving LAN profile', () => save());
            }}
          >
            <label>
              Workspace · main
              <select
                disabled={editing}
                value={draft.workspace}
                onChange={(e) => setDraft({ ...draft, workspace: e.target.value })}
              >
                {(editing ? [draft.workspace] : options).map((n) => (
                  <option key={n}>{n}</option>
                ))}
              </select>
            </label>
            <label>
              Network address
              <select
                required
                value={draft.ip}
                onChange={(e) => setDraft({ ...draft, ip: e.target.value })}
              >
                <option value="">Choose a private IPv4 address</option>
                {list?.addresses.map((ip) => (
                  <option key={ip}>{ip}</option>
                ))}
              </select>
            </label>
            <button type="button" onClick={() => reload((n) => n + 1)}>
              <RefreshCw />
              Refresh addresses
            </button>
            <label>
              Username
              <input
                required
                autoComplete="off"
                value={draft.user}
                onChange={(e) => setDraft({ ...draft, user: e.target.value })}
              />
            </label>
            <label>
              Password
              <input
                autoComplete="new-password"
                type={shown ? 'text' : 'password'}
                required={!editing}
                placeholder={editing ? 'Leave blank to keep saved password' : ''}
                value={secret}
                onChange={(e) => setSecret(e.target.value)}
              />
            </label>
            <div className="profile-buttons">
              <button
                type="button"
                onClick={() => {
                  const bytes = crypto.getRandomValues(new Uint8Array(24));
                  setSecret(
                    btoa(String.fromCharCode(...bytes))
                      .replaceAll('/', '_')
                      .replaceAll('+', '-'),
                  );
                  show(true);
                }}
              >
                <KeyRound />
                Generate
              </button>
              <button type="button" onClick={() => show(!shown)}>
                {shown ? 'Hide' : 'Show'}
              </button>
            </div>
            <label className="check">
              <input
                type="checkbox"
                checked={draft.tls}
                onChange={(e) => setDraft({ ...draft, tls: e.target.checked })}
              />
              Require PostgreSQL TLS
            </label>
            <p>
              Saved on this Windows account. Starting this profile opens the main branch and gives anyone
              with the password full database access.
            </p>
            {!draft.tls && <p role="alert">PostgreSQL sends data and credentials without encryption.</p>}
            {problem && <p role="alert">{problem}</p>}
            <div className="profile-buttons">
              <button className="primary" disabled={!!busy || !list?.addresses.includes(draft.ip)}>
                Save profile
              </button>
              {editing && (
                <button
                  type="button"
                  onClick={() => {
                    if (confirm('Forget saved LAN settings and password for ' + draft.workspace + '?'))
                      void perform('Removing profile', () => save(true));
                  }}
                >
                  Forget profile
                </button>
              )}
            </div>
          </form>
        </Sheet>
      )}
      {busy && <LoadingPopup message={busy} />}
    </section>
  );
}
