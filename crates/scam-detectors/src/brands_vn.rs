#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrandCategory {
    Bank,
    Wallet,
    Ecommerce,
    Government,
    Messaging,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrandEntry {
    pub id: &'static str,
    pub display_name: &'static str,
    pub official_domains: &'static [&'static str],
    pub brand_tokens: &'static [&'static str],
    pub category: BrandCategory,
}

pub const VN_BRANDS: &[BrandEntry] = &[
    BrandEntry {
        id: "MOMO",
        display_name: "MoMo",
        official_domains: &["momo.vn"],
        brand_tokens: &["momo"],
        category: BrandCategory::Wallet,
    },
    BrandEntry {
        id: "ZALOPAY",
        display_name: "ZaloPay",
        official_domains: &["zalopay.vn"],
        brand_tokens: &["zalopay"],
        category: BrandCategory::Wallet,
    },
    BrandEntry {
        id: "VNPAY",
        display_name: "VNPay",
        official_domains: &["vnpay.vn"],
        brand_tokens: &["vnpay"],
        category: BrandCategory::Wallet,
    },
    BrandEntry {
        id: "VIETTELMONEY",
        display_name: "Viettel Money",
        official_domains: &["viettelmoney.vn"],
        brand_tokens: &["viettelmoney", "viettelpay"],
        category: BrandCategory::Wallet,
    },
    BrandEntry {
        id: "VIETCOMBANK",
        display_name: "Vietcombank",
        official_domains: &["vietcombank.com.vn"],
        brand_tokens: &["vietcombank", "vcbdigibank", "vcb"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "TECHCOMBANK",
        display_name: "Techcombank",
        official_domains: &["techcombank.com", "techcombank.com.vn"],
        brand_tokens: &["techcombank", "tcb"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "BIDV",
        display_name: "BIDV",
        official_domains: &["bidv.com.vn"],
        brand_tokens: &["bidv", "smartbanking"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "AGRIBANK",
        display_name: "Agribank",
        official_domains: &["agribank.com.vn"],
        brand_tokens: &["agribank"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "MBBANK",
        display_name: "MB Bank",
        official_domains: &["mbbank.com.vn"],
        brand_tokens: &["mbbank"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "VPBANK",
        display_name: "VPBank",
        official_domains: &["vpbank.com.vn"],
        brand_tokens: &["vpbank"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "ACB",
        display_name: "ACB",
        official_domains: &["acb.com.vn"],
        brand_tokens: &["acbone"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "TPBANK",
        display_name: "TPBank",
        official_domains: &["tpb.vn"],
        brand_tokens: &["tpbank"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "SACOMBANK",
        display_name: "Sacombank",
        official_domains: &["sacombank.com.vn"],
        brand_tokens: &["sacombank"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "VIETINBANK",
        display_name: "VietinBank",
        official_domains: &["vietinbank.vn"],
        brand_tokens: &["vietinbank", "ipay"],
        category: BrandCategory::Bank,
    },
    BrandEntry {
        id: "SHOPEE",
        display_name: "Shopee",
        official_domains: &["shopee.vn", "shopeepay.vn"],
        brand_tokens: &["shopee", "shopeepay"],
        category: BrandCategory::Ecommerce,
    },
    BrandEntry {
        id: "LAZADA",
        display_name: "Lazada",
        official_domains: &["lazada.vn"],
        brand_tokens: &["lazada"],
        category: BrandCategory::Ecommerce,
    },
    BrandEntry {
        id: "TIKI",
        display_name: "Tiki",
        official_domains: &["tiki.vn"],
        brand_tokens: &["tiki"],
        category: BrandCategory::Ecommerce,
    },
    BrandEntry {
        id: "DICHVUCONG",
        display_name: "Cổng Dịch vụ công Quốc gia",
        official_domains: &["dichvucong.gov.vn"],
        brand_tokens: &["dichvucong"],
        category: BrandCategory::Government,
    },
    BrandEntry {
        id: "THUE",
        display_name: "Tổng cục Thuế",
        official_domains: &["gdt.gov.vn", "thuedientu.gdt.gov.vn"],
        brand_tokens: &["thuedientu", "tongcucthue"],
        category: BrandCategory::Government,
    },
    BrandEntry {
        id: "VNEID",
        display_name: "VNeID",
        official_domains: &["vneid.gov.vn"],
        brand_tokens: &["vneid"],
        category: BrandCategory::Government,
    },
    BrandEntry {
        id: "BHXH",
        display_name: "Bảo hiểm Xã hội Việt Nam",
        official_domains: &["baohiemxahoi.gov.vn"],
        brand_tokens: &["baohiemxahoi", "vssid"],
        category: BrandCategory::Government,
    },
    BrandEntry {
        id: "ZALO",
        display_name: "Zalo",
        official_domains: &["zalo.me", "zalo.vn"],
        brand_tokens: &["zalo"],
        category: BrandCategory::Messaging,
    },
];

/// Returns the matching `BrandEntry` if `host` is an exact official domain or valid subdomain.
#[must_use]
pub fn is_official_domain(host: &str) -> Option<&'static BrandEntry> {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    for brand in VN_BRANDS {
        for &official in brand.official_domains {
            if normalized == official || normalized.ends_with(&format!(".{official}")) {
                return Some(brand);
            }
        }
    }
    None
}
