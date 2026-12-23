import { useMutation, useQueryClient } from '@tanstack/react-query';
import type { FormEvent, ReactNode } from 'react';
import { api } from '../api.ts';
import { Button, Field, fieldError, formError } from '../ui.tsx';

function Gate({ title, intro, children }: { title: string; intro: ReactNode; children: ReactNode }) {
  return (
    <main className="grid min-h-dvh content-center justify-items-center p-5">
      <div className="w-full max-w-sm">
        <p className="mb-8 flex items-center gap-2.5 font-semibold"><img src="/mark.svg" alt="" className="size-6" />Squidfeet</p>
        <h1 className="text-2xl font-semibold">{title}</h1>
        <div className="mt-2 mb-6 text-dim">{intro}</div>
        {children}
      </div>
    </main>
  );
}

function useGateForm(path: string) {
  const client = useQueryClient();
  const send = useMutation({
    mutationFn: (body: Record<string, FormDataEntryValue>) => api('POST', path, body),
    onSuccess: () => client.invalidateQueries({ queryKey: ['bootstrap'] }),
  });
  const onSubmit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    send.mutate(Object.fromEntries(new FormData(e.currentTarget)));
  };
  return { send, onSubmit };
}

export function Setup() {
  const { send, onSubmit } = useGateForm('/setup');
  return (
    <Gate
      title="Create the owner account"
      intro={<>The setup code is in the server log. It proves that you run this server. With Docker, run <code className="font-mono text-ink">docker compose logs app</code>.</>}
    >
      <form onSubmit={onSubmit} className="grid gap-4">
        <Field label="Setup code" name="code" required autoComplete="off" spellCheck={false} autoFocus className="min-h-10 w-full rounded-md border border-field bg-ground px-3 font-mono" />
        <Field label="Your name" name="displayName" required autoComplete="name" error={fieldError(send.error, 'displayName')} />
        <Field label="Username" name="username" required autoComplete="username" autoCapitalize="none" error={fieldError(send.error, 'username')} />
        <Field label="Password" name="password" type="password" required autoComplete="new-password" hint="At least 12 characters." error={fieldError(send.error, 'password')} />
        {formError(send.error)}
        <Button type="submit" disabled={send.isPending}>{send.isPending ? 'Creating account…' : 'Create account'}</Button>
      </form>
    </Gate>
  );
}

export function Login() {
  const { send, onSubmit } = useGateForm('/auth/login');
  return (
    <Gate title="Sign in" intro="Use the owner account of this server.">
      <form onSubmit={onSubmit} className="grid gap-4">
        <Field label="Username" name="username" required autoComplete="username" autoCapitalize="none" autoFocus />
        <Field label="Password" name="password" type="password" required autoComplete="current-password" />
        {formError(send.error)}
        <Button type="submit" disabled={send.isPending}>{send.isPending ? 'Signing in…' : 'Sign in'}</Button>
      </form>
    </Gate>
  );
}
