import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useRef } from 'react';
import { api, bootstrapQuery, sessionsQuery } from '../api.ts';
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
        <Field label="New password" name="newPassword" type="password" required autoComplete="new-password" hint="At least 12 characters. Your other sessions will be signed out." error={fieldError(change.error, 'newPassword')} />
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

export function Settings() {
  return (
    <div className="grid gap-6">
      <h1 className="text-2xl font-semibold">Settings</h1>
      <Profile />
      <Password />
      <Sessions />
    </div>
  );
}
