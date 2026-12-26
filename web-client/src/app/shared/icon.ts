import { Component, Directive, input } from '@angular/core';

/** An icon from public/icons.svg. The control around it needs a name: see Hint. */
@Component({
  selector: 'app-icon',
  template: `<svg aria-hidden="true"><use [attr.href]="'/icons.svg#' + name()" /></svg>`,
})
export class Icon {
  readonly name = input.required<string>();
}

/** The name of a control that shows only an icon, read aloud and shown while pointing at it. */
@Directive({
  selector: '[appHint]',
  host: { '[attr.aria-label]': 'appHint()', '[title]': 'appHint()' },
})
export class Hint {
  readonly appHint = input.required<string>();
}
