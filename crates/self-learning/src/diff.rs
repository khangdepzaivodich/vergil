use std::fmt::Write;

/// Produces a compact, deterministic line-oriented diff preview between `before` and `after`.
#[must_use]
pub fn build_unified_diff(label: &str, before: &str, after: &str) -> String {
    let mut out = String::new();
    let before_empty = before.trim().is_empty();
    let after_empty = after.trim().is_empty();

    let _ = writeln!(
        out,
        "--- {}",
        if before_empty { "/dev/null" } else { label }
    );
    let _ = writeln!(out, "+++ {}", if after_empty { "/dev/null" } else { label });

    let old_lines: Vec<&str> = if before_empty {
        Vec::new()
    } else {
        before.lines().collect()
    };
    let new_lines: Vec<&str> = if after_empty {
        Vec::new()
    } else {
        after.lines().collect()
    };

    if old_lines == new_lines {
        out.push_str("@@ (không thay đổi nội dung) @@");
        return out;
    }

    // Simple LCS-backed line diff suitable for bounded <= 3KB markdown skills & memory files.
    let n = old_lines.len();
    let m = new_lines.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            if old_lines[i] == new_lines[j] {
                dp[i][j] = dp[i + 1][j + 1] + 1;
            } else {
                dp[i][j] = dp[i + 1][j].max(dp[i][j + 1]);
            }
        }
    }

    let mut i = 0;
    let mut j = 0;
    while i < n || j < m {
        if i < n && j < m && old_lines[i] == new_lines[j] {
            let _ = writeln!(out, " {}", old_lines[i]);
            i += 1;
            j += 1;
        } else if j < m && (i == n || dp[i][j + 1] >= dp[i + 1][j]) {
            let _ = writeln!(out, "+{}", new_lines[j]);
            j += 1;
        } else if i < n {
            let _ = writeln!(out, "-{}", old_lines[i]);
            i += 1;
        }
    }

    out.trim_end().to_owned()
}
