import { useInfiniteQuery } from '@tanstack/react-query';
import { api, type AuditEvent, type AuditPage } from '../api.ts';
import { formatDate } from '../format.ts';
import { Button, Failed, Loading, Panel } from '../ui.tsx';

const LABELS: Record<string, string> = {
  'owner.created': 'Owner account created',
  'login.succeeded': 'Signed in',
  'login.failed': 'Sign-in failed',
  'login.throttled': 'Sign-in blocked after too many attempts',
  logout: 'Signed out',
  'session.revoked': 'Session ended by the owner',
  'account.updated': 'Name changed',
  'password.changed': 'Password changed',
  'workflow.created': 'Workflow created',
  'workflow.changed': 'Workflow changed',
  'workflow.deleted': 'Workflow deleted',
  'workflow.turned_on': 'Workflow turned on',
  'workflow.turned_off': 'Workflow turned off',
  'webhook.address_changed': 'Webhook address changed',
  'run.stopped': 'Run stopped',
  'step.uncertain_decided': 'Unclear request decided',
  'run.started': 'Run started',
  'approval.decided': 'Approval decided',
  'access_key.created': 'Access key created',
  'access_key.deleted': 'Access key deleted',
  'credential.created': 'Credential stored',
  'credential.changed': 'Credential replaced',
  'credential.deleted': 'Credential deleted',
  'credential.allowed': 'Workflow allowed to use a credential',
  'credential.disallowed': 'Workflow no longer allowed to use a credential',
  'backup.created': 'Backup created',
  'backup.restored': 'Backup restored',
};
const ALERTS = new Set(['login.failed', 'login.throttled']);

export const useAudit = () =>
  useInfiniteQuery({
    queryKey: ['audit'],
    queryFn: ({ pageParam }) => api<AuditPage>('GET', `/audit${pageParam ? `?before=${pageParam}` : ''}`),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
  });

function detail(e: AuditEvent) {
  const d = e.detail;
  return [d.username && `as “${d.username}”`, d.displayName && `to “${d.displayName}”`, d.file, d.name && `“${d.name}”`, d.workflowName && `in “${d.workflowName}”`, d.decision, d.key && `by the AI app “${d.key}”`, d.via && `with the ${d.via}`, d.otherSessionsEnded ? `${d.otherSessionsEnded} other sessions ended` : null]
    .filter(Boolean)
    .join(', ');
}

export function Events({ events }: { events: AuditEvent[] }) {
  return (
    <ol className="divide-y divide-line">
      {events.map((e) => (
        <li key={e.id} className="grid items-baseline gap-x-6 gap-y-0.5 px-5 py-2.5 sm:grid-cols-[12rem_1fr_auto]">
          <time dateTime={e.at} className="text-dim tabular-nums">{formatDate(e.at)}</time>
          <span className="min-w-0 break-words">
            <span className={ALERTS.has(e.action) ? 'text-warning' : ''}>{LABELS[e.action] ?? e.action}</span>
            {detail(e) && <span className="text-dim"> {detail(e)}</span>}
          </span>
          <span className="font-mono text-sm text-dim">{e.ip ?? 'server command'}</span>
        </li>
      ))}
    </ol>
  );
}

export function Activity() {
  const audit = useAudit();
  return (
    <div className="grid gap-6">
      <div>
        <h1 className="text-2xl font-semibold">Activity</h1>
        <p className="mt-1 text-dim">Sign-ins, account changes, runs, approvals and backups on this server, newest first.</p>
      </div>
      <Panel title="Events">
        {audit.isPending ? <Loading /> : audit.isError && !audit.data ? <Failed error={audit.error} retry={() => audit.refetch()} /> : (
          <>
            <Events events={audit.data!.pages.flatMap((p) => p.events)} />
            {audit.isFetchNextPageError && <Failed error={audit.error!} retry={() => audit.fetchNextPage()} />}
            {audit.hasNextPage && !audit.isFetchNextPageError && (
              <div className="border-t border-line p-4">
                <Button kind="quiet" disabled={audit.isFetchingNextPage} onClick={() => audit.fetchNextPage()}>{audit.isFetchingNextPage ? 'Loading…' : 'Show older events'}</Button>
              </div>
            )}
          </>
        )}
      </Panel>
    </div>
  );
}
