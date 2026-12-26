import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { api, credentialsQuery } from './api.ts';
import { Button, Notice } from './ui.tsx';

/** An imported workflow has the name of a credential that was not found here. */
const isId = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;

/** Chooses the credential of a step. The permission is a separate, visible decision. */
export function CredentialInput({ workflow, value, onChange }: { workflow: string; value: string | undefined; onChange: (value: string | undefined) => void }) {
  const client = useQueryClient();
  const credentials = useQuery(credentialsQuery);
  const allow = useMutation({
    mutationFn: (id: string) => api('PUT', `/credentials/${id}/workflows/${workflow}`),
    onSettled: () => Promise.all([client.invalidateQueries({ queryKey: ['credentials'] }), client.invalidateQueries({ queryKey: ['audit'] })]),
  });
  const list = credentials.data;
  const chosen = list?.find((c) => c.id === value);
  return (
    <div className="grid gap-2">
      <label className="grid gap-1.5">
        <span className="font-medium">Credential</span>
        <select className="min-h-10 rounded-md border border-field bg-ground px-3" value={value ?? ''} disabled={!list} onChange={(e) => onChange(e.target.value || undefined)}>
          <option value="">None</option>
          {value && !chosen && <option value={value}>{!list ? 'Loading…' : isId.test(value) ? 'Deleted credential' : `${value} (not stored here)`}</option>}
          {list?.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
        </select>
      </label>
      {list && value && !chosen && !isId.test(value) && <p className="text-warning">This step needs the credential “{value}”. Store it, then choose it here.</p>}
      {credentials.isError && <Notice>{credentials.error.message}</Notice>}
      {chosen && (chosen.workflows.some((w) => w.id === workflow) ? (
        <p className="text-sm text-dim"><span className="text-ok">● Allowed for this workflow.</span> Sent only to <span className="font-mono">{chosen.hosts.join(', ')}</span>.</p>
      ) : (
        <div className="grid justify-items-start gap-2.5 rounded-md border border-warning/60 p-3">
          <p>This workflow may not use “{chosen.name}” yet. If you allow it, every HTTP step in this workflow can send it to <span className="font-mono text-sm">{chosen.hosts.join(', ')}</span>.</p>
          <Button disabled={allow.isPending} onClick={() => allow.mutate(chosen.id)}>Allow this workflow to use it</Button>
        </div>
      ))}
      {allow.error && <Notice>{allow.error.message}</Notice>}
      <p className="text-sm text-dim">Never type a key into the other fields, because runs show them. Store it under <Link to="/credentials" className="text-accent hover:underline">Credentials</Link>.</p>
    </div>
  );
}
