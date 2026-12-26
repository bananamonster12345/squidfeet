import { useQuery } from '@tanstack/react-query';
import { useState, type ReactNode } from 'react';
import { api } from './api.ts';
import { CredentialInput } from './CredentialInput.tsx';
import { Button, Field, Loading, Notice, TextArea } from './ui.tsx';
import type { McpConfig } from './workflow.ts';

interface Property { type?: string | string[]; description?: string; enum?: unknown[] }
interface Tool { name: string; title: string | null; description: string | null; inputSchema: { properties?: Record<string, Property>; required?: string[] } | null }

const typesOf = (p: Property) => (p.type === undefined ? [] : [p.type].flat());
/** Without a type, or where text is allowed, the input is taken as text. */
const isText = (p: Property) => typesOf(p).length === 0 ? !p.enum || p.enum.every((v) => typeof v === 'string') : typesOf(p).includes('string');
const show = (value: unknown) => (value === undefined ? '' : typeof value === 'string' ? value : JSON.stringify(value));

/** Keeps what was typed, because “1.0” and “1” are the same value. */
function Argument({ name, property, required, value, onChange }: { name: string; property: Property; required: boolean; value: unknown; onChange: (value: unknown) => void }) {
  const [text, setText] = useState(() => show(value));
  const parse = (typed: string): { value: unknown; wrong?: boolean } => {
    if (typed.trim() === '') return { value: undefined };
    if (isText(property)) return { value: typed };
    try { return { value: JSON.parse(typed) }; } catch { return { value: typed, wrong: !typed.includes('{{') }; }
  };
  const kind = typesOf(property).join(' or ');
  const choices = property.enum?.map(show).join(', ');
  const props = {
    label: required ? name : `${name} (optional)`,
    value: text, spellCheck: false,
    error: parse(text).wrong ? `Enter a value of the type ${kind || 'JSON'}, or an {{ expression }}.` : undefined,
    hint: [property.description, choices ? `One of: ${choices}` : !isText(property) && kind].filter(Boolean).join(' · ') || undefined,
  };
  const change = (typed: string) => { setText(typed); onChange(parse(typed).value); };
  return typesOf(property).some((t) => t === 'object' || t === 'array')
    ? <TextArea {...props} rows={3} className="font-mono text-sm" onChange={(e) => change(e.target.value)} />
    : <Field {...props} onChange={(e) => change(e.target.value)} />;
}

function Arguments({ tool, value, onChange }: { tool: Tool; value: Record<string, unknown>; onChange: (value: Record<string, unknown>) => void }) {
  const properties = Object.entries(tool.inputSchema?.properties ?? {});
  const without = (name: string) => Object.fromEntries(Object.entries(value).filter(([key]) => key !== name));
  const unknown = Object.keys(value).filter((name) => !properties.some(([p]) => p === name));
  return (
    <fieldset className="grid gap-3">
      <legend className="mb-1.5 font-medium">Arguments</legend>
      {!properties.length && !unknown.length && <p className="text-dim">This tool needs none.</p>}
      {properties.map(([name, property]) => (
        <Argument key={name} name={name} property={property} required={tool.inputSchema?.required?.includes(name) ?? false} value={value[name]}
          onChange={(v) => onChange(v === undefined ? without(name) : { ...value, [name]: v })} />
      ))}
      {unknown.map((name) => (
        <div key={name} className="flex items-center justify-between gap-2 rounded-md border border-warning/60 py-1 pr-1 pl-3">
          <span className="min-w-0 break-words">The tool does not describe “{name}”.</span>
          <Button kind="quiet" aria-label={`Remove the argument ${name}`} onClick={() => onChange(without(name))}>×</Button>
        </div>
      ))}
    </fieldset>
  );
}

/** `raw` edits the arguments as JSON, for as long as the tools of the server are not known. */
export function McpInput({ workflow, config, onChange, raw }: { workflow: string; config: McpConfig; onChange: (config: McpConfig) => void; raw: ReactNode }) {
  const set = (part: Partial<McpConfig>) => onChange({ ...config, ...part });
  const url = config.url.trim();
  const server = useQuery({
    queryKey: ['mcp-tools', workflow, url, config.credential],
    queryFn: () => api<{ tools: Tool[] }>('POST', '/mcp/tools', { workflow, url, credential: config.credential }),
    enabled: false, retry: false, staleTime: Infinity, gcTime: Infinity,
  });
  const tools = server.data?.tools;
  const tool = tools?.find((t) => t.name === config.tool);
  return (
    <div className="grid gap-4">
      <Field label="Address of the MCP server" spellCheck={false} placeholder="https://example.com/mcp" value={config.url} onChange={(e) => set({ url: e.target.value })} />
      <CredentialInput workflow={workflow} value={config.credential} onChange={(credential) => set({ credential })} />
      <div className="grid justify-items-start gap-2">
        <Button kind="quiet" disabled={!url || url.includes('{{') || server.isFetching} onClick={() => void server.refetch()}>{server.isFetching ? 'Connecting…' : tools ? 'Load the tools again' : 'Connect and show tools'}</Button>
        {url.includes('{{') && <p className="text-sm text-dim">The address is known only during a run, so enter the tool yourself.</p>}
        {server.isError && !server.isFetching && <Notice>{server.error.message}</Notice>}
      </div>
      {server.isFetching && !tools ? <Loading /> : tools ? (
        <div className="grid gap-1.5">
          <label className="font-medium" htmlFor="mcp-tool">Tool</label>
          <select id="mcp-tool" className="min-h-10 w-full rounded-md border border-field bg-ground px-3" value={config.tool} onChange={(e) => set({ tool: e.target.value, arguments: {} })}>
            <option value="" disabled>Choose one of {tools.length}…</option>
            {config.tool && !tool && <option value={config.tool}>{config.tool} (not on this server)</option>}
            {tools.map((t) => <option key={t.name} value={t.name}>{t.title ?? t.name}</option>)}
          </select>
          {tool?.description && <span className="max-h-40 overflow-y-auto text-sm break-words whitespace-pre-wrap text-dim">{tool.description}</span>}
        </div>
      ) : <Field label="Tool" spellCheck={false} placeholder="search" value={config.tool} onChange={(e) => set({ tool: e.target.value })} />}
      {tool ? <Arguments key={tool.name} tool={tool} value={config.arguments} onChange={(args) => set({ arguments: args })} /> : raw}
      <label className="flex gap-2.5">
        <input type="checkbox" className="mt-1 size-4 shrink-0 accent-accent" checked={config.repeatable} onChange={(e) => set({ repeatable: e.target.checked })} />
        <span>Calling this twice does no harm<span className="block text-sm text-dim">Without this, Squidfeet asks you when it cannot tell whether a call arrived.</span></span>
      </label>
    </div>
  );
}
