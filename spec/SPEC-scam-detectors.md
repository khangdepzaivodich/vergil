# Spec: scam-detectors — V1

> **Owner:** Khang · **Module id:** `scam-detectors` · **Depends on:** `shared-contract`, `agent-harness`  
> **User Stories:** MVP (`Must`): `US-10`, `US-11`, `US-12`, `US-16`, `US-17`, `US-18`, `US-19` · Sau MVP (`Should`): `US-09`

## Objective

Triển khai 4 agent phát hiện lừa đảo chuyên biệt cho bối cảnh Việt Nam (`crates/scam-detectors`) và đấu nối hoàn chỉnh vào endpoint `POST /api/v1/scans` của `crates/backend-server`:

1. **Domain Agent (`US-10`, `US-16`, `US-22`, sau MVP `US-09`):** Phân tích URL, phát hiện tên miền giả mạo (lookalike/homograph/punycode/subdomain spoofing) đối chiếu bộ thương hiệu Việt Nam trọng yếu, đối chiếu danh sách đen/trắng cộng đồng (`ThreatLookup`), kiểm tra tuổi domain (RDAP kèm cache TTL 15 phút), kiểm tra chứng chỉ TLS/SSL trực tiếp (`TLS_CERTIFICATE_INVALID` khi `network_enrichment` bật), và phát hiện cloaking (V1.1).
2. **Content & Chat Agent (`US-11`, `US-17`):** Phân tích ngôn ngữ thao túng tâm lý tiếng Việt bằng `LlmProvider` thật (tuyệt đối không giả lập bằng regex hardcode) trên **cả 3 nguồn**: nội dung trang web (`URL.pageTitle`, `URL.extractedText`), tin nhắn Zalo/WhatsApp (`CHAT.text`, `CHAT.sourceApp`), và văn bản trích từ file PDF (`FILE.extractedPdfText`), kèm tín hiệu ngữ cảnh có cấu trúc (`FILE.isDoubleExtension`, `URL.activeRemoteTools`). Mọi văn bản đều đi qua `redact_sensitive_text` để che mã OTP, số thẻ, token nhạy cảm trước khi gọi LLM và không bao giờ lưu văn bản thô vào PostgreSQL.
3. **Form/Visual Agent (`US-12`, `US-18`):** Phát hiện form thu thập OTP/mật khẩu/số thẻ nguy hiểm từ `htmlSnippet` và phát hiện giao diện/biên lai chuyển khoản (bill) giả mạo ngân hàng/MoMo/Shopee từ ảnh chụp web (`screenshotBase64`) hoặc ảnh chụp khung chat (`imageBase64`) bằng Vision model qua `LlmProvider`.
4. **Explainer Agent (`US-19`):** Tổng hợp bằng chứng từ 3 agent trên bằng `LlmProvider`, viết cảnh báo tiếng Việt dễ hiểu cho người dùng phổ thông (`headlineVi`, `explanationVi`, `reasonsVi`), tạo `shareableSummaryVi` sẵn sàng cho nút hỏi người thân (`US-05`), và sinh **1–2 câu hỏi kiểm chứng nhanh** (`verifyQuestions`) gắn sát kịch bản đang gặp. Khi provider chưa cấu hình/lỗi/timeout, trả lỗi trung thực qua `HarnessError` (`503`/`504`), không bịa câu giải thích fallback giả.

## Tech Stack

- **Crate:** `crates/scam-detectors` (`#![forbid(unsafe_code)]`, kế thừa `[workspace.lints]`).
- **Dependencies:**
  - `shared-contract`, `agent-harness` (workspace path)
  - `tokio` `1.x`, `async-trait` `0.1`, `serde` `1.x`, `serde_json` `1.x`
  - `url` `2.x`, `idna` `1.x` (giải mã punycode / phát hiện homograph)
  - `strsim` `0.11` (khoảng cách Levenshtein / Jaro-Winkler cho lookalike)
  - `reqwest` `0.12` (`json`, `rustls-tls`, không follow redirect khi kiểm tra URL công khai)
  - `regex` `1.x`, `chrono` `0.4`, `tracing` `0.1`
- **Tích hợp server:** Đấu nối `ScanService` vào `crates/backend-server/src/routes.rs` thay stub `501 NOT_IMPLEMENTED` tại `POST /api/v1/scans`.

## Commands

```powershell
cargo fmt --all -- --check
cargo clippy -p scam-detectors -p backend-server --all-targets -- -D warnings
cargo test -p scam-detectors
cargo test -p backend-server
```

## Project Structure

```text
crates/scam-detectors/
├── Cargo.toml
├── src/
│   ├── lib.rs                    # Public exports + build_default_orchestrator()
│   ├── brands_vn.rs              # Danh sách thương hiệu VN chính thức (ngân hàng, ví, TMĐT, cơ quan nhà nước)
│   ├── lookalike.rs              # Thuật toán phát hiện lookalike: punycode, confusables, edit-distance, brand-in-subdomain
│   ├── domain_agent.rs           # DomainAgent (US-10, US-16): URL + lookalike + RDAP age + TLS + in-memory cache
│   ├── content_chat_agent.rs     # ContentChatAgent (US-11, US-17): Vietnamese social engineering rules + LLM
│   ├── form_visual_agent.rs      # FormVisualAgent (US-12, US-18): HTML form heuristics + Vision LLM
│   ├── explainer_agent.rs        # ExplainerAgent (US-19): LLM synthesis + deterministic Vietnamese fallback
│   └── cloaking.rs               # [V1.1 / US-09] Safe SSRF-guarded fetch & DOM/text diff detector
└── tests/
    ├── lookalike_tests.rs        # Bộ test tên miền thật vs giả mạo VN (positive & false-positive checks)
    ├── domain_agent_tests.rs     # DomainAgent + mock RDAP/SSL + cache + timeout
    ├── content_chat_tests.rs     # Kịch bản lừa đảo VN: OTP, công an, hoàn thuế, cài APK, và tin nhắn bình thường
    ├── form_visual_tests.rs      # HTML OTP form trên domain lạ vs chính thức + ảnh chụp Vision mock
    └── explainer_tests.rs        # Đảm bảo luôn sinh 1–2 verifyQuestions + shareableSummaryVi
```

## Detection Rules & Agent Specifications

### 1. Bộ thương hiệu Việt Nam cốt lõi (`brands_vn.rs`)
- **Ngân hàng:** `vietcombank.com.vn`, `techcombank.com`, `bidv.com.vn`, `agribank.com.vn`, `mbbank.com.vn`, `vpbank.com.vn`, `acb.com.vn`, `tpb.vn`, `sacombank.com.vn`, `vib.com.vn`, `shb.com.vn`, `ocb.com.vn`, `hdbank.com.vn`.
- **Ví điện tử & Thanh toán:** `momo.vn`, `zalopay.vn`, `vnpay.vn`, `viettelmoney.vn`, `shopeepay.vn`.
- **TMĐT & Dịch vụ công:** `shopee.vn`, `lazada.vn`, `tiki.vn`, `dichvucong.gov.vn`, `gdt.gov.vn`, `vneid.gov.vn`, `baohiemxahoi.gov.vn`.

### 2. Domain Agent (`US-10`, `US-16`)
- Trích toàn bộ URL cần kiểm tra: `input.url` (kênh `URL`) hoặc `input.extracted_urls` (kênh `CHAT`/`FILE`).
- **Tầng xác định nhanh (`< 5ms`, offline):**
  - Chuẩn hóa punycode (`xn--`), phát hiện ký tự đồng dạng Cyrillic/Unicode (`mоmо.vn` dùng chữ `о` Cyrillic).
  - So sánh khoảng cách chỉnh sửa (Levenshtein `<= 2`) và kiểm tra biến thể gạch nối/hậu tố (`momo-vn.com`, `vcb-xacnhan.com`, `shopee-qua.xyz`, `vietcombank.com.vn.evil.top`).
  - Đối chiếu exact match domain chính thức → gắn signal `OFFICIAL_VERIFIED_DOMAIN` (giảm false positive).
  - Kiểm tra TLD rủi ro cao (`.xyz`, `.top`, `.vip`, `.icu`, `.click`, `.tk`) kết hợp từ khóa tài chính/chính phủ.
- **Tầng mạng có timeout chặt (`<= 800ms`, có cache TTL 15 phút):**
  - Gọi `shared_contract::validate_public_http_url()` trước mọi kết nối outbound (chống SSRF).
  - Tra tuổi domain qua RDAP (`domain_age_days < 30` → signal `NEWLY_REGISTERED_DOMAIN`).
  - Kiểm tra kết nối HTTPS/TLS (trang không dùng HTTPS hoặc cert lỗi/tự ký khi có từ khóa đăng nhập/ngân hàng → tăng điểm rủi ro).
  - Nếu RDAP/TLS timeout, giữ nguyên điểm từ tầng lookalike/URL mà không chặn pipeline.

### 3. Content & Chat Agent (`US-11`, `US-17`)
- Áp dụng cho cả 3 nguồn dữ liệu:
  - `URL`: `page_title`, `extracted_text`, và ngữ cảnh hệ thống `active_remote_tools` (`REMOTE_ACCESS_BANK_COMBO`).
  - `CHAT` (Zalo, WhatsApp, Telegram, Messenger): `text` và `source_app`.
  - `FILE`: `extracted_pdf_text` và cờ cấu trúc `is_double_extension` (`DOUBLE_EXTENSION_EXECUTABLE`).
- **Phân tích thuần LLM + Guardrails (không dùng regex hardcode giả AI):**
  - Toàn bộ văn bản đi qua `guardrails::wrap_untrusted(...)` để che PII (`redact_sensitive_text`: ẩn OTP 6 số, số thẻ 16 số, Bearer token) và bọc thẻ chống prompt-injection trước khi gửi tới `LlmProvider`.
  - Prompt hệ thống tiếng Việt hướng dẫn mô hình nhận diện thao túng tâm lý và trả về tín hiệu chuẩn (`OTP_CARD_HARVEST`, `URGENCY_COERCION`, `IMPERSONATION_AUTHORITY`, `MALICIOUS_APP_INSTALL`, `FAKE_PRIZE_OR_REFUND`) kèm `score`, `confidence`, `summaryVi`.
  - Nếu `LlmProvider` lỗi hoặc chưa cấu hình, propagate lỗi trung thực (`HarnessError`), không âm thầm nuốt lỗi hay rơi về regex giả.

### 4. Form/Visual Agent (`US-12`, `US-18`)
- **Phân tích HTML (`htmlSnippet`) và hình ảnh (`screenshotBase64`, `imageBase64`):** gửi trực tiếp qua `LlmProvider` (bật `use_vision_model = true` khi có ảnh đính kèm) để phát hiện form thu thập OTP/mật khẩu/số thẻ trên domain lạ, giao diện giả mạo ngân hàng/MoMo/Shopee, và biên lai chuyển khoản (bill) chỉnh sửa/giả mạo.
- Nếu không có cả `htmlSnippet` lẫn ảnh → trả về kết quả không áp dụng ngay lập tức (`< 1ms`, `confidence = 0.0`, không gọi LLM).

### 5. Explainer Agent (`US-19`)
- Tổng hợp `AgentFinding[]` + điểm `riskScore` + `riskLevel` đã hợp nhất từ `RiskFusionPolicy` (`US-23`).
- Sinh JSON đầu ra tiếng Việt súc tích, không thuật ngữ kỹ thuật khó hiểu:
  - `headlineVi` (`<= 120` ký tự)
  - `explanationVi` (`<= 400` ký tự)
  - `reasonsVi` (`1..=4` gạch đầu dòng ngắn gọn)
  - `verifyQuestions` (`1..=2` câu hỏi thực tế kèm `safeAnswerHintVi` khi `riskLevel >= MEDIUM`)
  - `shareableSummaryVi`: bản tóm tắt không chứa PII sẵn sàng để người dùng bấm copy gửi Zalo hỏi người thân (`US-05`).
- Validate cấu trúc đầu ra và propagate lỗi trung thực khi provider lỗi/timeout, tuyệt đối không dùng câu giải thích fallback hardcode.

## Code Style

```rust
#![forbid(unsafe_code)]

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookalikeMatch {
    pub matched_brand: &'static str,
    pub official_domain: &'static str,
    pub reason_code: &'static str,
    pub score: u8,
}

pub fn detect_lookalike(host: &str) -> Option<LookalikeMatch> {
    // 1. Normalize punycode & confusables
    // 2. Skip exact official domain / verified subdomains
    // 3. Check subdomain spoofing, hyphenated brand variants, and edit distance <= 2
    let _ = host;
    None
}
```

## Testing Strategy

- **False-positive regression suite (bắt buộc):** Tập test ít nhất 15 trường hợp **an toàn** (domain chính thức `momo.vn`, `vcbdigibank.vietcombank.com.vn`, `shopee.vn`, tin nhắn chat bình thường nhắc từ "chuyển khoản" không có thúc giục/OTP, hóa đơn PDF sạch) phải cho `RiskLevel::Low` (`riskScore < 35`).
- **True-positive scam suite (bắt buộc):** Tập test ít nhất 15 kịch bản **lừa đảo VN thật** (`momo-vn.com`, `vietcombank-xacminh.xyz`, `xn--mmo-...`, chat Zalo đòi OTP, tin nhắn giả công an cài `.apk`, file `HoaDon.pdf.exe`, trang ngân hàng chạy kèm `AnyDesk.exe`, HTML form OTP trên domain lạ) phải cho `HIGH` hoặc `CRITICAL`.
- **End-to-end API test trong `backend-server`:** `POST /api/v1/scans` trả `200 ScanReport` hợp lệ schema `shared-contract`, hoàn tất `< 4s` với mock `LlmProvider`.

## Boundaries

- **Always:** Gọi `validate_public_http_url()` trước mọi outbound fetch (RDAP/TLS/cloaking); che PII trước khi gọi LLM; đảm bảo false-positive suite pass 100%.
- **Ask first:** Thêm dịch vụ tra cứu bên ngoài trả phí (VirusTotal, Safe Browsing API) hoặc bật outbound fetch HTML mặc định khi chưa có rate-limit.
- **Never:** Follow redirect tự do trên URL người dùng gửi lên (nguy cơ SSRF); lưu ảnh chụp gốc hoặc raw OTP xuống log hay DB; trả lời tiếng Anh cho `headlineVi`/`explanationVi`/`verifyQuestions`.

## Success Criteria

1. `detect_lookalike` nhận diện đúng `momo-vn.com`, homograph punycode, subdomain giả mạo và không báo nhầm cho toàn bộ danh sách domain chính thức trong `brands_vn.rs`.
2. Cả 4 agent (`Domain`, `Content/Chat`, `Form/Visual`, `Explainer`) chạy song song qua `agent-harness` và trả `ScanReport` đầy đủ tại `POST /api/v1/scans` trong `< 4s`.
3. Mỗi cảnh báo rủi ro `MEDIUM`/`HIGH`/`CRITICAL` luôn có `1..=2` câu hỏi kiểm chứng tiếng Việt và `shareableSummaryVi`.
4. `cargo clippy --workspace --all-targets -- -D warnings` và `cargo test --workspace` pass 100%.

## Out of Scope (Deferred)

- **Phát hiện cloaking (`US-09`):** Triển khai ở V1.1 ngay sau khi MVP 4 agent chạy ổn định (module `cloaking.rs` giữ sẵn interface).
- **Trích xuất văn bản PDF từ file nhị phân:** Thực hiện ở phía máy người dùng trong `desktop-watcher` (`US-29`) rồi gửi `extractedPdfText` + `extractedUrls` lên backend để tránh upload file nhị phân nặng và bảo vệ quyền riêng tư.
- **Học ngưỡng từ phản hồi người dùng (`US-22`):** Thuộc `SPEC-feedback-intel.md`.

## Open Questions

1. Trong ngày demo cho Ban giám khảo (`US-15`), bạn muốn tích hợp sẵn tra cứu RDAP thật có timeout `800ms` (kèm fallback nếu mạng hội trường chặn), hay cho phép bật/tắt tra cứu mạng bằng cờ `DOMAIN_NETWORK_ENRICHMENT=true|false`?
