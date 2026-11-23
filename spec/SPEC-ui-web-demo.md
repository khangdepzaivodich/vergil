# Spec: ui-web-demo — V1

> **Owner:** Chương · **Module id:** `ui-web-demo` · **Depends on:** `shared-contract`  
> **User Stories:** MVP (`Must`): `US-02`, `US-03`, `US-05`, `US-07`, `US-15` · Sau MVP (`Should`/`Could`): `US-08`, `US-14`, `US-27`

## Objective

Xây dựng giao diện người dùng dùng chung (`apps/web`) phục vụ **cả hai chế độ trên cùng một codebase**:
1. **Desktop UI bên trong Tauri v2 (`client.runtime === "TAURI_DESKTOP"`):** Cửa sổ Dashboard cá nhân, cửa sổ Overlay chắn rủi ro cao (`US-04`/`US-05`), Toast cảnh báo nhẹ không cướp thao tác (`US-15`), và màn hình cài đặt/onboarding (`US-06`, `US-13`, `US-14`).
2. **Web Demo trực tuyến cho Ban giám khảo (`client.runtime === "WEB_HTTP"` — `US-15`):** Giao diện trải nghiệm trực tiếp trên trình duyệt mà không cần cài app desktop — cho phép Ban giám khảo bấm thử các kịch bản lừa đảo dựng sẵn (link giả MoMo, đoạn chat Zalo đòi OTP, ảnh chụp bill giả, file `.pdf.exe`) hoặc tự dán URL/tin nhắn/tải ảnh lên để gọi thẳng Rust Backend và xem cảnh báo + giải thích + câu hỏi kiểm chứng thời gian thực.

**Người dùng cuối:** Người dùng phổ thông Việt Nam (kể cả người lớn tuổi cần chữ rõ, giải thích dễ hiểu, không hoảng loạn) và Ban giám khảo cuộc thi (cần trải nghiệm mượt, rõ tác động ngay trong 60 giây).

## Tech Stack

- **Package:** `apps/web` (`@vergil/web`) trong pnpm monorepo.
- **Core:** React `19.x`, TypeScript `5.8` (`strict: true`, `noUncheckedIndexedAccess: true`), Vite `6.x`, Tailwind CSS `4.x`.
- **Shared Contract:** `@vergil/contracts` (`workspace:*`) — bắt buộc dùng `createVergilClient`, Zod-validated types (`ScanReport`, `RiskLevel`, `VerifyQuestion`, `ProtectionStatus`, `MonthlyStats`) và `VergilApiError`.
- **Icons & Routing:** `lucide-react` (biểu tượng sắc nét, nhẹ), routing tối giản bằng hash/pathname (`/` Dashboard/Demo, `/overlay`, `/toast`, `/snip`) để hoạt động mượt cả trên static hosting (Vercel/Cloudflare Pages) lẫn Tauri `frontendDist`.
- **Testing & Linting:** ESLint `9.x` (`@typescript-eslint/no-explicit-any: error`), Vitest `5.x` + `@testing-library/react` + `jsdom`.

## Commands

```powershell
# Chạy Web Demo ở chế độ dev
pnpm --filter @vergil/web dev

# Quality gates bắt buộc trước khi commit/PR
pnpm --filter @vergil/web lint
pnpm --filter @vergil/web typecheck
pnpm --filter @vergil/web test
pnpm --filter @vergil/web build
```

## Project Structure

```text
apps/web/
├── package.json
├── tsconfig.json
├── vite.config.ts
├── eslint.config.js
├── index.html
└── src/
    ├── main.tsx
    ├── App.tsx                         # Router nhận diện Desktop vs Web Demo + lắng nghe Tauri events
    ├── index.css                       # Tailwind theme & design tokens (tương phản WCAG AA)
    ├── hooks/
    │   ├── useVergilClient.ts          # Khởi tạo VergilClient (Tauri IPC vs HTTP Web Demo) + clientId cục bộ
    │   └── useTauriAlerts.ts           # Lắng nghe vergil://scan-started, scan-completed, protection-changed
    ├── components/
    │   ├── RiskBadge.tsx               # US-02: Nhãn Thấp / Trung bình / Cao / Nguy hiểm (icon + màu + chữ)
    │   ├── AlertCard.tsx               # US-02, US-03, US-05: Lý do, 1–2 câu hỏi kiểm chứng, 3 nút hành động
    │   ├── VerifyQuestionList.tsx      # US-03: Thẻ câu hỏi tự đối chiếu có gợi ý safeAnswerHintVi
    │   ├── ActionBar.tsx               # US-05: Đóng trang & Chặn / Copy hỏi người thân / Vẫn tiếp tục
    │   ├── FeedbackButtons.tsx         # US-08: Cảnh báo đúng / Báo nhầm (sinh Idempotency-Key ổn định)
    │   ├── HistoryTable.tsx            # US-07: Lịch sử quét Web / Tin nhắn / File có lọc & phân trang
    │   ├── MonthlyStatsCards.tsx       # US-27: Thống kê "Đã chặn X mối đe dọa tháng này"
    │   └── ProtectionToggle.tsx        # US-13, US-14: Bật/tắt bảo vệ + chọn Chỉ cảnh báo / Bảo vệ chặt
    ├── pages/
    │   ├── DashboardPage.tsx           # Màn hình chính Desktop: trạng thái, lịch sử, thống kê, cài đặt
    │   ├── WebDemoPage.tsx             # US-15: Sandbox trực tuyến cho BGK (4 kịch bản mẫu + nhập tùy ý)
    │   ├── OverlayPage.tsx             # US-04, US-05: Màn hình chắn Always-on-top cho rủi ro Cao/Nguy hiểm
    │   └── ToastPage.tsx               # US-15: Thẻ cảnh báo gọn góc màn hình cho rủi ro Thấp/Trung bình
    └── __tests__/
        ├── AlertCard.test.tsx          # Kiểm thử đủ 4 mức rủi ro, câu hỏi kiểm chứng, copy summary
        ├── FeedbackButtons.test.tsx    # Kiểm thử gửi feedback kèm Idempotency-Key ổn định
        └── WebDemoPage.test.tsx        # Kiểm thử chạy kịch bản mẫu & xử lý lỗi VergilApiError
```

## UX, Accessibility & Behavioral Specifications

### 1. Bảng ánh xạ `RiskLevel` (`US-02` — WCAG 2.2 AA)
Mọi mức rủi ro phải truyền đạt bằng **cả màu sắc, biểu tượng và nhãn tiếng Việt** (không bao giờ chỉ dùng màu sắc):
- `LOW` → **Thấp (An toàn)** · Xanh ngọc (`emerald`), icon khiên tích.
- `MEDIUM` → **Trung bình (Cẩn trọng)** · Vàng hổ phách (`amber`), icon tam giác cảnh báo.
- `HIGH` → **Cao (Nghi lừa đảo)** · Cam đậm (`orange`), icon khiên cảnh báo.
- `CRITICAL` → **Nguy hiểm (Chặn ngay)** · Đỏ thẫm (`rose`/`red`), icon dừng khẩn cấp.

### 2. Giải thích & Câu hỏi kiểm chứng (`US-03`)
- Hiển thị nổi bật `headlineVi`, đoạn tóm tắt `explanationVi`, và danh sách `reasonsVi` dạng gạch đầu dòng dễ quét mắt trong `< 3 giây`.
- Khối **Kiểm chứng nhanh** hiển thị `1..=2` mục từ `verifyQuestions` (`questionVi` + gợi ý `safeAnswerHintVi` có thể xem ngay) giúp nạn nhân dừng nhịp thao tác theo cảm xúc.
- Tùy chọn mở rộng "Xem phân tích chi tiết 4 AI Agents" hiển thị `agentFindings` (Domain, Content/Chat, Form/Visual, Explainer, độ trễ `totalLatencyMs`) — rất có giá trị khi thuyết trình trước Ban giám khảo.

### 3. Ba nút hành động chuẩn (`US-05`)
1. **"Đóng trang & Chặn"** (nút chính nổi bật nhất): gọi `resolveAlert(scanId, "CLOSE_AND_BLOCK")` trên Desktop (hoặc mô phỏng chặn thành công trên Web Demo).
2. **"Copy bản tóm tắt hỏi người thân"** (nút thứ cấp rõ ràng): sao chép `shareableSummaryVi` vào clipboard, đổi nhãn thành **"Đã sao chép — gửi Zalo/tin nhắn cho người thân"** trong `3 giây` với vùng `aria-live="polite"`.
3. **"Vẫn tiếp tục (chấp nhận rủi ro)"** (nút phụ giảm nổi bật): yêu cầu 1 bước xác nhận phụ ngắn (checkbox hoặc click lần 2) với ca `CRITICAL` để tránh bấm nhầm khi đang vội, sau đó gọi `resolveAlert(scanId, "CONTINUE_ANYWAY")`.

### 4. Chế độ Web Demo cho Ban giám khảo (`US-15`)
- Tự động kích hoạt khi `client.runtime === "WEB_HTTP"` (không nằm trong Tauri).
- Cung cấp sẵn **4 nút kịch bản mẫu 1-click**:
  1. *Link giả MoMo* (`ScanInput::Url` → `https://momo-vn.com/nhan-qua`)
  2. *Tin nhắn Zalo đòi mã OTP* (`ScanInput::Chat` → text tiếng Việt thúc giục)
  3. *Ảnh chụp giao diện/bill giả* (`ScanInput::Chat` → cho phép tải ảnh PNG/JPEG `<= 5 MB` chuyển base64 hoặc dùng mẫu)
  4. *File giả đuôi kép* (`ScanInput::File` → `HoaDon_Thue_2026.pdf.exe`)
- Cho phép chuyển xem trước trực tiếp cách cảnh báo hiển thị ở dạng **Toast nhẹ (`US-15`)** vs **Màn hình chắn Overlay (`US-04`)** ngay trên trình duyệt.

### 5. Bảo mật & Khả năng tiếp cận (WCAG 2.2 AA)
- **Chống XSS tuyệt đối:** Toàn bộ text trả về từ Backend/LLM (`headlineVi`, `explanationVi`, `reasonsVi`, `targetPreview`, `verifyQuestions`) chỉ được render qua JSX text escaping mặc định của React — **cấm tuyệt đối `dangerouslySetInnerHTML`**.
- **Keyboard & Screen Reader:**
  - `OverlayPage` dùng `role="alertdialog"`, `aria-modal="true"`, trap focus và hỗ trợ điều hướng hoàn toàn bằng bàn phím.
  - `ToastPage` dùng `role="status"` / `aria-live="polite"`, không cướp focus bàn phím khi xuất hiện (`US-15`).
  - Độ tương phản chữ/nền `>= 4.5:1` cho văn bản thường và `>= 3:1` cho thành phần lớn/nút bấm.
- **Feedback Idempotency (`US-08`):** Sinh khóa ổn định `fb:v1:${scanId}:${clientId}:${verdict}` khi gọi `client.submitFeedback(...)`, vô hiệu hóa nút trong lúc đang gửi để chống double-click.

## Code Style

```tsx
import type { RiskLevel } from "@vergil/contracts";

const RISK_META: Record<RiskLevel, { label: string; badgeClass: string }> = {
  LOW: { label: "Thấp", badgeClass: "bg-emerald-950 text-emerald-200 border-emerald-700" },
  MEDIUM: { label: "Trung bình", badgeClass: "bg-amber-950 text-amber-200 border-amber-700" },
  HIGH: { label: "Cao", badgeClass: "bg-orange-950 text-orange-200 border-orange-700" },
  CRITICAL: { label: "Nguy hiểm", badgeClass: "bg-rose-950 text-rose-200 border-rose-700" },
};
```

Không dùng `any`, không dùng `fetch` thô trực tiếp trong component (mọi cuộc gọi đi qua `VergilClient` từ `@vergil/contracts`).

## Testing Strategy

- **Component tests (Vitest + React Testing Library):**
  - `AlertCard`: kiểm thử hiển thị đủ 4 mức rủi ro, render đúng `verifyQuestions`, nút Copy ghi đúng `shareableSummaryVi` vào clipboard, nút "Vẫn tiếp tục" với `CRITICAL` yêu cầu bước xác nhận thứ 2.
  - `FeedbackButtons`: xác nhận gửi đúng `verdict` + `Idempotency-Key` ổn định và hiển thị trạng thái đã ghi nhận.
  - `WebDemoPage`: kiểm thử chạy kịch bản mẫu với fake `VergilClient`, hiển thị trạng thái loading, kết quả `ScanReport` và xử lý lỗi `VergilApiError` (hiển thị thông báo tiếng Việt kèm `requestId`).
- **Build & Static Gates:** `pnpm --filter @vergil/web lint`, `typecheck`, `test`, `build` phải pass sạch; bundle output tại `apps/web/dist` tương thích trực tiếp với `apps/desktop/src-tauri`.

## Boundaries

- **Always:** Import toàn bộ kiểu dữ liệu và client từ `@vergil/contracts`; giữ giao diện hoạt động trơn tru trên cả Desktop (`1080x720`, cửa sổ Overlay, Toast nhỏ) lẫn Web Demo (desktop & mobile responsive); đạt tương phản WCAG 2.2 AA.
- **Ask first:** Thêm thư viện UI lớn (MUI, Ant Design), thay đổi cấu trúc routes `/overlay`/`/toast`/`/snip` mà Kỳ đang trỏ từ `tauri.conf.json`, hoặc sửa schema trong `packages/contracts`.
- **Never:** Dùng `dangerouslySetInnerHTML` với nội dung từ API/LLM; hardcode API key trong mã frontend; lưu dữ liệu nhạy cảm của người dùng vào `localStorage`; cướp thao tác khi mức rủi ro thấp.

## Success Criteria

1. Hiển thị đủ 4 mức rủi ro, lý do cảnh báo, `1..=2` câu hỏi kiểm chứng và 3 nút hành động chuẩn (`US-02`, `US-03`, `US-05`).
2. Dashboard hiển thị lịch sử cảnh báo có lọc/phân trang (`US-07`) và hoạt động mượt trên cùng codebase cho cả Tauri Desktop lẫn Web Demo trực tuyến với 4 kịch bản mẫu cho Ban giám khảo (`US-15`).
3. Không vi phạm WCAG 2.2 AA cơ bản (keyboard nav, contrast, `alertdialog`, không dựa vào mỗi màu sắc) và không dùng `dangerouslySetInnerHTML`.
4. `pnpm --filter @vergil/web lint`, `typecheck`, `test`, `build` pass 100%.

## Out of Scope (Deferred)

- **Phản hồi đúng/sai (`US-08`), cài đặt chế độ `WARN_ONLY`/`STRICT_GUARD` (`US-14`), và thẻ thống kê tháng (`US-27`):** Đã chuẩn bị sẵn component slot & contract; hoàn thiện ngay ở V1.1 (28/11–01/12) sau khi 5 story `Must` của UI hoàn tất.
- **Đa ngôn ngữ (Tiếng Anh / i18n):** V1 tập trung tối ưu trải nghiệm tiếng Việt tự nhiên cho người dùng Việt Nam.

## Open Questions

1. Bạn và Chương dự định deploy **Web Demo** (`apps/web/dist`) lên nền tảng nào (Vercel, Cloudflare Pages, hay Render) để mình thêm sẵn cấu hình rewrite SPA (`vercel.json` / `_redirects`) và thêm domain đó vào `CORS_ALLOWED_ORIGINS`?
