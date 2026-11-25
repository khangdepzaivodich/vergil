# Spec Delta: Customizable Snip Global Shortcut (`Alt+Q`)

Status: implemented
References:
- [SPEC-desktop-watcher.md](./SPEC-desktop-watcher.md)
- [SPEC-ui-web-demo.md](./SPEC-ui-web-demo.md)

## Assumptions
1. Người dùng sẽ nhấn trực tiếp tổ hợp phím trên UI (key-recorder mode) thay vì gõ tay chuỗi phím tắt.
2. Tổ hợp phím hợp lệ phải có ít nhất 1 phím modifier (`Alt`, `Ctrl`, `Shift`, hoặc `Super`/`Win`) + 1 phím chính (`A–Z`, `0–9`, `F1–F12`), không cho phép bind phím đơn lẻ (như chỉ `Q`) hoặc phím trùng `Esc` để tránh gõ chữ bị kích hoạt nhầm.
3. Cấu hình phím tắt được lưu bền vững trên máy (local config / `rusqlite` hoặc file config trong app data dir) để khi khởi động lại app vẫn tự đăng ký đúng phím đã chọn, mặc định là `Alt+Q`.

## Objective
Cho phép người dùng xem và thay đổi phím tắt toàn cục cho tính năng **Chụp vùng kiểm tra (Vergil Snip)** ngay trong tab **Cài đặt**, mặc định là `Alt+Q`, áp dụng ngay lập tức mà không cần khởi động lại app.

## Current Behavior
- Trong [snip_capture.rs](../apps/desktop/src-tauri/src/snip_capture.rs#L18), phím tắt được hardcode là `pub const SNIP_SHORTCUT: &str = "Alt+Q";` và chỉ đăng ký một lần lúc khởi động ở `register_snip_shortcut`.
- Trong [SettingsView.tsx](../apps/web/src/views/SettingsView.tsx), tab **Cài đặt** mới có các category hiện tại (`Giao diện`, `Hệ thống`), chưa có category **Phím tắt**.

## New Behavior
1. **UI (`SettingsView.tsx`)**:
   - Thêm category mới **Phím tắt** (cùng style card với `Giao diện` / `Hệ thống`).
   - Có dòng **Chụp vùng kiểm tra (Snip)**:
     - Hiển thị badge tổ hợp phím hiện tại (mặc định `Alt+Q`).
     - Nút **Đổi phím tắt** (khi bấm chuyển sang trạng thái chờ *"Nhấn tổ hợp phím mới... (Esc để hủy)"*, ghi nhận `Ctrl`/`Alt`/`Shift` + phím chính).
     - Nút **Mặc định** để đặt lại về `Alt+Q`.
     - Hiển thị thông báo lỗi rõ ràng nếu tổ hợp phím không hợp lệ hoặc đang bị ứng dụng khác trên Windows chiếm quyền (`tauri-plugin-global-shortcut` báo lỗi), đồng thời giữ nguyên phím cũ.
2. **Backend Tauri (`snip_capture.rs` & `lib.rs`)**:
   - Thêm Tauri commands:
     - `get_snip_shortcut() -> Result<String, String>`
     - `set_snip_shortcut(shortcut: String) -> Result<String, String>`
   - Khi `set_snip_shortcut` được gọi:
     - Validate định dạng shortcut hợp lệ.
     - Unregister shortcut cũ (nếu đang đăng ký), đăng ký shortcut mới qua `tauri-plugin-global-shortcut`.
     - Nếu đăng ký shortcut mới thất bại (ví dụ trùng phím hệ thống/ứng dụng khác), tự khôi phục đăng ký lại shortcut cũ và trả lỗi về UI.
     - Lưu shortcut mới xuống ổ đĩa (app config file trong `app_config_dir`) để nạp lại ở lần mở app tiếp theo.

## Success Criteria
- [ ] Tab **Cài đặt** hiển thị category **Phím tắt** với phím mặc định là `Alt+Q`.
- [ ] Đổi phím tắt (ví dụ `Ctrl+Shift+S` hoặc `Alt+W`) có hiệu lực ngay lập tức: bấm phím mới mở được `SnipView`, phím cũ không còn kích hoạt.
- [ ] Bấm **Mặc định** trả phím tắt về `Alt+Q` và hoạt động ngay.
- [ ] Tắt và mở lại app desktop vẫn giữ phím tắt đã bind.
- [ ] Nếu shortcut mới không hợp lệ hoặc bị ứng dụng khác chiếm, UI báo lỗi rõ ràng và phím cũ vẫn hoạt động bình thường.
- [ ] `cargo clippy -- -D warnings`, `cargo test`, `pnpm run lint`, `pnpm run typecheck`, `pnpm run build:web` pass.

## Boundaries
- **Always:** Giữ nguyên toàn bộ luồng `start_snip_session` / `SnipView` đã hoạt động; rollback về shortcut cũ nếu đăng ký shortcut mới thất bại.
- **Ask first:** Thêm crate/dependency mới vào `Cargo.toml` hoặc `package.json` (không cần thiết cho tính năng này).
- **Never:** Cho phép bind phím đơn lẻ không có modifier hoặc cho phép bind `Escape`.

## Out of Scope (Deferred)
- Bind phím tắt cho các hành động khác ngoài `Snip` (V2).
- Chỉnh sửa phím tắt qua file JSON thủ công từ UI.

## Open Questions
1. Bạn muốn cho phép giữ `Alt+Q` làm mặc định và hỗ trợ mọi tổ hợp `Ctrl` / `Alt` / `Shift` + chữ/số/`F1–F12` đúng không?
2. Nếu phím mới đang bị app khác chiếm (Windows không cho đăng ký), app giữ nguyên phím cũ và hiện thông báo đỏ ngay dưới dòng cài đặt là hợp ý bạn chứ?
