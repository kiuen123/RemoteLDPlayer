# MyLDRemote

Kế hoạch dự án: `PLAN.html`. Sửa thẳng vào file này, không tạo bản sao.

## Cách làm việc (áp dụng cho mọi phiên)

- Dùng tất cả skill của dự án phù hợp với việc đang làm, theo bảng bên dưới.
- Phần nào làm song song được thì gọi subagent, không cần hỏi lại. Hai subagent không sửa cùng một file.
- Phân tích xong, việc nhẹ tới trung bình nhẹ thì giao cho Antigravity qua `agent-desktop`: project `MyCode`, đoạn chat `Remote LDPlayer`, model Helium High. Được tự đưa cửa sổ lên, gõ và gửi, không cần hỏi từng lần. Việc quan trọng hoặc cần kiểm tra kỹ thì tự làm.
- Viết thẳng toàn bộ prompt vào khung chat của Antigravity. Không tạo file để Antigravity đọc đề bài.
- Trước mỗi lần giao, kiểm tra Antigravity:
  1. Limit tuần hoặc limit giờ còn dưới 10%: không giao, tự làm.
  2. Context window của đoạn chat đã dùng từ 85% trở lên: chạy lệnh compact, chờ xong rồi mới giao.
- Antigravity làm xong thì xem lại thay đổi và chạy kiểm tra trước khi báo hoàn thành.

## Dùng skill nào

| Việc | Dùng |
|---|---|
| Bắt đầu phiên, chọn skill | `using-superpowers` |
| Tính năng mới, thay đổi lớn | `brainstorming`, `writing-plans`, `executing-plans` |
| Viết code | `karpathy-guidelines`, `ponytail`; rà lại bằng `ponytail-review` |
| Sửa lỗi | `systematic-debugging`, rồi `test-driven-development` |
| Trước khi báo xong | `verification-before-completion` |
| Rust Agent | `rust-patterns`, `rust-testing`, `latency-critical-systems` |
| Giao thức, REST | `contract-first`, `api-design` |
| Angular | `angular-developer`, `e2e-testing` |
| Android | `kotlin-patterns`, `kotlin-coroutines-flows`, `kotlin-testing`, `android-clean-architecture` |
| Dockerfile, `compose.yaml` | `docker-patterns` |
| Test giao diện `ldr-host` trên Windows | `windows-desktop-e2e`; không chạy lên cửa sổ LDPlayer |
| Giao diện | `design-taste-frontend`; chỉ dùng `hallmark` khi được gọi tên |
| Biểu đồ | `diagram-design` |

- Việc nhỏ, rõ ràng thì làm luôn, không cần brainstorming hay viết kế hoạch. Quy tắc này thắng `using-superpowers`.
- Quy tắc giao diện trong `PLAN.html` thắng mọi skill thiết kế.
- `caveman` chỉ bật khi người dùng gọi. Tài liệu và commit luôn viết câu đầy đủ.
- Tên dạng `superpowers:x` trong skill nghĩa là skill `x` của dự án.
- `agent-desktop`: không thao tác lên cửa sổ LDPlayer đang chạy nếu người dùng chưa yêu cầu.

## Công cụ

- `codegraph`: tìm và hiểu code. Chạy `codegraph init` một lần khi đã có mã nguồn.
- `serena`: đổi tên, sửa theo symbol, tìm nơi tham chiếu.
- `context-mode`: xử lý output hoặc file rất lớn. Lệnh thường dùng Bash; `rtk` tự rút gọn output. Cần output đầy đủ thì chạy `rtk proxy <lệnh>`.

## Nguồn skill (bản chép ngày 2026-12-24)

ECC `88e768f`, andrej-karpathy-skills `2c60614`, ponytail `c018488`, caveman `95227c7`, superpowers `522986d`, diagram-design `aadb033`, taste-skill `bada7b7` (bỏ Stop hook và ảnh mẫu), hallmark `04977e1`, agency-agents `20fd2f1` (trong `.claude/agents`), agent-reach `1571cbd`, agent-desktop `433a9ca`, context-mode `b995269`.
