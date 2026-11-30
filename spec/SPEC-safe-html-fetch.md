# Spec Delta: Safe Public HTML Fetcher (`HTML_FETCH_ENABLED`)

Status: implemented

## Objective

Cho phép `ContentAgent` và `FormVisualAgent` tự động tải và phân tích nội dung HTML công khai khi nhận yêu cầu quét URL chưa có `htmlSnippet` hoặc `extractedText` (như luồng đọc URL + tiêu đề tab qua Windows UI Automation từ `desktop-watcher` mà không cần cài Browser Extension), giữ vững cam kết độ trễ `< 4 giây` (`US-20`) và tuân thủ nguyên tắc chống SSRF.

## Behavior & Guardrails

1. **Cờ cấu hình `HTML_FETCH_ENABLED` (`DetectorConfig`):**
   - `DetectorConfig::from_env()` đọc biến `HTML_FETCH_ENABLED` (mặc định `true`).
   - `DetectorConfig::default()` giữ `html_fetch_enabled = false` để các unit tests offline mặc định không phát sinh kết nối mạng ngoài.
2. **Tài nguyên dùng chung (`PageFetcher`):**
   - Khởi tạo một instance `Arc<PageFetcher>` dùng chung cho cả `ContentAgent` và `FormVisualAgent` trong `build_orchestrator_with_threats`.
   - Hỗ trợ **single-flight coalescing** (`OnceCell` theo URL đã bỏ fragment `#...`) + cache TTL `5 phút` (tối đa `512` mục) để hai agent chạy song song chỉ phát **duy nhất 1 HTTP GET** cho mỗi URL.
   - Giới hạn song song tối đa `8` lượt tải (`Semaphore`), timeout tối đa `750ms`, bỏ qua nếu thời gian còn lại trong deadline sau khi tải không đủ `850ms` cho bước suy luận LLM.
3. **Chống SSRF 2 tầng & Bảo mật:**
   - Tầng 1: kiểm tra bằng `shared_contract::validate_public_http_url` (loại bỏ `localhost`, `.local`, `.internal`, IP riêng/loopback/cloud metadata `169.254.169.254`, URL chứa thông tin đăng nhập).
   - Bỏ qua các domain chính thức đã xác thực khi dùng HTTPS (`is_official_domain`) để giữ tốc độ `< 1ms`.
   - Tầng 2: phân giải DNS trước khi kết nối (`lookup_host`) và hủy bỏ nếu có bất kỳ IP nào thuộc `shared_contract::is_private_or_reserved_ip` (chống DNS rebinding).
   - Cấu hình `reqwest::redirect::Policy::none()` (tuyệt đối không follow HTTP redirect tự do).
   - Chỉ đọc response có `Content-Type` là `text/html` hoặc `application/xhtml+xml` và dừng đọc stream ngay khi chạm ngưỡng `48 KB` (`48_000` bytes).
4. **Trích lọc tín hiệu an toàn (`extract_page_signals`):**
   - Loại bỏ `<script>`, `<style>`, `<svg>`, `<noscript>` và comment HTML.
   - Trích `<title>`, `visible_text` (`<= 4_000` ký tự) cho `ContentAgent` (vẫn qua `guardrails::wrap_untrusted` + `redact_sensitive_text`).
   - Trích `form_html_snippet` (`<= 4_000` ký tự) gồm các thẻ `<form>`, `<input>`, `<button>`, `<select>`, `<textarea>`, `<label>` với tập thuộc tính bảo mật được giữ lại (`action`, `method`, `type`, `name`, `id`, `placeholder`, `autocomplete`, `maxlength`, `aria-label`, `pattern`).
   - Nếu trang công khai không có bất kỳ `<form>` hoặc `<input>` nào, `form_html_snippet` trả `None` và `FormVisualAgent` trả `score = 0, confidence = 0.0` mà không gọi LLM.
