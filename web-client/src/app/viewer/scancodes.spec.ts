import { SCANCODES } from './scancodes';

describe('SCANCODES', () => {
  it.each([
    ['Escape', 0x01],
    ['Digit1', 0x02],
    ['Digit0', 0x0b],
    ['Backspace', 0x0e],
    ['Tab', 0x0f],
    ['KeyQ', 0x10],
    ['KeyW', 0x11],
    ['KeyP', 0x19],
    ['Enter', 0x1c],
    ['ControlLeft', 0x1d],
    ['KeyA', 0x1e],
    ['KeyL', 0x26],
    ['ShiftLeft', 0x2a],
    ['KeyZ', 0x2c],
    ['KeyM', 0x32],
    ['ShiftRight', 0x36],
    ['AltLeft', 0x38],
    ['Space', 0x39],
    ['F1', 0x3b],
    ['F10', 0x44],
    ['F11', 0x57],
    ['F12', 0x58],
    ['Numpad7', 0x47],
    ['Numpad0', 0x52],
    ['ControlRight', 0xe01d],
    ['AltRight', 0xe038],
    ['NumpadEnter', 0xe01c],
    ['NumpadDivide', 0xe035],
    ['Home', 0xe047],
    ['ArrowUp', 0xe048],
    ['PageUp', 0xe049],
    ['ArrowLeft', 0xe04b],
    ['ArrowRight', 0xe04d],
    ['End', 0xe04f],
    ['ArrowDown', 0xe050],
    ['PageDown', 0xe051],
    ['Insert', 0xe052],
    ['Delete', 0xe053],
  ])('%s is %i', (code, scancode) => {
    expect(SCANCODES[code]).toBe(scancode);
  });

  it('gives every key its own code', () => {
    const all = Object.values(SCANCODES);
    expect(new Set(all).size).toBe(all.length);
    expect(all.length).toBeGreaterThan(95);
  });
});
