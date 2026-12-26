import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useRef } from 'react';
import { api, bootstrapQuery, keysQuery, type Level, sessionsQuery } from '../api.ts';
import { describeAgent, formatAgo, formatDate } from '../format.ts';
import { Button, Failed, Field, fieldError, formError, Loading, Notice, Panel } from '../ui.tsx';

function Profile() {
  const client = useQueryClient();
  const { data } = useQuery(bootstrapQuery);
  const save = useMutation({
    mutationFn: (displayName: string) => api('PATCH', '/account', { displayName }),
    onSuccess: () => client.invalidateQueries(),
  });
  return (
    <Panel title="Profile">
      <form className="grid max-w-md gap-4 p-5" onSubmit={(e) => { e.preventDefault(); save.mutate(String(new FormData(e.currentTarget).get('displayName'))); }}>
        <Field label="Your name" name="displayName" required autoComplete="name" defaultValue={data?.user?.displayName} error={fieldError(save.error, 'displayName')} hint={`You sign in as ${data?.user?.username}.`} />
        {formError(save.error)}
        {save.isSuccess && <Notice tone="ok">Name saved.</Notice>}
        <Button type="submit" className="justify-self-start" disabled={save.isPending}>{save.isPending ? 'Saving…' : 'Save name'}</Button>
      </form>
    </Panel>
  );
}

function Password() {
  const client = useQueryClient();
  const form = useRef<HTMLFormElement>(null);
  const change = useMutation({
    mutationFn: (body: object) => api<{ otherSessionsEnded: number }>('POST', '/account/password', body),
    onSuccess: () => { form.current?.reset(); return client.invalidateQueries(); },
  });
  return (
    <Panel title="Password">
      <form ref={form} className="grid max-w-md gap-4 p-5" onSubmit={(e) => { e.preventDefault(); change.mutate(Object.fromEntries(new FormData(e.currentTarget))); }}>
        <Field label="Current password" name="currentPassword" type="password" required autoComplete="current-password" error={fieldError(change.error, 'currentPassword')} />
        <Field label="New password" name="newPassword" type="password" required autoComplete="new-password" hint="At least 12 characters. Your other sessions will be signed out. Access keys of AI apps keep working." error={fieldError(change.error, 'newPassword')} />
        {formError(change.error)}
        {change.isSuccess && <Notice tone="ok">Password changed. Other sessions signed out: {change.data.otherSessionsEnded}.</Notice>}
        <Button type="submit" className="justify-self-start" disabled={change.isPending}>{change.isPending ? 'Changing…' : 'Change password'}</Button>
      </form>
    </Panel>
  );
}

function Sessions() {
  const client = useQueryClient();
  const sessions = useQuery(sessionsQuery);
  const end = useMutation({
    mutationFn: (id: string) => api('DELETE', `/sessions/${id}`),
    onSettled: () => Promise.all([client.invalidateQueries({ queryKey: ['sessions'] }), client.invalidateQueries({ queryKey: ['audit'] })]),
  });
  return (
    <Panel title="Sessions">
      {end.error && <div className="p-5 pb-0">{formError(end.error)}</div>}
      {sessions.isError ? <Failed error={sessions.error} retry={() => sessions.refetch()} /> : !sessions.data ? <Loading /> : (
        <ul className="divide-y divide-line">
          {sessions.data.map((s) => (
            <li key={s.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
              <div>
                <p>{describeAgent(s.userAgent)}{s.current && <span className="text-ok"> (this browser)</span>}</p>
                <p className="text-sm text-dim">Active {formatAgo(s.lastSeenAt)} from <span className="font-mono">{s.ip}</span>. Signed in {formatDate(s.createdAt)}.</p>
              </div>
              {!s.current && <Button kind="danger" disabled={end.isPending} onClick={() => end.mutate(s.id)}>End session</Button>}
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

const LEVELS: Record<Level, [string, string]> = {
  read: ['Look', 'See workflows, runs and their data.'],
  run: ['Look and run', 'Also start and stop runs.'],
  build: ['Look, run and build', 'Also create and change workflows, and turn them on and off.'],
};

function Copyable({ label, text }: { label: string; text: string }) {
  return (
    <div className="grid gap-1">
      <p>{label}</p>
      <div className="flex flex-wrap items-center gap-2">
        <code className="min-w-0 rounded-sm bg-raised px-2 py-1 font-mono text-sm break-all">{text}</code>
        <Button kind="quiet" aria-label={`Copy: ${label}`} onClick={() => void navigator.clipboard?.writeText(text)}>Copy</Button>
      </div>
    </div>
  );
}

function AiApps() {
  const client = useQueryClient();
  const form = useRef<HTMLFormElement>(null);
  const keys = useQuery(keysQuery);
  const refresh = () => Promise.all([client.invalidateQueries({ queryKey: ['keys'] }), client.invalidateQueries({ queryKey: ['audit'] })]);
  const create = useMutation({
    mutationFn: (body: object) => api<{ key: string }>('POST', '/keys', body),
    onSuccess: () => { form.current?.reset(); return refresh(); },
  });
  const remove = useMutation({ mutationFn: (id: string) => api('DELETE', `/keys/${id}`), onSettled: refresh });
  const address = `${window.location.origin}/mcp`;
  return (
    <Panel title="AI apps">
      <div className="grid gap-5 p-5">
        <p className="max-w-prose text-dim">Claude and other AI apps can use Squidfeet through its MCP server at <code className="font-mono text-sm text-ink">{address}</code>. Each app needs its own access key. No key can approve a step, decide about an unclear request or delete a workflow.</p>
        <form ref={form} className="grid max-w-md gap-4" onSubmit={(e) => { e.preventDefault(); create.mutate(Object.fromEntries(new FormData(e.currentTarget))); }}>
          <Field label="Name of the app" name="name" required maxLength={60} placeholder="Claude Code" autoComplete="off" error={fieldError(create.error, 'name')} />
          <fieldset className="grid gap-2">
            <legend className="mb-1.5 font-medium">It may</legend>
            {(Object.keys(LEVELS) as Level[]).map((level) => (
              <label key={level} className="flex items-baseline gap-2.5">
                <input type="radio" name="level" value={level} defaultChecked={level === 'read'} className="accent-accent" />
                <span>{LEVELS[level][0]} <span className="text-sm text-dim">{LEVELS[level][1]}</span></span>
              </label>
            ))}
          </fieldset>
          {formError(create.error)}
          <Button type="submit" className="justify-self-start" disabled={create.isPending}>{create.isPending ? 'Creating…' : 'Create access key'}</Button>
        </form>
        {create.isSuccess && (
          <Notice tone="ok">
            <div className="grid gap-3 text-ink">
              <Copyable label="Your key. It is shown only now." text={create.data.key} />
              <Copyable label="For Claude Code, run this in a terminal:" text={`claude mcp add --transport http squidfeet ${address} --header "Authorization: Bearer ${create.data.key}"`} />
            </div>
          </Notice>
        )}
        {formError(remove.error)}
      </div>
      {keys.isError ? <Failed error={keys.error} retry={() => keys.refetch()} /> : !keys.data ? <Loading /> : keys.data.length > 0 && (
        <ul aria-label="Access keys" className="divide-y divide-line border-t border-line">
          {keys.data.map((k) => (
            <li key={k.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
              <div className="min-w-0">
                <p className="break-words">{k.name}</p>
                <p className="text-sm text-dim">{LEVELS[k.level][0]}. {k.lastUsedAt ? `Used ${formatAgo(k.lastUsedAt)}` : 'Never used'}. Created {formatDate(k.createdAt)}.</p>
              </div>
              <Button kind="danger" aria-label={`Delete the key ${k.name}`} disabled={remove.isPending} onClick={() => { if (window.confirm(`Delete the key “${k.name}”? The app that uses it loses access at once.`)) remove.mutate(k.id); }}>Delete key</Button>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

export function Settings() {
  return (
    <div className="grid gap-6">
      <h1 className="text-2xl font-semibold">Settings</h1>
      <Profile />
      <Password />
      <AiApps />
      <Sessions />
    </div>
  );
}
