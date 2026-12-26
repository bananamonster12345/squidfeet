import { Field } from './ui.tsx';
import type { LoopConfig } from './workflow.ts';

export function LoopInput({ config, onChange }: { config: LoopConfig; onChange: (config: LoopConfig) => void }) {
  return (
    <div className="grid gap-4">
      <Field label="List" spellCheck={false} placeholder="{{ input.jobs }}" hint="An expression that gives a list with at most 1000 items." value={config.items} onChange={(e) => onChange({ ...config, items: e.target.value })} />
      <Field label="Items at the same time" type="number" min={1} max={20} hint="1 keeps the order. More is faster, but some services limit the number of requests." value={config.parallel || ''} onChange={(e) => onChange({ ...config, parallel: Math.max(0, Math.round(Number(e.target.value))) })} />
      <p className="text-sm text-dim">The steps after “each” run once for every item. Their “input” is the item. After the last one, this step continues with “results”, a list of what the last step gave for each item.</p>
    </div>
  );
}
