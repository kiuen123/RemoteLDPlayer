import { HttpErrorResponse } from '@angular/common/http';
import { errorText, hostIsOff } from './messages';

describe('hostIsOff', () => {
  it('treats 0, 502, 503 and 504 as host off', () => {
    for (const status of [0, 502, 503, 504]) {
      const error = new HttpErrorResponse({ status });
      expect(hostIsOff(error)).toBe(true);
      expect(errorText(error)).toBe('Host đang tắt hoặc không kết nối được.');
    }
  });

  it('returns false for other HTTP statuses and non-HTTP errors', () => {
    expect(hostIsOff(new HttpErrorResponse({ status: 500 }))).toBe(false);
    expect(hostIsOff(new HttpErrorResponse({ status: 401 }))).toBe(false);
    expect(hostIsOff(new Error('boom'))).toBe(false);
  });
});
