import { HttpErrorResponse } from '@angular/common/http';
import { Code } from './protocol/codec';

const TEXT: Record<number, string> = {
  [Code.BAD_REQUEST]: 'Yêu cầu không hợp lệ.',
  [Code.UNAUTHORIZED]: 'Phiên đăng nhập đã hết hạn.',
  [Code.FORBIDDEN]: 'Tài khoản này không có quyền làm việc đó.',
  [Code.NOT_FOUND]: 'Không tìm thấy mục này.',
  [Code.RATE_LIMITED]: 'Thao tác quá nhanh. Hãy đợi một lát rồi thử lại.',
  [Code.INTERNAL]: 'Máy chủ gặp lỗi. Hãy thử lại.',
  [Code.PROTOCOL_VERSION]: 'Trang web và máy chủ khác phiên bản. Hãy tải lại trang.',
  [Code.LEASE_HELD_BY_OTHER]:
    'Người khác đang dùng máy này. Bạn điều khiển được ngay khi họ ngừng.',
  [Code.LEASE_REQUIRED]: 'Bạn cần quyền điều khiển để làm việc này.',
  [Code.LEASE_LOST]: 'Quyền điều khiển đã kết thúc.',
  [Code.INSTANCE_NOT_RUNNING]: 'Máy này chưa chạy.',
  [Code.WINDOW_MINIMIZED]: 'Cửa sổ LDPlayer đang bị thu nhỏ trên máy chủ.',
  [Code.SOURCE_CHANGED]: 'Nguồn hình vừa thay đổi.',
  [Code.CAPTURE_FAILED]: 'Không lấy được hình từ máy này.',
  [Code.ACTION_UNSUPPORTED]:
    'Máy này không hỗ trợ lệnh đó. Muốn xem hình, chạm hoặc chạy macro, hãy bật ADB trong cài đặt LDPlayer.',
  [Code.LDCONSOLE_FAILED]: 'LDPlayer không chạy được lệnh.',
  [Code.MACRO_RUNNING]: 'Máy này đang chạy một macro.',
};

export function codeText(code: number): string {
  return TEXT[code] ?? `Máy chủ báo mã ${code}.`;
}

/** The `code` field of the Error schema, or null when the server did not answer with one. */
export function errorCode(error: unknown): number | null {
  const code: unknown = error instanceof HttpErrorResponse ? error.error?.code : null;
  return typeof code === 'number' ? code : null;
}

export function hostIsOff(error: unknown): boolean {
  return error instanceof HttpErrorResponse && [0, 502, 503, 504].includes(error.status);
}

export function errorText(error: unknown): string {
  const code = errorCode(error);
  if (code !== null) return codeText(code);
  if (hostIsOff(error)) {
    return 'Host đang tắt hoặc không kết nối được.';
  }
  return 'Có lỗi chưa rõ nguyên nhân. Hãy thử lại.';
}
