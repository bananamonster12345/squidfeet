import { useMutation } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { useState } from 'react';
import { api } from './api.ts';
import { Button, Notice } from './ui.tsx';
import { descendants, type Definition, type StepNode } from './workflow.ts';

const sendsOnce = (n: StepNode) => (n.type === 'mcp' || (n.type === 'http' && ['POST', 'PATCH'].includes(n.config.method))) && !n.config.repeatable;

/** Asks before a run is repeated, because its steps really happen again. */
export function Replay({ run, definition, from, close }: { run: string; definition: Definition; from: string | null; close: () => void }) {
  const navigate = useNavigate();
  const [current, setCurrent] = useState(false);
  const start = useMutation({
    mutationFn: () => api<{ id: string }>('POST', `/runs/${run}/replay`, { from, current }),
    onSuccess: ({ id }) => { close(); void navigate({ to: '/runs/$id', params: { id } }); },
  });
  const again = from === null ? definition.nodes : definition.nodes.filter((n) => n.id === from || descendants(from, definition.edges).has(n.id));
  const risky = again.filter(sendsOnce).map((n) => `“${n.name}”`);
  const name = definition.nodes.find((n) => n.id === from)?.name;
  return (
    <section aria-label="Run again" className="grid gap-3 rounded-md border border-accent/60 p-4">
      <h2 className="text-lg font-semibold">{from === null ? 'Run everything again?' : `Run again from “${name}”?`}</h2>
      <p>{from === null ? 'This starts a new run with the same data.' : 'This starts a new run. The steps that do not depend on this one keep their recorded results.'} Approvals are asked again.</p>
      {risky.length > 0 && <p className="text-warning">{risky.join(', ')} may send a second time what the other service has already received.</p>}
      <label className="flex gap-2.5">
        <input type="checkbox" className="mt-1 size-4 shrink-0 accent-accent" checked={current} onChange={(e) => setCurrent(e.target.checked)} />
        <span>Use the workflow as it is saved now<span className="block text-sm text-dim">Choose this after you have corrected a step. Otherwise the version of this run is used.</span></span>
      </label>
      {start.error && <Notice>{start.error.message}</Notice>}
      <div className="flex gap-3">
        <Button disabled={start.isPending} onClick={() => start.mutate()}>Start the new run</Button>
        <Button kind="quiet" onClick={close}>Cancel</Button>
      </div>
    </section>
  );
}
