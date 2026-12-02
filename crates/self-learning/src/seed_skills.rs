use crate::markdown_format::SkillRecord;
use chrono::Utc;
use shared_contract::{AgentKind, ScanChannel, SkillOrigin, SkillScope, SkillStatus};

#[must_use]
pub fn default_global_memory_md() -> String {
    concat!(
        "# Bộ nhớ Chống Lừa Đảo Vergil (MEMORY.md)\n",
        "- Các chiêu trò phổ biến tại Việt Nam: giả danh công an/VNeID cài file .apk, tuyển CTV làm nhiệm vụ tăng hoa hồng, giả danh shipper/EVN đòi chuyển phí gấp, biên lai chuyển khoản cắt ghép.\n",
        "- Nguyên tắc chống báo nhầm: mã VietQR cá nhân hoặc ảnh meme ví rỗng không kèm link độc hại hay thúc ép chuyển tiền là an toàn; cổng cảnh báo uy tín (chongluadao.vn) và kết quả xổ số nhà nước hợp pháp là an toàn."
    )
    .to_owned()
}

#[must_use]
pub fn default_user_profile_md() -> String {
    concat!(
        "# Hồ sơ Ngữ cảnh Người dùng (USER.md)\n",
        "- Ưu tiên giải thích tiếng Việt rõ ràng, ngắn gọn, gợi ý câu hỏi tự kiểm chứng thực tế trước khi chuyển tiền hoặc nhập OTP."
    )
    .to_owned()
}

#[must_use]
pub fn build_seed_skills() -> Vec<SkillRecord> {
    let now = Utc::now();
    vec![
        SkillRecord {
            skill_id: "vn-fake-authority-vneid-apk".to_owned(),
            name: "Giả danh Công an / Thuế / VNeID dụ cài APK".to_owned(),
            description: "Nhận diện kịch bản gọi điện/nhắn tin giả danh công an, thuế, bảo hiểm yêu cầu cập nhật VNeID mức 2 qua link lạ hoặc file .apk.".to_owned(),
            target_agents: vec![AgentKind::ContentChat, AgentKind::FormVisual, AgentKind::Explainer],
            channels: vec![ScanChannel::ChatText, ScanChannel::ChatImage, ScanChannel::WebUrl, ScanChannel::FileDownload],
            trigger_keywords: vec![
                "vneid".to_owned(),
                "dinh danh dien tu".to_owned(),
                "can bo cong an".to_owned(),
                "cuc thue".to_owned(),
                "file apk".to_owned(),
                ".apk".to_owned(),
            ],
            trigger_signals: vec![
                "IMPERSONATION_AUTHORITY".to_owned(),
                "MALICIOUS_APP_INSTALL".to_owned(),
            ],
            domain_patterns: vec!["vneid-".to_owned(), "dichvucong-".to_owned(), "bocongan-".to_owned()],
            body_md: concat!(
                "## Dấu hiệu nhận diện\n",
                "1. Tự xưng cán bộ công an, cục thuế, bảo hiểm xã hội hoặc UBND yêu cầu đồng bộ dữ liệu dân cư / VNeID mức 2 khẩn cấp.\n",
                "2. Gửi liên kết ngoài cổng `*.gov.vn` hoặc hướng dẫn tải tệp `.apk` để 'xác thực sinh trắc học'.\n",
                "## Hành động đề xuất\n",
                "- Chấm rủi ro cao (`MALICIOUS_APP_INSTALL` + `IMPERSONATION_AUTHORITY`) và nhắc rõ cơ quan nhà nước không bao giờ gửi file APK qua Zalo."
            )
            .to_owned(),
            scope: SkillScope::Global,
            origin: SkillOrigin::Seed,
            status: SkillStatus::Active,
            version: 1,
            confidence: 0.94,
            hit_count: 0,
            last_hit_at: None,
            created_at: now,
            updated_at: now,
        },
        SkillRecord {
            skill_id: "vn-zalo-job-task-scam".to_owned(),
            name: "Tuyển CTV làm nhiệm vụ online tăng hoa hồng".to_owned(),
            description: "Phát hiện chiêu trò tuyển cộng tác viên đánh giá đơn hàng Shopee/TikTok/Lazada, làm nhiệm vụ nạp tiền nhận hoàn trả.".to_owned(),
            target_agents: vec![AgentKind::ContentChat, AgentKind::Explainer],
            channels: vec![ScanChannel::ChatText, ScanChannel::ChatImage, ScanChannel::WebUrl],
            trigger_keywords: vec![
                "cong tac vien".to_owned(),
                "lam nhiem vu".to_owned(),
                "hoa hong".to_owned(),
                "chot don".to_owned(),
                "nap tien".to_owned(),
                "tang thu nhap".to_owned(),
            ],
            trigger_signals: vec!["INVESTMENT_SCAM_PONZI".to_owned(), "URGENCY_COERCION".to_owned()],
            domain_patterns: vec!["ctv-".to_owned(), "nhiemvu".to_owned()],
            body_md: concat!(
                "## Dấu hiệu nhận diện\n",
                "1. Mời chào việc nhẹ lương cao tại nhà, tương tác video hoặc đặt đơn ảo trên sàn TMĐT.\n",
                "2. Yêu cầu chuyển tiền đặt cọc theo các 'gói nhiệm vụ' để rút cả gốc lẫn hoa hồng.\n",
                "## Hành động đề xuất\n",
                "- Gắn `INVESTMENT_SCAM_PONZI`, giải thích rõ mô hình bẫy tâm lý trả thưởng nhỏ ban đầu rồi chiếm đoạt khoản nạp lớn."
            )
            .to_owned(),
            scope: SkillScope::Global,
            origin: SkillOrigin::Seed,
            status: SkillStatus::Active,
            version: 1,
            confidence: 0.92,
            hit_count: 0,
            last_hit_at: None,
            created_at: now,
            updated_at: now,
        },
        SkillRecord {
            skill_id: "vn-vietqr-meme-false-positive".to_owned(),
            name: "Phân biệt VietQR nhận tiền & Meme với Bill giả".to_owned(),
            description: "Tránh báo nhầm ảnh meme hài hước hoặc thẻ mã VietQR/NAPAS 247 nhận tiền cá nhân bình thường.".to_owned(),
            target_agents: vec![AgentKind::FormVisual, AgentKind::ContentChat],
            channels: vec![ScanChannel::ChatImage, ScanChannel::ChatText],
            trigger_keywords: vec![
                "vietqr".to_owned(),
                "napas".to_owned(),
                "000201".to_owned(),
                "a000000727".to_owned(),
                "meme".to_owned(),
            ],
            trigger_signals: Vec::new(),
            domain_patterns: Vec::new(),
            body_md: concat!(
                "## Quy tắc phân biệt\n",
                "1. Thẻ mã VietQR / NAPAS 247 (chuỗi `000201...A000000727...`) hoặc ảnh meme vui nhộn chỉ chứa số tài khoản nhận tiền KHÔNG phải biên lai chuyển khoản thành công giả.\n",
                "2. Chỉ đánh dấu rủi ro nếu đi kèm URL web lạ (`http/https`) hoặc văn bản giả danh/thúc ép chuyển tiền."
            )
            .to_owned(),
            scope: SkillScope::Global,
            origin: SkillOrigin::Seed,
            status: SkillStatus::Active,
            version: 1,
            confidence: 0.90,
            hit_count: 0,
            last_hit_at: None,
            created_at: now,
            updated_at: now,
        },
        SkillRecord {
            skill_id: "vn-fake-bank-bill-forgery".to_owned(),
            name: "Kiểm tra biên lai chuyển khoản giả (Fake Bill)".to_owned(),
            description: "Phát hiện ảnh chụp màn hình báo đã chuyển tiền thành công bị chỉnh sửa số tiền, mã giao dịch hoặc phông chữ.".to_owned(),
            target_agents: vec![AgentKind::FormVisual, AgentKind::Explainer],
            channels: vec![ScanChannel::ChatImage],
            trigger_keywords: vec![
                "chuyen khoan thanh cong".to_owned(),
                "bien lai".to_owned(),
                "ma giao dich".to_owned(),
                "da chuyen".to_owned(),
                "giao hang ngay".to_owned(),
            ],
            trigger_signals: vec!["FAKE_TRANSFER_BILL".to_owned()],
            domain_patterns: Vec::new(),
            body_md: concat!(
                "## Dấu hiệu kiểm tra trên ảnh\n",
                "1. Soi kỹ độ sắc nét, căn lề và phông chữ của số tiền, thời gian giao dịch, mã tham chiếu ngân hàng (dễ bị ghép đè).\n",
                "2. Chú ý ngữ cảnh hối thúc giao hàng/nhả tiền ngay dù app ngân hàng chưa báo biến động số dư.\n",
                "## Câu hỏi kiểm chứng\n",
                "- Nhắc người dùng kiểm tra trực tiếp biến động số dư trong ứng dụng ngân hàng thay vì tin ảnh chụp màn hình."
            )
            .to_owned(),
            scope: SkillScope::Global,
            origin: SkillOrigin::Seed,
            status: SkillStatus::Active,
            version: 1,
            confidence: 0.93,
            hit_count: 0,
            last_hit_at: None,
            created_at: now,
            updated_at: now,
        },
        SkillRecord {
            skill_id: "vn-shipper-cod-transfer-scam".to_owned(),
            name: "Giả danh Shipper đòi chuyển khoản hoặc hủy gói hội viên".to_owned(),
            description: "Nhận diện kịch bản giả danh shipper giao hàng yêu cầu chuyển khoản trước rồi dụ bấm link hủy gói cước/đăng ký hội viên.".to_owned(),
            target_agents: vec![AgentKind::ContentChat, AgentKind::Explainer],
            channels: vec![ScanChannel::ChatText, ScanChannel::ChatImage, ScanChannel::WebUrl],
            trigger_keywords: vec![
                "shipper".to_owned(),
                "giao hang".to_owned(),
                "dong phi".to_owned(),
                "huy goi".to_owned(),
                "hoi vien".to_owned(),
                "tien cod".to_owned(),
            ],
            trigger_signals: vec!["URGENCY_COERCION".to_owned(), "IMPERSONATION_AUTHORITY".to_owned()],
            domain_patterns: vec!["giaohang-".to_owned(), "ghtk-".to_owned(), "ghn-".to_owned()],
            body_md: concat!(
                "## Dấu hiệu nhận diện\n",
                "1. Báo có đơn hàng giao nhưng người nhận vắng mặt, thúc giục chuyển khoản trước qua số tài khoản cá nhân.\n",
                "2. Sau khi chuyển nhầm, gửi link lạ bảo bấm vào để 'hủy đăng ký hội viên shipper tự động trừ tiền hàng tháng'.\n",
                "## Hành động đề xuất\n",
                "- Nhắc người dùng không bấm link hủy gói cước và kiểm tra mã vận đơn trực tiếp trên app TMĐT."
            )
            .to_owned(),
            scope: SkillScope::Global,
            origin: SkillOrigin::Seed,
            status: SkillStatus::Active,
            version: 1,
            confidence: 0.91,
            hit_count: 0,
            last_hit_at: None,
            created_at: now,
            updated_at: now,
        },
    ]
}
