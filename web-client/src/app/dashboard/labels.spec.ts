import { parseTimes, plain } from './labels';

describe('plain', () => {
  it('drops Vietnamese marks and case', () => {
    expect(plain('Thợ xây Đêm')).toBe('tho xay dem');
  });
});

describe('parseTimes', () => {
  it('accepts 0 to 9999 and rejects empty or invalid values', () => {
    expect(parseTimes('0')).toBe(0);
    expect(parseTimes('9999')).toBe(9999);
    expect(parseTimes('10000')).toBeNull();
    expect(parseTimes('')).toBeNull();
    expect(parseTimes('-1')).toBeNull();
    expect(parseTimes('1.5')).toBeNull();
  });
});
