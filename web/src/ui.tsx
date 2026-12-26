import { useId, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode, type TextareaHTMLAttributes } from 'react';
import { ApiError, type Check } from './api.ts';
import type { RunStatus, StepStatus } from './workflow.ts';

export function Button({ kind = 'primary', className = '', ...props }: ButtonHTMLAttributes<HTMLButtonElement> & { kind?: 'primary' | 'quiet' | 'danger' }) {
  const look = {
    primary: 'bg-accent text-ground font-medium hover:brightness-110',
    quiet: 'border border-field text-ink hover:bg-raised',
    danger: 'border border-error/60 text-error hover:bg-error/10',
  }[kind];
  return <button type="button" className={`min-h-9 rounded-md px-3.5 transition-colors disabled:opacity-60 ${look} ${className}`} {...props} />;
}

export function Field({ label, hint, error, ...props }: InputHTMLAttributes<HTMLInputElement> & { label: string; hint?: string; error?: string }) {
  const id = useId();
  return (
    <div className="grid gap-1.5">
      <label htmlFor={id} className="font-medium">{label}</label>
      <input
        id={id}
        aria-invalid={!!error}
        aria-describedby={error || hint ? `${id}-note` : undefined}
        className={`min-h-10 w-full rounded-md border bg-ground px-3 ${error ? 'border-error' : 'border-field'}`}
        {...props}
      />
      {(error || hint) && <p id={`${id}-note`} className={`text-sm ${error ? 'text-error' : 'text-dim'}`}>{error ?? hint}</p>}
    </div>
  );
}

export function TextArea({ label, hint, error, className = '', ...props }: TextareaHTMLAttributes<HTMLTextAreaElement> & { label: string; hint?: string; error?: string | null }) {
  const id = useId();
  return (
    <div className="grid gap-1.5">
      <label htmlFor={id} className="font-medium">{label}</label>
      <textarea
        id={id}
        aria-invalid={!!error}
        aria-describedby={error || hint ? `${id}-note` : undefined}
        className={`w-full rounded-md border bg-ground px-3 py-2 ${error ? 'border-error' : 'border-field'} ${className}`}
        {...props}
      />
      {(error || hint) && <p id={`${id}-note`} className={`text-sm ${error ? 'text-error' : 'text-dim'}`}>{error ?? hint}</p>}
    </div>
  );
}

const STATUS: Record<RunStatus | StepStatus, readonly [string, string, string]> = {
  queued: ['○', 'text-dim', 'Queued'],
  running: ['◐', 'text-accent', 'Running'],
  waiting: ['▲', 'text-warning', 'Waiting'],
  uncertain: ['?', 'text-warning', 'Unclear'],
  succeeded: ['●', 'text-ok', 'Done'],
  failed: ['■', 'text-error', 'Failed'],
  skipped: ['–', 'text-dim', 'Not taken'],
  cancelled: ['×', 'text-dim', 'Stopped'],
};

export function StatusMark({ status }: { status: RunStatus | StepStatus }) {
  const [shape, colour, word] = STATUS[status];
  return <span className={`inline-flex items-center gap-1.5 whitespace-nowrap ${colour}`}><span aria-hidden className="text-[11px]">{shape}</span>{word}</span>;
}

const STATE = { ok: ['●', 'text-ok', 'OK'], warning: ['▲', 'text-warning', 'Warning'], error: ['■', 'text-error', 'Error'] } as const;

/** Each state has its own shape and word, so it does not depend on colour. */
export function StateMark({ state, label = true }: { state: Check['state']; label?: boolean }) {
  const [shape, colour, word] = STATE[state];
  return (
    <span className={`inline-flex items-center gap-2 ${colour}`}>
      <span aria-hidden className="w-3 text-center text-[11px]">{shape}</span>
      <span className={label ? '' : 'sr-only'}>{word}</span>
    </span>
  );
}

export function Notice({ tone = 'error', children }: { tone?: 'error' | 'ok'; children: ReactNode }) {
  return (
    <p role={tone === 'error' ? 'alert' : 'status'} className={`rounded-md border px-3 py-2 ${tone === 'error' ? 'border-error/50 text-error' : 'border-ok/50 text-ok'}`}>
      {children}
    </p>
  );
}

export function Failed({ error, retry }: { error: Error; retry: () => void }) {
  return (
    <div className="grid justify-items-start gap-3 p-5">
      <Notice>{error.message}</Notice>
      <Button kind="quiet" onClick={retry}>Try again</Button>
    </div>
  );
}

export const Loading = () => <p role="status" className="p-5 text-dim">Loading…</p>;

export function Panel({ title, aside, children }: { title: string; aside?: ReactNode; children: ReactNode }) {
  return (
    <section className="rounded-md border border-line bg-panel">
      <header className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-5 py-3">
        <h2 className="font-semibold">{title}</h2>
        {aside}
      </header>
      {children}
    </section>
  );
}

export const fieldError = (error: Error | null, name: string) => (error instanceof ApiError ? error.fields[name] : undefined);
/** The general message, left out when the fields already show the details. */
export const formError = (error: Error | null) =>
  error && !(error instanceof ApiError && Object.keys(error.fields).length) ? <Notice>{error.message}</Notice> : null;
