import '@fontsource/ibm-plex-mono/latin-400.css';
import '@fontsource/ibm-plex-sans/latin-400.css';
import '@fontsource/ibm-plex-sans/latin-500.css';
import '@fontsource/ibm-plex-sans/latin-600.css';
import './styles.css';
import { QueryCache, QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { createRootRoute, createRoute, createRouter, Link, RouterProvider } from '@tanstack/react-router';
import { createRoot } from 'react-dom/client';
import { ApiError } from './api.ts';
import { Activity } from './pages/Activity.tsx';
import { Overview } from './pages/Overview.tsx';
import { Settings } from './pages/Settings.tsx';
import { Shell } from './Shell.tsx';

const client: QueryClient = new QueryClient({
  // A session that ended elsewhere returns 401. Asking again who is signed in shows the login page.
  queryCache: new QueryCache({
    onError: (err) => { if (err instanceof ApiError && err.status === 401) void client.invalidateQueries({ queryKey: ['bootstrap'] }); },
  }),
  defaultOptions: { queries: { retry: (n, err) => n < 2 && !(err instanceof ApiError && err.status >= 400 && err.status < 500) } },
});

const root = createRootRoute({
  component: Shell,
  notFoundComponent: () => (
    <div className="grid gap-2">
      <h1 className="text-2xl font-semibold">Page not found</h1>
      <p className="text-dim">Nothing exists at this address. <Link to="/" className="text-accent hover:underline">Go to the overview</Link></p>
    </div>
  ),
});
const page = (path: string, component: () => React.ReactNode) => createRoute({ getParentRoute: () => root, path, component });
const router = createRouter({ routeTree: root.addChildren([page('/', Overview), page('/activity', Activity), page('/settings', Settings)]) });

createRoot(document.getElementById('root')!).render(
  <QueryClientProvider client={client}><RouterProvider router={router} /></QueryClientProvider>,
);
