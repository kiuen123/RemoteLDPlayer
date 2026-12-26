import { HttpClient } from '@angular/common/http';
import { Injectable, inject } from '@angular/core';
import { firstValueFrom } from 'rxjs';

/** Types follow protocol/openapi.json. */
export type Role = 'admin' | 'operator' | 'viewer';
export type InstanceState = 'stopped' | 'queued' | 'starting' | 'running';

export interface User {
  id: number;
  username: string;
  role: Role;
  instances: string[];
}

export interface Instance {
  id: string;
  profile: 'ld9' | 'ld14';
  index: number;
  name: string;
  state: InstanceState;
  width: number;
  height: number;
  viewers: number;
  streaming: boolean;
  lease_user: string | null;
  /** The macro that is playing. */
  macro_name: string | null;
  macro_lap: number | null;
  /** Total repeats; 0 is endless. */
  macro_times: number | null;
  /** How many notifications its apps have posted. Null when the host cannot tell. */
  notifications: number | null;
}

/** Written by apps inside Android. */
export interface Notification {
  package: string;
  title: string;
  text: string;
  /** Unix seconds. */
  at: number | null;
}

export interface Slot {
  instance_id: string;
  viewers: number;
  lease_user: string | null;
  fps: number;
  bitrate_kbps: number;
  encoder: 'cpu' | 'gpu' | 'android' | null;
}

export interface Sessions {
  slots: Slot[];
}

export interface Metrics {
  cpu_percent: number;
  ram_used_mb: number;
  ram_total_mb: number;
  vram_used_mb: number | null;
  vram_total_mb: number | null;
}

export interface Macro {
  name: string;
  duration_ms: number;
}

export interface Group {
  name: string;
  /** Each instance is in at most one group. */
  instances: string[];
}

/** How the signed-in user arranges instances. */
export interface Groups {
  source: 'ldmulti' | 'own';
  /** Null when the host has no groups file of LDMultiPlayer. */
  ldmulti: Group[] | null;
  own: Group[];
}

export interface NewUser {
  username: string;
  password: string;
  role: 'operator' | 'viewer';
  instances: string[];
}

export interface AuditEntry {
  id: number;
  at: number;
  username: string | null;
  action: string;
  target: string | null;
  ok: boolean;
}

export type InstanceCommand = 'launch' | 'quit' | 'reboot';

const BASE = '/api/v1';
const enc = encodeURIComponent;

export function thumbnailUrl(id: string, version: number): string {
  return `${BASE}/instances/${enc(id)}/thumbnail?t=${version}`;
}

@Injectable({ providedIn: 'root' })
export class Api {
  private readonly http = inject(HttpClient);

  login(
    username: string,
    password: string,
    totp: string,
    remember: boolean,
  ): Promise<{ user: User }> {
    const body = { username, password, client: 'web', remember, ...(totp && { totp }) };
    return this.post('/auth/login', body);
  }
  logout = () => this.post<void>('/auth/logout');
  me = () => this.get<User>('/auth/me');
  changePassword = (current: string, next: string) =>
    this.post<void>('/auth/password', { current, new: next });

  instances = () => this.get<Instance[]>('/instances');
  command = (id: string, command: InstanceCommand) =>
    this.post<void>(`/instances/${enc(id)}/${command}`);
  notifications = (id: string) => this.get<Notification[]>(`/instances/${enc(id)}/notifications`);
  macros = (id: string) => this.get<Macro[]>(`/instances/${enc(id)}/macros`);
  runMacro = (id: string, name: string, times = 1) =>
    this.post<void>(`/instances/${enc(id)}/macros/run`, { name, times });
  stopMacro = (id: string) => this.post<void>(`/instances/${enc(id)}/macros/stop`);
  ticket = (id: string) => this.post<{ ticket: string }>('/ws-ticket', { instance_id: id });

  groups = () => this.get<Groups>('/groups');
  saveGroups = (groups: Pick<Groups, 'source' | 'own'>) =>
    firstValueFrom(this.http.put<void>(`${BASE}/groups`, groups));

  sessions = () => this.get<Sessions>('/sessions');
  metrics = () => this.get<Metrics>('/system/metrics');
  revokeLease = (id: string) => this.delete(`/sessions/leases/${enc(id)}`);

  users = () => this.get<User[]>('/users');
  createUser = (user: NewUser) => this.post<User>('/users', user);
  deleteUser = (id: number) => this.delete(`/users/${id}`);
  assignInstances = (id: number, instances: string[]) =>
    firstValueFrom(this.http.put<void>(`${BASE}/users/${id}/instances`, { instances }));
  audit = () => this.get<AuditEntry[]>('/audit?limit=200');

  private get<T>(path: string): Promise<T> {
    return firstValueFrom(this.http.get<T>(BASE + path));
  }
  private post<T>(path: string, body: unknown = null): Promise<T> {
    return firstValueFrom(this.http.post<T>(BASE + path, body));
  }
  private delete(path: string): Promise<void> {
    return firstValueFrom(this.http.delete<void>(BASE + path));
  }
}
