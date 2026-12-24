import { useQuery } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { statusQuery } from '../api.ts';
import { formatDuration, formatValue } from '../format.ts';
import { Button, Failed, Loading, Panel, StateMark } from '../ui.tsx';
import { Events, useAudit } from './Activity.tsx';

export function Overview() {
  const status = useQuery(statusQuery);
  const audit = useAudit();
  const bad = status.data?.checks.filter((c) => c.state !== 'ok').length ?? 0;
  const headline = status.isError ? 'The server cannot be checked' : !status.data ? 'Checking the server' : bad ? `${bad} ${bad === 1 ? 'check needs' : 'checks need'} attention` : 'All checks pass';

  return (
    <div className="grid gap-6">
      <div>
        <h1 className="text-2xl font-semibold">{headline}</h1>
        {status.data && <p className="mt-1 text-dim">Running for {formatDuration(status.data.uptimeSeconds)}, version {status.data.version}</p>}
      </div>
      <Panel title="Server checks" aside={<Button kind="quiet" disabled={status.isFetching} onClick={() => status.refetch()}>{status.isFetching ? 'Checking…' : 'Check now'}</Button>}>
        {status.isError ? <Failed error={status.error} retry={() => status.refetch()} /> : !status.data ? <Loading /> : (
          <ul className="divide-y divide-line">
            {status.data.checks.map((c) => (
              <li key={c.id} className="grid items-baseline gap-x-6 gap-y-1 px-5 py-3 sm:grid-cols-[7rem_15rem_1fr]">
                <StateMark state={c.state} />
                <span>{c.label}</span>
                <span className="min-w-0">
                  <span className="font-mono text-sm">{formatValue(c.value)}</span>
                  {c.note && <span className="block text-sm break-words text-dim">{c.note}</span>}
                </span>
              </li>
            ))}
          </ul>
        )}
      </Panel>
      <Panel title="Recent activity" aside={<Link to="/activity" className="text-accent hover:underline">All activity</Link>}>
        {audit.isError ? <Failed error={audit.error} retry={() => audit.refetch()} /> : !audit.data ? <Loading /> : <Events events={audit.data.pages[0]!.events.slice(0, 5)} />}
      </Panel>
    </div>
  );
}
