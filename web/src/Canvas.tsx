import '@xyflow/react/dist/base.css';
import { Background, Controls, Handle, Position, ReactFlow, type Edge as FlowEdge, type Node as FlowNode, type NodeProps, type ReactFlowProps } from '@xyflow/react';
import type { ReactNode } from 'react';
import { StatusMark } from './ui.tsx';
import { isTrigger, outputLabel, outputsOf, summary, TYPES, type Definition, type Edge, type Kind, type Policy, type StepStatus, type StepType } from './workflow.ts';

export type CanvasNode = FlowNode<{ name: string; kind: Kind; policy?: Policy; status?: StepStatus; problem?: boolean; repeated?: boolean; readOnly?: boolean }, 'step'>;

export const Icon = ({ type }: { type: StepType }) => (
  <svg aria-hidden viewBox="0 0 16 16" className="size-4 shrink-0 fill-none stroke-current stroke-[1.4]"><path d={TYPES[type].icon} strokeLinejoin="round" strokeLinecap="round" /></svg>
);

function Step({ data, selected }: NodeProps<CanvasNode>) {
  const { label } = TYPES[data.kind.type];
  const outputs = outputsOf(data.kind.type, data.policy);
  const quiet = data.status === 'skipped' || data.status === 'cancelled' || (data.readOnly && !data.status);
  const border = selected ? 'border-accent' : data.status === 'failed' || data.problem ? 'border-error' : data.status === 'waiting' || data.status === 'uncertain' ? 'border-warning' : 'border-field';
  return (
    <div className={`w-52 rounded-md border bg-panel text-sm ${border} ${quiet ? 'border-dashed text-dim' : ''}`}>
      {!isTrigger(data.kind.type) && <Handle type="target" position={Position.Left} isConnectable={!data.readOnly} />}
      <div className="flex items-center gap-2 px-3 pt-2.5"><span className="text-accent"><Icon type={data.kind.type} /></span><span className="truncate font-medium">{data.name || label}</span></div>
      <div className="flex min-h-6 items-center justify-between gap-2 px-3 pb-2.5 text-dim">
        <span className="truncate">{summary(data.kind)}</span>
        {data.repeated ? <span className="whitespace-nowrap">for each item</span> : data.status ? <StatusMark status={data.status} /> : data.problem ? <span className="whitespace-nowrap text-error">■ Incomplete</span> : null}
      </div>
      {outputs.length > 1 && (
        <div className="border-t border-line">
          {outputs.map((o) => (
            <div key={o} className="relative px-3 py-1 text-right text-dim">{outputLabel(data.kind.type, o)}<Handle type="source" id={o} position={Position.Right} isConnectable={!data.readOnly} /></div>
          ))}
        </div>
      )}
      {outputs.length === 1 && <Handle type="source" id={outputs[0]} position={Position.Right} isConnectable={!data.readOnly} />}
    </div>
  );
}
const nodeTypes = { step: Step };

export const edgeId = (e: Edge) => `${e.from}:${e.output}:${e.to}`;
export const toFlowEdge = (e: Edge): FlowEdge => ({ id: edgeId(e), source: e.from, sourceHandle: e.output, target: e.to });
export const fromFlowEdge = (e: FlowEdge): Edge => ({ from: e.source, output: e.sourceHandle ?? 'main', to: e.target });
export const toFlowNode = ({ id, name, position, policy, ...kind }: Definition['nodes'][number]): CanvasNode => ({ id, type: 'step', position, data: { name, kind, policy } });

export function Canvas({ children, ...props }: ReactFlowProps<CanvasNode> & { children?: ReactNode }) {
  return (
    <ReactFlow
      nodeTypes={nodeTypes}
      fitView
      fitViewOptions={{ maxZoom: 1, padding: '8%' }}
      minZoom={0.2}
      defaultEdgeOptions={{ type: 'smoothstep' }}
      {...props}
    >
      <Background gap={24} />
      <Controls showInteractive={false} />
      {children}
    </ReactFlow>
  );
}
