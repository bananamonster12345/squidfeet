import { formatDuration } from './format.ts';

/** The same shapes as in crates/engine/src/definition.rs. */
export interface Field { name: string; value: unknown }
export interface HttpConfig { method: 'GET' | 'HEAD' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'; url: string; headers: { name: string; value: string }[]; body: string; repeatable: boolean; credential?: string }
export interface McpConfig { url: string; tool: string; arguments: Record<string, unknown>; repeatable: boolean; credential?: string }
export interface LoopConfig { items: string; parallel: number }
/** Steps that talk to another service. */
export const sends = (type: StepType) => type === 'http' || type === 'mcp';
/** What an attempt sent. The credential is its name. */
export interface SentRequest { tool?: string; method: string; url: string; headers: { name: string; value: string }[]; body: string | null; credential: string | null }
export interface Policy { attempts: number; waitSeconds: number; timeoutSeconds: number; onError: 'stop' | 'continue' }
export const DEFAULT_POLICY: Policy = { attempts: 1, waitSeconds: 10, timeoutSeconds: 30, onError: 'stop' };
export type Kind =
  | { type: 'manual'; config: { input: unknown } }
  | { type: 'schedule'; config: { cron: string; timezone: string } }
  | { type: 'webhook'; config: { sample: unknown } }
  | { type: 'http'; config: HttpConfig }
  | { type: 'mcp'; config: McpConfig }
  | { type: 'set'; config: { fields: Field[] } }
  | { type: 'condition'; config: { test: string } }
  | { type: 'join'; config: Record<string, never> }
  | { type: 'delay'; config: { seconds: number } }
  | { type: 'approval'; config: { message: string } }
  | { type: 'loop'; config: LoopConfig };
export type StepType = Kind['type'];
export type StepNode = { id: string; name: string; position: { x: number; y: number }; policy?: Policy } & Kind;
export interface Edge { from: string; output: string; to: string }
export interface Definition { schemaVersion: 1; nodes: StepNode[]; edges: Edge[] }
export interface Problem { node: string | null; message: string }

export interface Workflow { id: string; name: string; definition: Definition; revision: number; problems: Problem[]; active: Active | null; hasHook: boolean }
/** The version that starts by itself. */
export interface Active { version: number; isCurrent: boolean; nextRunAt: string | null }
export interface WorkflowSummary { id: string; name: string; updatedAt: string; active: boolean; nextRunAt: string | null; lastRunStatus: RunStatus | null; lastRunAt: string | null }

export type RunStatus = 'running' | 'waiting' | 'succeeded' | 'failed' | 'cancelled';
export type StepStatus = 'queued' | 'running' | 'waiting' | 'uncertain' | 'succeeded' | 'failed' | 'skipped' | 'cancelled';
export interface Run { id: string; workflowId: string; workflowName: string; version: number; trigger: 'manual' | 'schedule' | 'webhook' | 'mcp' | 'loop' | 'replay'; status: RunStatus; startedAt: string; finishedAt: string | null; parentId: string | null; parentNode: string | null; itemIndex: number | null; replayOf: string | null }
/** One item of a loop. It is a run of its own. */
export interface Item { run: string; nodeId: string; index: number; status: RunStatus }
export interface StepRow {
  nodeId: string; status: StepStatus; runAt: string | null; attempt: number; input: unknown; outputName: string | null; output: unknown;
  error: string | null; question: string | null; contentHash: string | null; decidedBy: string | null; reused: boolean; startedAt: string | null; finishedAt: string | null;
}
/** A failure that the run handled on its error path is still shown as a failure. */
export const shownStatus = (s: StepRow): StepStatus => (s.outputName === 'error' ? 'failed' : s.status);
export interface Attempt { nodeId: string; attempt: number; startedAt: string; finishedAt: string | null; outcome: 'completed' | 'failed' | 'interrupted' | 'uncertain' | 'cancelled' | null; error: string | null; request: SentRequest | null }
export interface RunDetail { run: Run; definition: Definition; steps: StepRow[]; attempts: Attempt[]; items: Item[] }

interface TypeInfo { label: string; about: string; outputs: string[]; icon: string }
/** The icon is an SVG path on a grid of 16 by 16. */
export const TYPES: Record<StepType, TypeInfo> = {
  manual: { label: 'Start by hand', about: 'Starts a run when you press Run, with this data.', outputs: ['main'], icon: 'M5 3l8 5-8 5z' },
  schedule: { label: 'Schedule', about: 'Starts a run at set times, while the workflow is on.', outputs: ['main'], icon: 'M3 4h10v9H3zM3 7h10M6 2v3M10 2v3' },
  webhook: { label: 'Webhook', about: 'Starts a run when another service sends a request to a secret address, while the workflow is on.', outputs: ['main'], icon: 'M9 2L4 9h4l-1 5 5-7H8z' },
  http: { label: 'HTTP request', about: 'Sends a request to another service and passes on its answer.', outputs: ['main'], icon: 'M8 2a6 6 0 100 12A6 6 0 008 2zM2 8h12M8 2c-4 4-4 8 0 12M8 2c4 4 4 8 0 12' },
  mcp: { label: 'MCP tool', about: 'Uses one tool of another MCP server and passes on its answer.', outputs: ['main'], icon: 'M6 2v4M10 2v4M4 6h8v2a4 4 0 01-8 0zM8 12v3' },
  set: { label: 'Set data', about: 'Builds new data from the fields you list.', outputs: ['main'], icon: 'M6 3H4v4L2.5 8 4 9v4h2M10 3h2v4l1.5 1L12 9v4h-2' },
  condition: { label: 'Condition', about: 'Continues on “true” or “false”, with the data unchanged.', outputs: ['true', 'false'], icon: 'M8 2l6 6-6 6-6-6z' },
  join: { label: 'Join', about: 'Waits for every branch that is still active, then continues once.', outputs: ['main'], icon: 'M2 4h3l4 4h5M2 12h3l4-4' },
  delay: { label: 'Delay', about: 'Waits, also while the server is restarted.', outputs: ['main'], icon: 'M8 2a6 6 0 100 12A6 6 0 008 2zM8 5v3l2 2' },
  approval: { label: 'Approval', about: 'Stops until you approve or reject exactly what is shown.', outputs: ['approved', 'rejected'], icon: 'M3 3h10v10H3zM5.5 8l2 2 3-4' },
  loop: { label: 'Loop', about: 'Runs the steps after “each” once for every item of a list, then continues.', outputs: ['each', 'main'], icon: 'M4 6a4.5 4.5 0 018-1M12 2v3H9M12 10a4.5 4.5 0 01-8 1M4 14v-3h3' },
};
/** A workflow has one start step, which exists from the beginning. */
export const TRIGGERS = ['manual', 'schedule', 'webhook'] as const;
export const isTrigger = (type: StepType) => (TRIGGERS as readonly StepType[]).includes(type);
export const ADDABLE = ['http', 'mcp', 'set', 'condition', 'loop', 'join', 'delay', 'approval'] as const;

/** With the error path, if the step has one. */
export const outputsOf = (type: StepType, policy?: Policy) => (policy?.onError === 'continue' ? [...TYPES[type].outputs, 'error'] : TYPES[type].outputs);

/** Names an output on the canvas. */
export const outputLabel = (type: StepType, output: string) => (output !== 'main' ? output : type === 'loop' ? 'after all' : 'success');

export function emptyKind(type: StepType): Kind {
  switch (type) {
    case 'manual': return { type, config: { input: {} } };
    case 'schedule': return { type, config: { cron: '0 9 * * *', timezone: Intl.DateTimeFormat().resolvedOptions().timeZone } };
    case 'webhook': return { type, config: { sample: { body: {}, query: {}, headers: {} } } };
    case 'http': return { type, config: { method: 'GET', url: '', headers: [], body: '', repeatable: false } };
    case 'mcp': return { type, config: { url: '', tool: '', arguments: {}, repeatable: false } };
    case 'set': return { type, config: { fields: [{ name: '', value: '' }] } };
    case 'condition': return { type, config: { test: '' } };
    case 'join': return { type, config: {} };
    case 'delay': return { type, config: { seconds: 60 } };
    case 'approval': return { type, config: { message: '' } };
    case 'loop': return { type, config: { items: '{{ input }}', parallel: 1 } };
  }
}

export function freeId(type: StepType, taken: string[]) {
  let n = 1;
  while (taken.includes(`${type}_${n}`)) n++;
  return `${type}_${n}`;
}

/** Every step that can come before this one. Expressions can use the output of those that ran. */
export function ancestors(id: string, edges: Edge[]): string[] {
  const found = new Set<string>();
  const visit = (to: string) => {
    for (const e of edges) if (e.to === to && e.from !== id && !found.has(e.from)) { found.add(e.from); visit(e.from); }
  };
  visit(id);
  return [...found];
}

/** Every step that can come after this one, or only after one of its outputs. */
export function descendants(id: string, edges: Edge[], output?: string): Set<string> {
  const found = new Set<string>();
  const visit = (from: string, through?: string) => {
    for (const e of edges) if (e.from === from && (!through || e.output === through) && !found.has(e.to)) { found.add(e.to); visit(e.to); }
  };
  visit(id, output);
  return found;
}

/** For each step that is repeated inside this run, the loop whose items run it. `item` is the loop that this run belongs to. */
export function repeatedBy({ nodes, edges }: Definition, item: string | null): Map<string, string> {
  const inside = item && descendants(item, edges, 'each');
  const found = new Map<string, string>();
  const loops = nodes.filter((n) => n.type === 'loop' && (!inside || inside.has(n.id)));
  const bodies = loops.map((l) => [l.id, descendants(l.id, edges, 'each')] as const);
  // The largest body belongs to the outermost loop.
  for (const [id, body] of bodies.sort((a, b) => b[1].size - a[1].size)) for (const step of body) if (!found.has(step)) found.set(step, id);
  return found;
}

/** What the step does, in a few words, for the canvas. */
export function summary(kind: Kind): string {
  switch (kind.type) {
    case 'manual': return 'Pressing Run';
    case 'schedule': return kind.config.cron;
    case 'webhook': return 'Incoming request';
    case 'http': return `${kind.config.method} ${kind.config.url || 'no address'}`;
    case 'mcp': return kind.config.tool || 'No tool';
    case 'set': return kind.config.fields.map((f) => f.name).filter(Boolean).join(', ') || 'No fields';
    case 'condition': return kind.config.test || 'No test';
    case 'join': return 'All branches';
    case 'delay': return formatDuration(kind.config.seconds);
    case 'approval': return kind.config.message || 'No question';
    case 'loop': return kind.config.items || 'No list';
  }
}
