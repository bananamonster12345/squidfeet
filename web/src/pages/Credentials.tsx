import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { useState } from 'react';
import { api, credentialsQuery, type Credential, type CredentialKind } from '../api.ts';
import { formatAgo } from '../format.ts';
import { Button, Failed, Field, fieldError, formError, Loading, Notice, Panel } from '../ui.tsx';

/** What the service calls it, and the label and example of the extra field. */
const KINDS: Record<CredentialKind, { label: string; field?: [label: string, example: string]; secret: string }> = {
  bearer: { label: 'Bearer token', secret: 'Token' },
  header: { label: 'Key in a header', field: ['Name of the header', 'X-Api-Key'], secret: 'Key' },
  query: { label: 'Key in the address', field: ['Name of the parameter', 'api_key'], secret: 'Key' },
  basic: { label: 'User name and password', field: ['User name', ''], secret: 'Password' },
};

function describe(c: Credential) {
  const field = KINDS[c.kind].field;
  return field ? `${KINDS[c.kind].label}, ${field[0].toLowerCase()} “${c.field}”` : KINDS[c.kind].label;
}

/** Creates a credential, or replaces one. The secret is always entered again, because it is never shown. */
function Form({ current, done }: { current?: Credential; done: () => void }) {
  const client = useQueryClient();
  const [kind, setKind] = useState<CredentialKind>(current?.kind ?? 'bearer');
  const save = useMutation({
    mutationFn: (body: object) => (current ? api('PUT', `/credentials/${current.id}`, body) : api('POST', '/credentials', body)),
    onSuccess: async () => {
      await Promise.all([client.invalidateQueries({ queryKey: ['credentials'] }), client.invalidateQueries({ queryKey: ['audit'] })]);
      done();
    },
  });
  const { field, secret } = KINDS[kind];
  return (
    <form className="grid max-w-md gap-4 p-5" autoComplete="off" onSubmit={(e) => { e.preventDefault(); save.mutate({ field: '', ...Object.fromEntries(new FormData(e.currentTarget)) }); }}>
      <Field label="Name" name="name" required maxLength={60} placeholder="Job search API" defaultValue={current?.name} error={fieldError(save.error, 'name')} />
      <label className="grid gap-1.5">
        <span className="font-medium">How the service expects it</span>
        <select name="kind" className="min-h-10 rounded-md border border-field bg-ground px-3" value={kind} onChange={(e) => setKind(e.target.value as CredentialKind)}>
          {(Object.keys(KINDS) as CredentialKind[]).map((k) => <option key={k} value={k}>{KINDS[k].label}</option>)}
        </select>
      </label>
      {field && <Field key={kind} label={field[0]} name="field" required placeholder={field[1]} spellCheck={false} autoComplete="off" defaultValue={current?.kind === kind ? current.field : ''} error={fieldError(save.error, 'field')} />}
      <Field label={secret} name="secret" type="password" required autoComplete="new-password" error={fieldError(save.error, 'secret')}
        hint={current ? 'Enter it again. Squidfeet never shows a stored secret, not even to you.' : 'It is stored encrypted and never shown again.'} />
      <Field label="Only for these hosts" name="hosts" required placeholder="api.example.com" spellCheck={false} defaultValue={current?.hosts.join(', ')} error={fieldError(save.error, 'hosts')}
        hint="Separate several with commas. The secret is never sent to any other host." />
      {formError(save.error)}
      <div className="flex gap-3">
        <Button type="submit" disabled={save.isPending}>{save.isPending ? 'Saving…' : current ? 'Replace credential' : 'Store credential'}</Button>
        <Button kind="quiet" onClick={done}>Cancel</Button>
      </div>
    </form>
  );
}

function Entry({ credential: c }: { credential: Credential }) {
  const client = useQueryClient();
  const [editing, setEditing] = useState(false);
  const refresh = () => Promise.all([client.invalidateQueries({ queryKey: ['credentials'] }), client.invalidateQueries({ queryKey: ['audit'] })]);
  const remove = useMutation({ mutationFn: () => api('DELETE', `/credentials/${c.id}`), onSettled: refresh });
  const disallow = useMutation({ mutationFn: (workflow: string) => api('DELETE', `/credentials/${c.id}/workflows/${workflow}`), onSettled: refresh });
  if (editing) return <li><Form current={c} done={() => setEditing(false)} /></li>;
  return (
    <li className="grid gap-3 px-5 py-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h3 className="font-medium break-words">{c.name}</h3>
          <p className="text-sm break-words text-dim">{describe(c)}. {c.lastUsedAt ? `Used ${formatAgo(c.lastUsedAt)}` : 'Never used'}.</p>
          <p className="text-sm break-words text-dim">Only for <span className="font-mono">{c.hosts.join(', ')}</span></p>
        </div>
        <div className="flex gap-2">
          <Button kind="quiet" aria-label={`Replace ${c.name}`} onClick={() => setEditing(true)}>Replace</Button>
          <Button kind="danger" aria-label={`Delete ${c.name}`} disabled={remove.isPending} onClick={() => { if (window.confirm(`Delete the credential “${c.name}”? Steps that use it will fail.`)) remove.mutate(); }}>Delete</Button>
        </div>
      </div>
      {!c.readable && <Notice>This was stored with another master key, so it cannot be used. Restore that key, or replace the credential.</Notice>}
      {c.workflows.length > 0 ? (
        <ul aria-label={`Workflows that may use ${c.name}`} className="flex flex-wrap items-center gap-2">
          <li className="text-sm text-dim">Allowed in</li>
          {c.workflows.map((w) => (
            <li key={w.id} className="flex items-center gap-2 rounded-md border border-line py-1 pr-1 pl-3">
              <Link to="/workflows/$id" params={{ id: w.id }} className="text-accent hover:underline">{w.name}</Link>
              <Button kind="quiet" aria-label={`Stop ${w.name} from using ${c.name}`} disabled={disallow.isPending} onClick={() => disallow.mutate(w.id)}>×</Button>
            </li>
          ))}
        </ul>
      ) : <p className="text-sm text-dim">No workflow may use it yet. Choose it in an HTTP step, then allow it there.</p>}
      {formError(remove.error ?? disallow.error)}
    </li>
  );
}

export function Credentials() {
  const credentials = useQuery(credentialsQuery);
  const [adding, setAdding] = useState(false);
  const add = <Button onClick={() => setAdding(true)}>Add credential</Button>;
  return (
    <div className="grid gap-6">
      <div>
        <h1 className="text-2xl font-semibold">Credentials</h1>
        <p className="mt-1 max-w-prose text-dim">Keys and passwords for the services that your workflows call. Each one works only for its hosts, and only in workflows that you allow.</p>
      </div>
      {adding && <Panel title="New credential"><Form done={() => setAdding(false)} /></Panel>}
      <Panel title="Stored credentials" aside={!adding && !!credentials.data?.length && add}>
        {credentials.isError ? <Failed error={credentials.error} retry={() => credentials.refetch()} /> : !credentials.data ? <Loading /> : credentials.data.length > 0 ? (
          <ul className="divide-y divide-line">{credentials.data.map((c) => <Entry key={c.id} credential={c} />)}</ul>
        ) : (
          <div className="grid justify-items-start gap-3 p-5">
            <p>No credentials yet.</p>
            {!adding && add}
          </div>
        )}
      </Panel>
      <p className="max-w-prose text-sm text-dim">A backup holds these secrets only in encrypted form. To read them on another computer, you also need the master key. Show it with <code className="font-mono text-ink">docker compose exec app /squidfeet show-master-key</code> and keep it in a password manager.</p>
    </div>
  );
}
