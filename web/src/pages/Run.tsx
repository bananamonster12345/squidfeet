import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link, useParams } from '@tanstack/react-router';
import { useMemo, useState, type ReactNode } from 'react';
import { api } from '../api.ts';
import { Canvas, Icon, toFlowEdge, toFlowNode } from '../Canvas.tsx';
import { formatDate, formatSpan } from '../format.ts';
import { Button, Failed, Loading, Notice, StatusMark } from '../ui.tsx';
import { STARTED } from './Runs.tsx';
import { shownStatus, TYPES, type Attempt, type RunDetail, type SentRequest, type StepRow } from '../workflow.ts';

const OUTCOMES = { completed: 'Completed', failed: 'Failed', interrupted: 'Interrupted, the server stopped', uncertain: 'Unclear', cancelled: 'Stopped' };

function Data({ title, value }: { title: string; value: unknown }) {
  return (
    <section>
      <h3 className="mb-1.5 font-medium">{title}</h3>
      <pre tabIndex={0} aria-label={title} className="max-h-72 overflow-auto rounded-md border border-line bg-ground p-3 font-mono text-[13px] leading-relaxed">{JSON.stringify(value, null, 2)}</pre>
    </section>
  );
}

function Decide({ run, step }: { run: string; step: StepRow }) {
  const client = useQueryClient();
  const decide = useMutation({
    mutationFn: (approve: boolean) => api('POST', `/runs/${run}/steps/${step.nodeId}/decision`, { approve, contentHash: step.contentHash }),
    onSettled: () => client.invalidateQueries({ queryKey: ['run', run] }),
  });
  return (
    <section className="grid gap-3 rounded-md border border-warning/60 p-4">
      <h3 className="font-medium text-warning">Your decision is needed</h3>
      <p className="break-words whitespace-pre-wrap">{step.question}</p>
      <Data title="Data that continues" value={step.output} />
      <p className="text-sm text-dim">You decide on exactly this content. If it changes before you answer, the answer is refused.</p>
      {decide.error && <Notice>{decide.error.message}</Notice>}
      <div className="flex gap-3">
        <Button disabled={decide.isPending} onClick={() => decide.mutate(true)}>Approve</Button>
        <Button kind="danger" disabled={decide.isPending} onClick={() => decide.mutate(false)}>Reject</Button>
      </div>
    </section>
  );
}

function DecideUncertain({ run, step }: { run: string; step: StepRow }) {
  const client = useQueryClient();
  const decide = useMutation({
    mutationFn: (sendAgain: boolean) => api('POST', `/runs/${run}/steps/${step.nodeId}/uncertain`, { sendAgain }),
    onSettled: () => client.invalidateQueries({ queryKey: ['run', run] }),
  });
  return (
    <section className="grid gap-3 rounded-md border border-warning/60 p-4">
      <h3 className="font-medium text-warning">Did this request arrive?</h3>
      <p>{step.error}</p>
      <p className="text-dim">Sending it twice could do harm, so Squidfeet does not repeat it by itself. Check the other service, then choose. If it arrived, the run continues without its answer.</p>
      {decide.error && <Notice>{decide.error.message}</Notice>}
      <div className="flex flex-wrap gap-3">
        <Button disabled={decide.isPending} onClick={() => decide.mutate(false)}>It arrived</Button>
        <Button kind="quiet" disabled={decide.isPending} onClick={() => decide.mutate(true)}>Send it again</Button>
      </div>
    </section>
  );
}

/** Exactly what left the server, except for the secret. */
function Sent({ request }: { request: SentRequest }) {
  return (
    <details className="mt-1 text-ink">
      <summary className="cursor-pointer font-mono text-[13px] break-all">{request.tool ? `${request.tool}, ` : `${request.method} `}{request.url}</summary>
      <div className="mt-1.5 grid gap-1 rounded-md border border-line bg-ground p-3 font-mono text-[13px]">
        {request.credential && <p className="font-sans text-sm text-dim">With the credential “{request.credential}”</p>}
        {request.headers.map((h, i) => <p key={i} className="break-all">{h.name}: {h.value}</p>)}
        {request.body !== null && <pre tabIndex={0} aria-label="Body" className="max-h-48 overflow-auto whitespace-pre-wrap">{request.body}</pre>}
        {!request.credential && !request.headers.length && request.body === null && <p className="font-sans text-sm text-dim">Without credential, headers or body.</p>}
      </div>
    </details>
  );
}

function Details({ run, step, attempts }: { run: string; step: StepRow | undefined; attempts: Attempt[] }) {
  if (!step) return <p className="text-dim">The run has not reached this step.</p>;
  if (step.status === 'skipped') return <p className="text-dim">The run took another branch, so this step did not run.</p>;
  const open = step.status === 'waiting';
  return (
    <>
      {open && step.contentHash && <Decide run={run} step={step} />}
      {open && !step.contentHash && step.runAt && <p>Continues on {formatDate(step.runAt)}.</p>}
      {step.status === 'uncertain' && <DecideUncertain run={run} step={step} />}
      {step.status === 'queued' && step.error && step.runAt && <p>Tries again on {formatDate(step.runAt)}.</p>}
      {step.error && step.status !== 'uncertain' && <Notice>{step.error}</Notice>}
      {step.outputName && step.outputName !== 'main' && <p>Continued on <strong>{step.outputName}</strong>{step.decidedBy && `, decided by ${step.decidedBy}`}.</p>}
      {!open && step.question && <p className="break-words whitespace-pre-wrap text-dim">{step.question}</p>}
      {step.status === 'succeeded' && <Data title="Output" value={step.output} />}
      {attempts.some((a) => a.outcome !== null) && step.input !== null && <Data title="Input" value={step.input} />}
      {attempts.length > 0 && (
        <section>
          <h3 className="mb-1.5 font-medium">Attempts</h3>
          <ol className="grid gap-1 text-dim">
            {attempts.map((a) => <li key={a.attempt}>{a.attempt}. {a.outcome ? OUTCOMES[a.outcome] : 'Running'}, {formatDate(a.startedAt)}{a.finishedAt && `, ${formatSpan(a.startedAt, a.finishedAt)}`}{a.error && <span className="block break-words text-error">{a.error}</span>}{a.request && <Sent request={a.request} />}</li>)}
          </ol>
        </section>
      )}
    </>
  );
}

export function RunView() {
  const { id } = useParams({ strict: false }) as { id: string };
  const query = useQuery({
    queryKey: ['run', id],
    queryFn: () => api<RunDetail>('GET', `/runs/${id}`),
    refetchInterval: (q) => (q.state.data?.run.finishedAt ? false : 1000),
  });
  const [chosen, choose] = useState<string | null | undefined>();
  const data = query.data;

  // Until the reader chooses a step, the one that needs attention is open.
  const urgent = data?.steps.find((s) => s.status === 'failed' || s.status === 'uncertain' || (s.status === 'waiting' && s.contentHash))?.nodeId ?? null;
  const selected = chosen === undefined ? urgent : chosen;
  const shown = (nodeId: string) => { const s = data?.steps.find((x) => x.nodeId === nodeId); return s && shownStatus(s); };
  const nodes = useMemo(() => data?.definition.nodes.map((n) => {
    const node = toFlowNode(n);
    return { ...node, selected: n.id === selected, data: { ...node.data, readOnly: true, status: shown(n.id) } };
  }), [data, selected]);
  const edges = useMemo(() => data?.definition.edges.map((e) => {
    const taken = data.steps.some((s) => s.nodeId === e.from && s.status === 'succeeded' && s.outputName === e.output);
    return { ...toFlowEdge(e), className: taken ? 'taken' : 'idle' };
  }), [data]);

  const stop = useMutation({ mutationFn: () => api('POST', `/runs/${id}/stop`), onSettled: () => query.refetch() });

  if (query.isPending) return <Loading />;
  if (!data) return <Failed error={query.error!} retry={() => query.refetch()} />;
  const { run, definition, steps, attempts } = data;
  const node = definition.nodes.find((n) => n.id === selected);
  const row = (nodeId: string) => steps.find((s) => s.nodeId === nodeId);
  let panel: ReactNode;
  if (node) {
    const step = row(node.id);
    panel = (
      <>
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <h2 className="flex items-center gap-2 text-lg font-semibold"><span className="text-accent"><Icon type={node.type} /></span><span className="min-w-0 break-words">{node.name}</span></h2>
            <p className="text-dim">{TYPES[node.type].label} <code className="font-mono text-sm">{node.id}</code></p>
          </div>
          <Button kind="quiet" onClick={() => choose(null)}>All steps</Button>
        </div>
        {step && <StatusMark status={shownStatus(step)} />}
        <Details key={node.id} run={run.id} step={step} attempts={attempts.filter((a) => a.nodeId === node.id)} />
      </>
    );
  } else {
    const position = (nodeId: string) => { const i = steps.findIndex((s) => s.nodeId === nodeId); return i < 0 ? steps.length : i; };
    panel = (
      <>
        <h2 className="text-lg font-semibold">Steps</h2>
        <ul className="divide-y divide-line border-y border-line">
          {[...definition.nodes].sort((a, b) => position(a.id) - position(b.id)).map((n) => {
            const step = row(n.id);
            return (
              <li key={n.id}>
                <button type="button" onClick={() => choose(n.id)} className="flex w-full items-center justify-between gap-3 px-1 py-2.5 text-left hover:bg-raised">
                  <span className="flex min-w-0 items-center gap-2"><Icon type={n.type} /><span className="truncate">{n.name}</span></span>
                  {step ? <StatusMark status={shownStatus(step)} /> : <span className="text-dim">Not reached</span>}
                </button>
              </li>
            );
          })}
        </ul>
      </>
    );
  }
  return (
    <div className="flex h-full flex-col">
      <header className="flex flex-wrap items-center gap-x-5 gap-y-2 border-b border-line px-5 py-3">
        <h1 className="min-w-0 text-lg font-semibold break-words">{run.workflowName}</h1>
        <StatusMark status={run.status} />
        <span className="text-dim">Version {run.version}, {STARTED[run.trigger]} on {formatDate(run.startedAt)}{run.finishedAt && `, took ${formatSpan(run.startedAt, run.finishedAt)}`}</span>
        <Link to="/workflows/$id" params={{ id: run.workflowId }} className="ml-auto text-accent hover:underline">Edit workflow</Link>
        {!run.finishedAt && <Button kind="danger" disabled={stop.isPending} onClick={() => stop.mutate()}>Stop run</Button>}
      </header>
      {stop.error && <div className="border-b border-line p-3"><Notice>{stop.error.message}</Notice></div>}
      {query.isError && <div className="border-b border-line p-3"><Notice>{query.error.message} This view may be out of date.</Notice></div>}
      <div className="flex min-h-0 flex-1 flex-col md:flex-row">
        <section aria-label="Canvas" className="h-[45dvh] md:h-auto md:min-w-0 md:flex-1">
          <Canvas nodes={nodes} edges={edges} nodesDraggable={false} nodesConnectable={false} edgesFocusable={false} deleteKeyCode={null}
            onNodesChange={(changes) => { for (const c of changes) if (c.type === 'select' && c.selected) choose(c.id); }}
            onPaneClick={() => choose(null)} />
        </section>
        <aside aria-label="Step details" className="grid grid-cols-[minmax(0,1fr)] content-start gap-4 overflow-y-auto border-t border-line bg-panel p-5 md:w-96 md:border-t-0 md:border-l">{panel}</aside>
      </div>
    </div>
  );
}
