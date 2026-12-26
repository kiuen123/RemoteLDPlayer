import { HttpErrorResponse, type HttpInterceptorFn } from '@angular/common/http';
import { Injectable, computed, inject, signal } from '@angular/core';
import { Router, type CanActivateFn } from '@angular/router';
import { catchError, throwError } from 'rxjs';
import { Api, type User } from './api';

@Injectable({ providedIn: 'root' })
export class Auth {
  readonly user = signal<User | null>(null);
  readonly isAdmin = computed(() => this.user()?.role === 'admin');
  /** Viewers only watch. The server enforces this; the UI just hides what would be refused. */
  readonly canOperate = computed(() => !!this.user() && this.user()!.role !== 'viewer');
}

export const expiredSession: HttpInterceptorFn = (request, next) => {
  const auth = inject(Auth);
  const router = inject(Router);
  return next(request).pipe(
    catchError((error: unknown) => {
      const expired = error instanceof HttpErrorResponse && error.status === 401;
      // Login and the guard's own check handle their 401 themselves.
      if (expired && !/\/auth\/(login|me)$/.test(request.url)) {
        auth.user.set(null);
        if (!router.url.startsWith('/login')) {
          void router.navigate(['/login'], { queryParams: { next: router.url } });
        }
      }
      return throwError(() => error);
    }),
  );
};

export const signedIn: CanActivateFn = async (_route, state) => {
  const auth = inject(Auth);
  const api = inject(Api);
  const router = inject(Router);
  if (auth.user()) return true;
  try {
    auth.user.set(await api.me());
    return true;
  } catch {
    const next = state.url === '/' ? null : state.url;
    return router.createUrlTree(['/login'], { queryParams: { next } });
  }
};

/** The login page is of no use to whoever is still signed in. */
export const signedOut: CanActivateFn = async (route) => {
  const [auth, api, router] = [inject(Auth), inject(Api), inject(Router)];
  try {
    auth.user.set(await api.me());
    return router.parseUrl(pageAfterLogin(route.queryParams['next']));
  } catch {
    return true;
  }
};

/** `next` comes from the address bar. */
export function pageAfterLogin(next?: string): string {
  return next?.startsWith('/') && !next.startsWith('/login') ? next : '/';
}

export const adminOnly: CanActivateFn = () =>
  inject(Auth).isAdmin() || inject(Router).createUrlTree(['/']);
