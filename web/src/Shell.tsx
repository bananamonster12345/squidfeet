import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link, Outlet, useLocation } from '@tanstack/react-router';
import { api, bootstrapQuery, statusQuery } from './api.ts';
import { formatAgo } from './format.ts';
import { Login, Setup } from './pages/Gate.tsx';
import { Button, Failed, Loading, Notice, StateMark } from './ui.tsx';

/** Only pages that work are listed here. */
const NAV = [['/', 'Overview'], ['/workflows', 'Workflows'], ['/runs', 'Runs'], ['/credentials', 'Credentials'], ['/activity', 'Activity'], ['/settings', 'Settings']] as const;

/** Always visible, like the annunciator row of a control panel. */
function StatusBar() {
  const status = useQuery(statusQuery);
  const show = (id: string) => status.data?.checks.find((c) => c.id === id);
  const database = show('database'), backup = show('backup');
  return (
    <footer className="flex flex-wrap items-center gap-x-6 gap-y-1 border-t border-line bg-panel px-5 py-2 text-sm">
      {status.isError ? <span className="text-error">■ Server not answering</span> : (
        <>
          {database && <span className="flex gap-2"><StateMark state={database.state} label={false} />Database <span className="font-mono">{database.value}</span></span>}
          {backup && <span className="flex gap-2"><StateMark state={backup.state} label={false} />Last backup {/^\d{4}-/.test(backup.value) ? formatAgo(backup.value) : backup.value.toLowerCase()}</span>}
        </>
      )}
      {status.data && <span className="ml-auto text-dim">Version {status.data.version}</span>}
    </footer>
  );
}

/** Pages with a canvas use the whole window. */
const FULL = /^\/(workflows|runs)\/[^/]+\/?$/;

export function Shell() {
  const full = FULL.test(useLocation({ select: (l) => l.pathname }));
  const client = useQueryClient();
  const boot = useQuery(bootstrapQuery);
  const logout = useMutation({
    mutationFn: () => api('POST', '/auth/logout'),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['bootstrap'] });
      client.removeQueries({ predicate: (q) => q.queryKey[0] !== 'bootstrap' });
    },
  });

  if (boot.isPending) return <Loading />;
  if (!boot.data) return <Failed error={boot.error!} retry={() => boot.refetch()} />;
  if (boot.data.needsSetup) return <Setup />;
  if (!boot.data.user) return <Login />;

  return (
    <div className={`grid min-h-dvh grid-rows-[auto_1fr_auto] md:grid-cols-[13rem_1fr] md:grid-rows-[1fr_auto] ${full ? 'md:h-dvh' : ''}`}>
      <header className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line bg-panel p-3 md:flex-col md:items-stretch md:border-r md:border-b-0 md:p-4">
        <p className="flex items-center gap-2.5 font-semibold md:mb-5"><img src="/mark.svg" alt="" className="size-5" />Squidfeet</p>
        <nav aria-label="Main" className="order-last flex w-full flex-wrap gap-1 md:order-none md:flex-col">
          {NAV.map(([to, label]) => (
            <Link key={to} to={to} className="rounded-sm px-3 py-2 text-dim transition-colors hover:text-ink aria-[current=page]:bg-raised aria-[current=page]:font-medium aria-[current=page]:text-ink">{label}</Link>
          ))}
        </nav>
        <div className="ml-auto flex items-center gap-3 md:mt-auto md:ml-0 md:grid">
          <span className="max-w-40 truncate text-dim">{boot.data.user.displayName}</span>
          <Button kind="quiet" disabled={logout.isPending} onClick={() => logout.mutate()}>Sign out</Button>
        </div>
      </header>
      <main className={full ? 'min-h-0 min-w-0' : 'min-w-0 p-5 md:p-8'}>
        <div className={full ? 'h-full' : 'mx-auto max-w-4xl'}>
          {logout.error && <Notice>{logout.error.message}</Notice>}
          <Outlet />
        </div>
      </main>
      <div className="md:col-span-2"><StatusBar /></div>
    </div>
  );
}
