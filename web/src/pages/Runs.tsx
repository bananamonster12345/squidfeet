import { useQuery } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { api } from '../api.ts';
import { formatDate, formatSpan } from '../format.ts';
import { Failed, Loading, Panel, StatusMark } from '../ui.tsx';
import type { Run } from '../workflow.ts';

export const STARTED = { manual: 'started by hand', schedule: 'started by schedule', webhook: 'started by webhook', mcp: 'started by an AI app', loop: 'started by a loop', replay: 'run again' };

export function Runs() {
  const runs = useQuery({ queryKey: ['runs'], queryFn: () => api<Run[]>('GET', '/runs'), refetchInterval: 5000 });
  return (
    <div className="grid gap-6">
      <div>
        <h1 className="text-2xl font-semibold">Runs</h1>
        <p className="mt-1 text-dim">The latest 100 runs of all workflows, newest first. “Waiting” means that a delay or an approval is open.</p>
      </div>
      <Panel title="Latest runs">
        {runs.isPending ? <Loading /> : !runs.data ? <Failed error={runs.error!} retry={() => runs.refetch()} /> : !runs.data.length ? (
          <p className="p-5 text-dim">Nothing has run yet. Open a <Link to="/workflows" className="text-accent hover:underline">workflow</Link> and press Run.</p>
        ) : (
          <ul className="divide-y divide-line">
            {runs.data.map((r) => (
              <li key={r.id} className="grid items-baseline gap-x-6 gap-y-1 px-5 py-3 sm:grid-cols-[6rem_1fr_12rem_5rem]">
                <StatusMark status={r.status} />
                <Link to="/runs/$id" params={{ id: r.id }} className="min-w-0 break-words text-accent hover:underline">{r.workflowName} <span className="text-dim">version {r.version}, {STARTED[r.trigger]}</span></Link>
                <time dateTime={r.startedAt} className="text-dim tabular-nums">{formatDate(r.startedAt)}</time>
                <span className="text-dim tabular-nums">{formatSpan(r.startedAt, r.finishedAt)}</span>
              </li>
            ))}
          </ul>
        )}
      </Panel>
    </div>
  );
}
