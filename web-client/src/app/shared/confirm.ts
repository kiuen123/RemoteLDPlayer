import { Component, type ElementRef, signal, viewChild } from '@angular/core';

@Component({
  selector: 'app-confirm',
  template: `
    <dialog #dialog aria-labelledby="confirm-title" (close)="close()">
      <form method="dialog" class="stack">
        <h2 id="confirm-title">{{ title() }}</h2>
        <p>{{ body() }}</p>
        <div class="row">
          <button class="btn" value="no">Không, quay lại</button>
          <button class="btn primary" value="yes">{{ action() }}</button>
        </div>
      </form>
    </dialog>
  `,
})
export class Confirm {
  protected readonly title = signal('');
  protected readonly body = signal('');
  protected readonly action = signal('');
  private readonly dialog = viewChild.required<ElementRef<HTMLDialogElement>>('dialog');
  private answer: ((yes: boolean) => void) | null = null;

  ask(title: string, body: string, action: string): Promise<boolean> {
    this.title.set(title);
    this.body.set(body);
    this.action.set(action);
    const dialog = this.dialog().nativeElement;
    dialog.returnValue = '';
    dialog.showModal();
    return new Promise((resolve) => (this.answer = resolve));
  }

  protected close(): void {
    this.answer?.(this.dialog().nativeElement.returnValue === 'yes');
    this.answer = null;
  }
}
