import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useBlocker, useNavigate, useParams } from '@tanstack/react-router';
import { useEdgesState, useNodesState, type ReactFlowInstance } from '@xyflow/react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { api, ApiError } from '../api.ts';
import { Canvas, fromFlowEdge, Icon, toFlowEdge, toFlowNode, type CanvasNode } from '../Canvas.tsx';
import { Button, Failed, Field, fieldError, formError, Loading, Notice, TextArea } from '../ui.tsx';
import { ADDABLE, ancestors, emptyKind, freeId, TYPES, type Definition, type Edge, type Kind, type StepType, type Workflow } from '../workflow.ts';

const select = 'min-h-10 rounded-md border border-field bg-ground px-3';

function JsonInput({ value, onChange, onValid }: { value: unknown; onChange: (value: unknown) => void; onValid: (valid: boolean) => void }) {
  const [text, setText] = useState(() => JSON.stringify(value, null, 2));
  const [error, setError] = useState<string | null>(null);
  useEffect(() => () => onValid(true), []);
  return (
    <TextArea label="Input data" rows={8} spellCheck={false} className="font-mono text-[13px]" value={text} error={error}
      hint="JSON. Later steps can read it as “trigger”."
      onChange={(e) => {
        setText(e.target.value);
        try {
          onChange(JSON.parse(e.target.value));
          setError(null); onValid(true);
        } catch {
          setError('This is not valid JSON yet. Correct it before you save.'); onValid(false);
        }
      }} />
  );
}

const UNITS = [['seconds', 1], ['minutes', 60], ['hours', 3600], ['days', 86400]] as const;

function DelayInput({ seconds, onChange }: { seconds: number; onChange: (seconds: number) => void }) {
  const [unit, setUnit] = useState<number>(() => [...UNITS].reverse().find(([, size]) => seconds >= size && seconds % size === 0)?.[1] ?? 1);
  return (
    <div className="flex items-end gap-3">
      <div className="min-w-0 flex-1"><Field label="Wait for" type="number" min={1} step={1} value={seconds ? seconds / unit : ''} onChange={(e) => onChange(Math.max(0, Math.round(Number(e.target.value)) * unit))} /></div>
      <select aria-label="Unit" className={select} value={unit} onChange={(e) => { const next = Number(e.target.value); onChange(Math.round(seconds / unit) * next); setUnit(next); }}>
        {UNITS.map(([name, size]) => <option key={name} value={size}>{name}</option>)}
      </select>
    </div>
  );
}

function Config({ kind, onChange, onValid }: { kind: Kind; onChange: (kind: Kind) => void; onValid: (valid: boolean) => void }) {
  switch (kind.type) {
    case 'manual': return <JsonInput value={kind.config.input} onValid={onValid} onChange={(input) => onChange({ type: 'manual', config: { input } })} />;
    case 'set': {
      const { fields } = kind.config;
      const change = (next: typeof fields) => onChange({ type: 'set', config: { fields: next } });
      return (
        <fieldset className="grid gap-3">
          <legend className="mb-1.5 font-medium">Fields</legend>
          {fields.map((f, i) => (
            <div key={i} className="grid gap-2 rounded-md border border-line p-3">
              <div className="flex gap-2">
                <input aria-label={`Name of field ${i + 1}`} placeholder="name" value={f.name} className={`${select} w-full min-w-0 font-mono text-sm`} onChange={(e) => change(fields.with(i, { ...f, name: e.target.value }))} />
                <Button kind="quiet" aria-label={`Remove field ${i + 1}`} onClick={() => change(fields.toSpliced(i, 1))}>×</Button>
              </div>
              <textarea aria-label={`Value of field ${i + 1}`} placeholder="Text or {{ expression }}" rows={2} spellCheck={false} value={typeof f.value === 'string' ? f.value : JSON.stringify(f.value)} className={`${select} w-full py-2 font-mono text-sm`} onChange={(e) => change(fields.with(i, { ...f, value: e.target.value }))} />
            </div>
          ))}
          <div><Button kind="quiet" onClick={() => change([...fields, { name: '', value: '' }])}>Add field</Button></div>
          <p className="text-sm text-dim">A value that is only {'{{ expression }}'} keeps its type, such as a number or a list. Otherwise the result is text.</p>
        </fieldset>
      );
    }
    case 'condition': return <TextArea label="Test" rows={3} spellCheck={false} className="font-mono text-sm" placeholder="input.salary >= 5000" hint="An expression that is true or false, without {{ }}." value={kind.config.test} onChange={(e) => onChange({ type: 'condition', config: { test: e.target.value } })} />;
    case 'delay': return <DelayInput seconds={kind.config.seconds} onChange={(seconds) => onChange({ type: 'delay', config: { seconds } })} />;
    case 'approval': return <TextArea label="Question" rows={4} placeholder="Send the application to {{ input.company }}?" hint="Shown to the person who decides, together with the incoming data." value={kind.config.message} onChange={(e) => onChange({ type: 'approval', config: { message: e.target.value } })} />;
    case 'join': return null;
  }
}

/** The same connections as on the canvas, for the keyboard and for small screens. */
function Connections({ node, nodes, edges, onChange }: { node: CanvasNode; nodes: CanvasNode[]; edges: Edge[]; onChange: (edges: Edge[]) => void }) {
  const name = (id: string) => nodes.find((n) => n.id === id)?.data.name ?? id;
  const before = ancestors(node.id, edges);
  return (
    <section className="grid gap-3">
      <h3 className="font-medium">Next steps</h3>
      {TYPES[node.data.kind.type].outputs.map((output) => {
        const targets = edges.filter((e) => e.from === node.id && e.output === output).map((e) => e.to);
        const label = output === 'main' ? 'Continue with' : `If ${output}, continue with`;
        const free = nodes.filter((n) => n.id !== node.id && n.data.kind.type !== 'manual' && !targets.includes(n.id) && !before.includes(n.id));
        return (
          <div key={output} className="grid gap-1.5">
            <span className="text-sm text-dim">{label}</span>
            {targets.map((to) => (
              <div key={to} className="flex items-center justify-between gap-2 rounded-md border border-line py-1 pr-1 pl-3">
                <span className="truncate">{name(to)}</span>
                <Button kind="quiet" aria-label={`Disconnect ${name(to)}`} onClick={() => onChange(edges.filter((e) => !(e.from === node.id && e.output === output && e.to === to)))}>×</Button>
              </div>
            ))}
            {!free.length && !targets.length && <span>No other step can follow yet. Add one above the canvas.</span>}
            {free.length > 0 && (
              <select aria-label={label} className={select} value="" onChange={(e) => onChange([...edges, { from: node.id, output, to: e.target.value }])}>
                <option value="" disabled>Connect to…</option>
                {free.map((n) => <option key={n.id} value={n.id}>{n.data.name}</option>)}
              </select>
            )}
          </div>
        );
      })}
    </section>
  );
}

function Names({ node, edges }: { node: CanvasNode; edges: Edge[] }) {
  if (node.data.kind.type === 'manual' || node.data.kind.type === 'join' || node.data.kind.type === 'delay') return null;
  const names = ['input', 'trigger', ...ancestors(node.id, edges).map((id) => `steps.${id}`)];
  return (
    <section>
      <h3 className="mb-1.5 font-medium">Names for expressions</h3>
      <ul className="flex flex-wrap gap-1.5 font-mono text-[13px]">{names.map((n) => <li key={n} className="rounded-sm bg-raised px-1.5 py-0.5">{n}</li>)}</ul>
      <p className="mt-1.5 text-sm text-dim">“input” is what the previous step passed on. “steps” only has steps that ran.</p>
    </section>
  );
}

function Loaded({ workflow, reload }: { workflow: Workflow; reload: () => void }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const [name, setName] = useState(workflow.name);
  const [nodes, setNodes, onNodesChange] = useNodesState<CanvasNode>(workflow.definition.nodes.map(toFlowNode));
  const [flowEdges, setFlowEdges, onEdgesChange] = useEdgesState(workflow.definition.edges.map(toFlowEdge));
  const [saved, setSaved] = useState({ revision: workflow.revision, problems: workflow.problems });
  const [valid, setValid] = useState(true);
  const flow = useRef<ReactFlowInstance<CanvasNode> | null>(null);
  // A new step has no size until it has been drawn once, so the view is fitted after that.
  const fitNext = useRef(false);
  useEffect(() => {
    if (!fitNext.current || !nodes.every((n) => n.measured)) return;
    fitNext.current = false;
    void flow.current?.fitView({ maxZoom: 1, padding: '8%' });
  }, [nodes]);

  const edges = useMemo(() => flowEdges.map(fromFlowEdge), [flowEdges]);
  const definition = useMemo<Definition>(() => ({
    schemaVersion: 1,
    nodes: nodes.map((n) => ({ id: n.id, name: n.data.name, position: n.position, ...n.data.kind })),
    edges,
  }), [nodes, edges]);
  // Both sides are written by the same code, so the order of the keys is the same.
  const [clean, setClean] = useState(() => JSON.stringify([name, definition]));
  const text = JSON.stringify([name, definition]);
  const dirty = text !== clean || !valid;
  const leaving = useRef(false);
  useBlocker({
    shouldBlockFn: () => !leaving.current && !window.confirm('Leave without saving your changes?'),
    disabled: !dirty,
    enableBeforeUnload: () => !leaving.current,
  });

  const save = useMutation({
    mutationFn: () => api<Pick<Workflow, 'revision' | 'problems'>>('PUT', `/workflows/${workflow.id}`, { name, definition, revision: saved.revision }),
    onMutate: () => text,
    onSuccess: (answer, _, sent) => { setSaved(answer); setClean(sent); },
  });
  const run = useMutation({
    mutationFn: async () => {
      if (dirty && (await save.mutateAsync()).problems.length) return null;
      return api<{ id: string }>('POST', `/workflows/${workflow.id}/runs`);
    },
    onSuccess: (answer) => {
      if (!answer) return;
      leaving.current = true;
      void navigate({ to: '/runs/$id', params: { id: answer.id } });
    },
  });
  const remove = useMutation({
    mutationFn: () => api('DELETE', `/workflows/${workflow.id}`),
    onSuccess: () => {
      leaving.current = true;
      void client.invalidateQueries({ queryKey: ['workflows'] });
      void navigate({ to: '/workflows' });
    },
  });

  const selected = nodes.find((n) => n.selected);
  const choose = (id: string | null) => {
    setNodes((all) => all.map((n) => (n.selected === (n.id === id) ? n : { ...n, selected: n.id === id })));
    setFlowEdges((all) => all.map((e) => (e.selected ? { ...e, selected: false } : e)));
  };
  const edit = (id: string, data: Partial<CanvasNode['data']>) => setNodes((all) => all.map((n) => (n.id === id ? { ...n, data: { ...n.data, ...data } } : n)));
  const add = (type: StepType) => {
    const id = freeId(type, nodes.map((n) => n.id));
    const after = selected ?? nodes.at(-1);
    const position = after ? { x: after.position.x + 260, y: after.position.y } : { x: 0, y: 0 };
    while (nodes.some((n) => Math.abs(n.position.x - position.x) < 220 && Math.abs(n.position.y - position.y) < 120)) position.y += 140;
    const same = nodes.filter((n) => n.data.kind.type === type).length;
    const node: CanvasNode = { id, type: 'step', position, selected: true, data: { name: same ? `${TYPES[type].label} ${same + 1}` : TYPES[type].label, kind: emptyKind(type) } };
    setNodes((all) => [...all.map((n) => (n.selected ? { ...n, selected: false } : n)), node]);
    // The first output that leads nowhere is the likely place for the new step.
    const output = selected && TYPES[selected.data.kind.type].outputs.find((o) => !edges.some((e) => e.from === selected.id && e.output === o));
    if (output) setFlowEdges((all) => [...all, toFlowEdge({ from: selected.id, output, to: id })]);
    fitNext.current = true;
  };
  const removeNode = (id: string) => {
    setNodes((all) => all.filter((n) => n.id !== id));
    setFlowEdges((all) => all.filter((e) => e.source !== id && e.target !== id));
  };

  const shown = useMemo(() => {
    const bad = new Set(saved.problems.map((p) => p.node));
    return nodes.map((n) => ({ ...n, deletable: n.data.kind.type !== 'manual', data: { ...n.data, problem: bad.has(n.id) } }));
  }, [nodes, saved.problems]);
  const conflict = save.error instanceof ApiError && save.error.code === 'changed_elsewhere';
  const busy = save.isPending || run.isPending || remove.isPending;

  return (
    <div className="flex h-full flex-col">
      <header className="flex flex-wrap items-center gap-3 border-b border-line px-5 py-3">
        <h1 className="sr-only">Edit workflow</h1>
        <input aria-label="Workflow name" maxLength={100} value={name} onChange={(e) => setName(e.target.value)} className="min-h-9 min-w-40 flex-1 rounded-md border border-transparent bg-transparent px-2 text-lg font-semibold hover:border-field focus:border-field" />
        <span role="status" className="text-dim">{save.isPending ? 'Saving…' : dirty ? 'Not saved' : 'Saved'}</span>
        <Button kind="danger" disabled={busy} onClick={() => { if (window.confirm(`Delete “${workflow.name}” and all of its runs? This cannot be undone.`)) remove.mutate(); }}>Delete</Button>
        <Button kind="quiet" disabled={busy || !dirty || !valid} onClick={() => save.mutate()}>Save</Button>
        <Button disabled={busy || !valid} onClick={() => run.mutate()}>{dirty ? 'Save and run' : 'Run'}</Button>
      </header>
      {(save.error || run.error || remove.error) && (
        <div className="flex flex-wrap items-center gap-3 border-b border-line p-3">
          {fieldError(save.error, 'name') ? <Notice>{fieldError(save.error, 'name')}</Notice> : formError(save.error ?? run.error ?? remove.error)}
          {conflict && <Button kind="quiet" onClick={() => { if (window.confirm('Reload? Your changes in this window will be lost.')) reload(); }}>Reload</Button>}
        </div>
      )}
      <div className="flex min-h-0 flex-1 flex-col md:flex-row">
        <section aria-label="Canvas" className="flex h-[55dvh] flex-col md:h-auto md:min-w-0 md:flex-1">
          <div role="group" aria-label="Add a step" className="flex flex-wrap items-center gap-2 border-b border-line px-5 py-2">
            <span className="text-dim">Add</span>
            {ADDABLE.map((type) => (
              <button key={type} type="button" title={TYPES[type].about} onClick={() => add(type)} className="flex min-h-8 items-center gap-1.5 rounded-md border border-line px-2.5 text-sm hover:bg-raised"><Icon type={type} />{TYPES[type].label}</button>
            ))}
          </div>
          <div className="min-h-0 flex-1">
            <Canvas nodes={shown} edges={flowEdges} onInit={(f) => { flow.current = f; }} onNodesChange={onNodesChange} onEdgesChange={onEdgesChange}
              deleteKeyCode={['Backspace', 'Delete']}
              isValidConnection={(c) => c.source !== c.target && !edges.some((e) => e.from === c.source && e.output === c.sourceHandle && e.to === c.target)}
              onConnect={(c) => setFlowEdges((all) => [...all, toFlowEdge({ from: c.source, output: c.sourceHandle ?? 'main', to: c.target })])} />
          </div>
        </section>
        <aside aria-label="Step settings" className="grid content-start gap-5 overflow-y-auto border-t border-line bg-panel p-5 md:w-96 md:border-t-0 md:border-l">
          {selected ? (
            <div key={selected.id} className="grid gap-5">
              <div className="flex items-start justify-between gap-3">
                <div>
                  <h2 className="flex items-center gap-2 text-lg font-semibold"><span className="text-accent"><Icon type={selected.data.kind.type} /></span>{TYPES[selected.data.kind.type].label}</h2>
                  <p className="mt-1 text-dim">{TYPES[selected.data.kind.type].about}</p>
                </div>
                <Button kind="quiet" onClick={() => choose(null)}>Close</Button>
              </div>
              {saved.problems.filter((p) => p.node === selected.id).map((p) => <Notice key={p.message}>{p.message}{dirty && ' (when last saved)'}</Notice>)}
              <Field label="Name" value={selected.data.name} maxLength={100} hint={`ID in expressions: ${selected.id}`} onChange={(e) => edit(selected.id, { name: e.target.value })} />
              <Config kind={selected.data.kind} onValid={setValid} onChange={(kind) => edit(selected.id, { kind })} />
              <Names node={selected} edges={edges} />
              <Connections node={selected} nodes={nodes} edges={edges} onChange={(next) => setFlowEdges(next.map(toFlowEdge))} />
              {selected.data.kind.type !== 'manual' && <div><Button kind="danger" onClick={() => removeNode(selected.id)}>Remove step</Button></div>}
            </div>
          ) : (
            <>
              <h2 className="text-lg font-semibold">{saved.problems.length ? 'Not ready to run' : 'Ready to run'}</h2>
              {saved.problems.length > 0 && (
                <ul className="divide-y divide-line border-y border-line">
                  {saved.problems.map((p, i) => {
                    const place = nodes.find((n) => n.id === p.node);
                    return (
                      <li key={i} className="py-2.5">
                        {place ? <button type="button" className="text-left hover:underline" onClick={() => choose(place.id)}><span className="font-medium text-accent">{place.data.name}</span><br />{p.message}</button> : p.message}
                      </li>
                    );
                  })}
                </ul>
              )}
              {dirty && <p className="text-dim">Your latest changes are checked when you save.</p>}
              <p className="text-dim">Select a step to change it. A new step is placed after the selected one. Drag from a dot on the right of a step to a dot on the left of another to connect them.</p>
            </>
          )}
        </aside>
      </div>
    </div>
  );
}

export function Editor() {
  const { id } = useParams({ strict: false }) as { id: string };
  // Editing starts from the newest version and is not disturbed by background updates.
  const query = useQuery({ queryKey: ['workflow', id], queryFn: () => api<Workflow>('GET', `/workflows/${id}`), staleTime: Infinity, gcTime: 0 });
  if (query.isPending) return <Loading />;
  if (!query.data) return <Failed error={query.error!} retry={() => query.refetch()} />;
  return <Loaded key={`${id} ${query.data.revision}`} workflow={query.data} reload={() => query.refetch()} />;
}
