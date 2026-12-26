import { Injectable, signal } from '@angular/core';

export type HostCommand = 'state' | 'autostart' | 'logs' | 'admin' | 'browser' | 'stop';

interface WebViewMessageEvent extends Event {
  readonly data?: unknown;
}

interface WebViewHost {
  postMessage(message: HostCommand): void;
  addEventListener(type: 'message', listener: (event: WebViewMessageEvent) => void): void;
}

interface HostChromeWindow {
  chrome?: {
    webview?: WebViewHost;
  };
}

/** Bridge to the surrounding ldr-host WebView2 window, when running inside it. */
@Injectable({ providedIn: 'root' })
export class HostWindow {
  private readonly webview = (window as HostChromeWindow).chrome?.webview;
  readonly inside = !!this.webview;
  readonly autostart = signal<boolean | null>(null);

  constructor() {
    this.webview?.addEventListener('message', (event) => {
      const data = event.data;
      if (data && typeof data === 'object' && 'autostart' in data) {
        const value = (data as { autostart: unknown }).autostart;
        if (typeof value === 'boolean') this.autostart.set(value);
      }
    });
  }

  send(command: HostCommand): void {
    this.webview?.postMessage(command);
  }
}
