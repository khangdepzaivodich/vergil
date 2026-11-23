# Spec: scam-detectors — V1

> **Owner:** Khang · **Module id:** `scam-detectors` · **Depends on:** `shared-contract`, `agent-harness`  
> **User Stories:** MVP (`Must`): `US-10`, `US-11`, `US-12`, `US-16`, `US-17`, `US-18`, `US-19` · Sau MVP (`Should`): `US-09`

## Objective

Triển khai 4 agent phát hiện lừa đảo chuyên biệt cho bối cảnh Việt Nam (`crates/scam-detectors`) và đấu nối hoàn chỉnh vào endpoint `POST /api/v1/scans` của `crates/backend-server`:

1. **Domain Agent (`US-10`, `US-16`, sau MVP `US-09`):** Phân tích URL, phát hiện tên miền giả mạo (lookalike/homograph/punycode/subdomain spoofing) đối chiếu bộ thương hiệu Việt Nam trọng yếu, kiểm tra tuổi domain (RDAP/WHOIS kèm cache TTL), kiểm tra chứng chỉ TLS/SSL, và phát hiện cloaking (V1.1).
2. **Content Agent (`US-11`, `US-17` — Privacy-First):** Phân tích ngôn ngữ thao túng tâm lý tiếng Việt trên **nội dung trang web (`URL.pageTitle`, `URL.extractedText`) và văn bản trích từ file PDF (`FILE.extractedPdfText`)** (thúc giục chuyển khoản gấp, yêu cầu OTP/thẻ, giả danh công an/thuế/ngân hàng, dụ cài file `.apk`/app lạ). **Quyết định bảo mật riêng tư:** Không phân tích hay gửi nội dung đoạn chat cá nhân (`ScanInput::Chat.text`) lên LLM/backend; với payload `CHAT`, hệ thống chỉ kiểm tra các URL đính kèm (`extractedUrls`) qua `DomainAgent` hoặc ảnh giao diện/bill người dùng chủ động chụp (`imageBase64`) qua `FormVisualAgent`.
3. **Form/Visual Agent (`US-12`, `US-18`):** Phát hiện form thu thập OTP/mật khẩu/số thẻ nguy hiểm từ `htmlSnippet` và phát hiện giao diện/biên lai chuyển khoản (bill) giả mạo ngân hàng/MoMo/Shopee từ ảnh chụp (`screenshotBase64`, `imageBase64`) bằng Vision model.
4. **Explainer Agent (`US-19`):** Tổng hợp bằng chứng từ 3 agent trên, viết cảnh báo tiếng Việt dễ hiểu cho người dùng phổ thông (`headlineVi`, `explanationVi`, `reasonsVi`), tạo `shareableSummaryVi` sẵn sàng cho nút hỏi người thân (`US-05`), và sinh **1–2 câu hỏi kiểm chứng nhanh** (`verifyQuestions`) gắn sát kịch bản đang gặp.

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

### 3. Content Agent (`US-11`, `US-17` — Privacy-First)
- Áp dụng **chỉ** cho `URL.extracted_text`, `URL.page_title`, và `FILE.extracted_pdf_text` (kèm cờ `FILE.is_double_extension` và `URL.active_remote_tools`).
- **Bảo vệ quyền riêng tư người dùng:** Bỏ qua hoàn toàn `CHAT.text` (không trích xuất, không lưu, không gửi nội dung tin nhắn cá nhân ra LLM). Nếu nhận `ScanInput::Chat`, chỉ để `DomainAgent` phân tích `extracted_urls` (nếu có) và `FormVisualAgent` phân tích `image_base64` (nếu người dùng chủ động chụp bill/giao diện).
- **Tín hiệu rule-based tiếng Việt (chạy trước, `< 5ms`):**
  - Nhóm `OTP_CARD_HARVEST`: yêu cầu đọc/gửi/nhập mã OTP, số thẻ, CVV, mật khẩu ngân hàng.
  - Nhóm `URGENCY_COERCION`: "chuyển khoản gấp", "khóa tài khoản trong X phút", "lệnh bắt/triệu tập công an", "xác minh VNeID cấp tốc".
  - Nhóm `MALICIOUS_APP_INSTALL`: dụ tải file `.apk`, "cài ứng dụng dịch vụ công/thuế", "tắt Play Protect".
  - Nhóm `REMOTE_ACCESS_COMBO`: nếu `active_remote_tools` chứa `AnyDesk`/`UltraViewer`/`TeamViewer` kết hợp ngữ cảnh ngân hàng/ví → ép tối thiểu `HIGH`/`CRITICAL`.
- **Tầng LLM (`LlmProvider`):** gửi văn bản đã che PII (`redact_sensitive_text`) với prompt tiếng Việt chuyên biệt phân tích thao túng tâm lý, trả JSON `AgentFinding` chuẩn; hợp nhất với tín hiệu rule-based.

### 4. Form/Visual Agent (`US-12`, `US-18`)
- **Phân tích HTML (`htmlSnippet`):** phát hiện `<input>` kiểu `password`, `otp`, `cvv`, `card`, `pin` hoặc form đăng nhập ngân hàng trên domain **không phải** `OFFICIAL_VERIFIED_DOMAIN`.
- **Phân tích hình ảnh (`screenshotBase64`, `imageBase64`):** gửi qua `LlmProvider` với `OPENAI_COMPAT_VISION_MODEL` để phát hiện:
  - Giao diện giả mạo trang đăng nhập ngân hàng/MoMo/Shopee.
  - Biên lai chuyển khoản (bill) có dấu hiệu chỉnh sửa/giả mạo, ảnh QR dẫn tới trang thu thập thông tin.
  - Nếu không có cả `htmlSnippet` lẫn ảnh → trả về kết quả không áp dụng ngay lập tức (`< 1ms`, không gọi LLM).

### 5. Explainer Agent (`US-19`)
- Tổng hợp `AgentFinding[]` + điểm `riskScore` + `riskLevel` đã hợp nhất.
- Sinh JSON đầu ra tiếng Việt súc tích, không thuật ngữ kỹ thuật khó hiểu:
  - `headlineVi` (`<= 120` ký tự)
  - `explanationVi` (`<= 400` ký tự)
  - `reasonsVi` (`1..=4` gạch đầu dòng ngắn gọn)
  - `verifyQuestions` (`1..=2` câu hỏi thực tế kèm `safeAnswerHintVi`, ví dụ: *"Người này có đang hối thúc bạn chuyển tiền hoặc đọc mã OTP gấp không?"*)
  - `shareableSummaryVi`: bản tóm tắt không chứa PII sẵn sàng để người dùng bấm copy gửi Zalo hỏi người thân (`US-05`).
- Nếu LLM timeout/lỗi: tự động sinh đầy đủ 5 trường trên bằng template tiếng Việt ánh xạ từ `signals[]` đã phát hiện.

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
