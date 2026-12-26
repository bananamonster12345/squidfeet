export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly fields: Record<string, string>;
  constructor(status: number, code: string, message: string, fields: Record<string, string> = {}) {
    super(message);
    this.status = status;
    this.code = code;
    this.fields = fields;
  }
}

export async function api<T = { ok: true }>(method: string, path: string, body?: unknown): Promise<T> {
  let res: Response;
  try {
    res = await fetch(`/api${path}`, {
      method,
      headers: body === undefined ? undefined : { 'content-type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new ApiError(0, 'offline', 'The server did not answer. Check that it is running.');
  }
  const json = await res.json().catch(() => null);
  if (res.ok) return json as T;
  const e = json?.error;
  throw new ApiError(res.status, e?.code ?? 'unknown', e?.message ?? `The server answered with status ${res.status}.`, e?.fields);
}

export interface Bootstrap { needsSetup: boolean; version: string | null; user: { username: string; displayName: string } | null }
export interface Check { id: string; label: string; state: 'ok' | 'warning' | 'error'; value: string; note?: string }
export interface Status { version: string; uptimeSeconds: number; checks: Check[] }
export interface Session { id: string; current: boolean; createdAt: string; lastSeenAt: string; expiresAt: string; ip: string; userAgent: string }
export type Level = 'read' | 'run' | 'build';
export interface AccessKey { id: string; name: string; level: Level; createdAt: string; lastUsedAt: string | null }
export type CredentialKind = 'bearer' | 'header' | 'query' | 'basic';
export interface Credential { id: string; name: string; kind: CredentialKind; field: string; hosts: string[]; readable: boolean; createdAt: string; lastUsedAt: string | null; workflows: { id: string; name: string }[] }
export interface AuditEvent { id: string; at: string; action: string; ip: string | null; actor: string | null; detail: Record<string, unknown> }
export interface AuditPage { events: AuditEvent[]; next: string | null }

export const bootstrapQuery = { queryKey: ['bootstrap'], queryFn: () => api<Bootstrap>('GET', '/bootstrap') };
export const statusQuery = { queryKey: ['status'], queryFn: () => api<Status>('GET', '/system/status'), refetchInterval: 30_000 };
export const keysQuery = { queryKey: ['keys'], queryFn: () => api<AccessKey[]>('GET', '/keys') };
export const credentialsQuery = { queryKey: ['credentials'], queryFn: () => api<Credential[]>('GET', '/credentials') };
export const sessionsQuery = { queryKey: ['sessions'], queryFn: () => api<Session[]>('GET', '/sessions') };
