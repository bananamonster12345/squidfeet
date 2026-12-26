import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link, useParams } from '@tanstack/react-router';
import { useMemo, useState, type ReactNode } from 'react';
import { api } from '../api.ts';
import { Canvas, Icon, toFlowEdge, toFlowNode } from '../Canvas.tsx';
import { formatDate, formatSpan } from '../format.ts';
import { Button, Failed, Loading, Notice, StatusMark } from '../ui.tsx';
import { STARTED } from './Runs.tsx';
import { Replay } from '../Replay.tsx';
import { descendants, repeatedBy, shownStatus, TYPES, type Attempt, type Item, type RunDetail, type SentRequest, type StepRow } from '../workflow.ts';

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

const Items = ({ items }: { items: Item[] }) => (
  <section>
    <h3 className="mb-1.5 font-medium">Items</h3>
    <ol className="max-h-72 divide-y divide-line overflow-y-auto border-y border-line">
      {items.map((i) => (
        <li key={i.run}><Link to="/runs/$id" params={{ id: i.run }} className="flex items-center justify-between gap-3 px-1 py-2 hover:bg-raised"><span className="text-accent">Item {i.index + 1}</span><StatusMark status={i.status} /></Link></li>
      ))}
    </ol>
  </section>
);

function Details({ run, step, attempts, items }: { run: string; step: StepRow | undefined; attempts: Attempt[]; items: Item[] }) {
  if (!step) return <p className="text-dim">The run has not reached this step.</p>;
  if (step.status === 'skipped') return <p className="text-dim">The run took another branch, so this step did not run.</p>;
  const open = step.status === 'waiting';
  return (
    <>
      {step.reused && <p className="text-dim">This result was taken over from the earlier run.</p>}
      {items.length > 0 && <Items items={items} />}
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
  // An item links to the run above it. Each run starts with its own choices.
  return <Shown key={id} id={id} />;
}

function Shown({ id }: { id: string }) {
  const query = useQuery({
    queryKey: ['run', id],
    queryFn: () => api<RunDetail>('GET', `/runs/${id}`),
    refetchInterval: (q) => (q.state.data?.run.finishedAt ? false : 1000),
  });
  const [chosen, choose] = useState<string | null | undefined>();
  const [again, setAgain] = useState<{ from: string | null } | null>(null);
  const data = query.data;

  // Until the reader chooses a step, the one that needs attention is open.
  const urgent = data?.steps.find((s) => s.status === 'failed' || s.status === 'uncertain' || (s.status === 'waiting' && s.contentHash))?.nodeId
    ?? data?.items.find((i) => i.status === 'waiting')?.nodeId ?? null;
  const selected = chosen === undefined ? urgent : chosen;
  const shown = (nodeId: string) => { const s = data?.steps.find((x) => x.nodeId === nodeId); return s && shownStatus(s); };
  // An item goes only through the steps that its loop repeats.
  const loop = data?.run.parentNode ?? null;
  const repeated = useMemo(() => (data ? repeatedBy(data.definition, loop) : new Map<string, string>()), [data, loop]);
  const visible = useMemo(() => {
    const inside = data && loop && descendants(loop, data.definition.edges, 'each');
    return data?.definition.nodes.filter((n) => !inside || inside.has(n.id) || n.id === loop) ?? [];
  }, [data, loop]);
  const nodes = useMemo(() => visible.map((n) => {
    const node = toFlowNode(n);
    return { ...node, selected: n.id === selected, data: { ...node.data, readOnly: true, status: shown(n.id), repeated: repeated.has(n.id) } };
  }), [visible, selected]);
  const edges = useMemo(() => data?.definition.edges.filter((e) => [e.from, e.to].every((end) => visible.some((n) => n.id === end)) && !(e.from === loop && e.output !== 'each')).map((e) => {
    const taken = e.output === 'each' ? e.from === loop || data.items.some((i) => i.nodeId === e.from) : data.steps.some((s) => s.nodeId === e.from && s.status === 'succeeded' && s.outputName === e.output);
    return { ...toFlowEdge(e), className: taken ? 'taken' : 'idle' };
  }), [data, visible]);

  const stop = useMutation({ mutationFn: () => api('POST', `/runs/${id}/stop`), onSettled: () => query.refetch() });

  if (query.isPending) return <Loading />;
  if (!data) return <Failed error={query.error!} retry={() => query.refetch()} />;
  const { run, definition, steps, attempts, items } = data;
  const nameOf = (nodeId: string | null) => definition.nodes.find((n) => n.id === nodeId)?.name ?? nodeId;
  const canRepeat = run.finishedAt !== null && !run.parentId;
  const node = definition.nodes.find((n) => n.id === selected);
  const row = (nodeId: string) => steps.find((s) => s.nodeId === nodeId);
  let panel: ReactNode;
  if (again) {
    panel = <Replay key={again.from} run={run.id} definition={definition} from={again.from} close={() => setAgain(null)} />;
  } else if (node) {
    const step = row(node.id);
    const around = repeated.get(node.id);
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
        {node.id === loop ? <p>This run is item {run.itemIndex! + 1} of this loop. <Link to="/runs/$id" params={{ id: run.parentId! }} className="text-accent hover:underline">Open the run above it</Link> to see all items.</p>
          : around ? (
            <>
              <p>The loop “{nameOf(around)}” runs this step once for each item.</p>
              {items.some((i) => i.nodeId === around) ? <Items items={items.filter((i) => i.nodeId === around)} /> : <p className="text-dim">No item has started.</p>}
            </>
          ) : <Details key={node.id} run={run.id} step={step} attempts={attempts.filter((a) => a.nodeId === node.id)} items={items.filter((i) => i.nodeId === node.id)} />}
        {canRepeat && !around && step && step.status !== 'skipped' && <div><Button kind="quiet" onClick={() => setAgain({ from: node.id })}>Run again from here</Button></div>}
      </>
    );
  } else {
    const position = (nodeId: string) => { const i = steps.findIndex((s) => s.nodeId === nodeId); return i < 0 ? steps.length : i; };
    panel = (
      <>
        <h2 className="text-lg font-semibold">Steps</h2>
        <ul className="divide-y divide-line border-y border-line">
          {[...visible].sort((a, b) => position(a.id) - position(b.id)).map((n) => {
            const step = row(n.id);
            return (
              <li key={n.id}>
                <button type="button" onClick={() => choose(n.id)} className="flex w-full items-center justify-between gap-3 px-1 py-2.5 text-left hover:bg-raised">
                  <span className="flex min-w-0 items-center gap-2"><Icon type={n.type} /><span className="truncate">{n.name}</span></span>
                  {step ? <StatusMark status={shownStatus(step)} /> : <span className="text-dim">{n.id === loop ? 'This item' : repeated.has(n.id) ? 'For each item' : 'Not reached'}</span>}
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
        {run.parentId && <Link to="/runs/$id" params={{ id: run.parentId }} className="text-accent hover:underline">Item {run.itemIndex! + 1} of “{nameOf(run.parentNode)}”, go up</Link>}
        {run.replayOf && <Link to="/runs/$id" params={{ id: run.replayOf }} className="text-accent hover:underline">Earlier run</Link>}
        <Link to="/workflows/$id" params={{ id: run.workflowId }} className="ml-auto text-accent hover:underline">Edit workflow</Link>
        {!run.finishedAt && <Button kind="danger" disabled={stop.isPending} onClick={() => stop.mutate()}>{run.parentId ? 'Stop item' : 'Stop run'}</Button>}
        {canRepeat && <Button kind="quiet" onClick={() => setAgain({ from: null })}>Run again</Button>}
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
