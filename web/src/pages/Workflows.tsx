import { useMutation, useQuery } from '@tanstack/react-query';
import { Link, useNavigate } from '@tanstack/react-router';
import { useRef } from 'react';
import { api } from '../api.ts';
import { formatAgo, formatDate } from '../format.ts';
import { Button, Failed, Field, fieldError, formError, Loading, Notice, Panel, StatusMark } from '../ui.tsx';
import type { WorkflowSummary } from '../workflow.ts';

export function Workflows() {
  const navigate = useNavigate();
  const list = useQuery({ queryKey: ['workflows'], queryFn: () => api<WorkflowSummary[]>('GET', '/workflows') });
  const create = useMutation({
    mutationFn: (name: string) => api<{ id: string }>('POST', '/workflows', { name }),
    onSuccess: ({ id }) => navigate({ to: '/workflows/$id', params: { id } }),
  });
  const file = useRef<HTMLInputElement>(null);
  const load = useMutation({
    mutationFn: async (chosen: File) => {
      let content: unknown;
      try { content = JSON.parse(await chosen.text()); } catch { throw new Error('This is not a workflow file of Squidfeet.'); }
      return api<{ id: string }>('POST', '/workflows/import', content);
    },
    onSuccess: ({ id }) => navigate({ to: '/workflows/$id', params: { id } }),
  });
  return (
    <div className="grid gap-6">
      <div>
        <h1 className="text-2xl font-semibold">Workflows</h1>
        <p className="mt-1 text-dim">A workflow is a set of connected steps that the server runs for you.</p>
      </div>
      <Panel title="New workflow">
        <form className="grid gap-4 p-5" onSubmit={(e) => { e.preventDefault(); create.mutate(String(new FormData(e.currentTarget).get('name'))); }}>
          {formError(create.error)}
          {load.error && <Notice>{load.error.message}</Notice>}
          <div className="flex flex-wrap items-end gap-3">
            <div className="min-w-56 flex-1"><Field label="Name" name="name" maxLength={100} required error={fieldError(create.error, 'name')} /></div>
            <Button type="submit" className="min-h-10" disabled={create.isPending}>Create workflow</Button>
            <Button kind="quiet" className="min-h-10" disabled={load.isPending} onClick={() => file.current?.click()}>Import a file</Button>
            <input ref={file} type="file" accept=".json,application/json" aria-label="Workflow file" className="hidden" onChange={(e) => { const chosen = e.target.files?.[0]; e.target.value = ''; if (chosen) load.mutate(chosen); }} />
          </div>
        </form>
      </Panel>
      <Panel title="Your workflows">
        {list.isPending ? <Loading /> : !list.data ? <Failed error={list.error!} retry={() => list.refetch()} /> : !list.data.length ? (
          <p className="p-5 text-dim">No workflows yet. Give the first one a name above. It opens on the canvas with a start step.</p>
        ) : (
          <ul className="divide-y divide-line">
            {list.data.map((w) => (
              <li key={w.id} className="grid items-baseline gap-x-6 gap-y-1 px-5 py-3 sm:grid-cols-[1fr_16rem_11rem]">
                <Link to="/workflows/$id" params={{ id: w.id }} className="min-w-0 font-medium break-words text-accent hover:underline">{w.name}</Link>
                {w.active ? <span><span className="text-ok">On</span>{w.nextRunAt && <span className="text-dim">, next {formatDate(w.nextRunAt)}</span>}</span> : <span className="text-dim">Changed {formatAgo(w.updatedAt)}</span>}
                {w.lastRunStatus ? <span><StatusMark status={w.lastRunStatus} /> <span className="text-dim">{formatAgo(w.lastRunAt!)}</span></span> : <span className="text-dim">Never run</span>}
              </li>
            ))}
          </ul>
        )}
      </Panel>
    </div>
  );
}
