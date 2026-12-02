//! The tray status line (PV-13, FR-07): connection, pause and errors.

/// Windows tray tooltips hold 127 UTF-16 units plus the closing null.
pub const TOOLTIP_MAX: usize = 127;

pub struct StatusInput {
    pub receiver_ok: bool,
    pub auto_on: bool,
    pub start_failed: bool,
    /// The last settings save failed.
    pub save_failed: bool,
    /// Paired devices that mDNS lists now.
    pub online: usize,
    pub paired: usize,
    pub paused: usize,
    /// Paired names of devices whose last auto-sync send failed.
    pub failed_names: Vec<String>,
}

/// The normal parts first, then any errors, cut to `TOOLTIP_MAX`.
pub fn status_text(s: &StatusInput) -> String {
    let mut parts = vec![
        if s.auto_on {
            "Auto Sync เปิด"
        } else {
            "Auto Sync ปิด"
        }
        .to_owned(),
        format!("ออนไลน์ {}/{}", s.online, s.paired),
    ];
    if s.paused > 0 {
        parts.push(format!("หยุดชั่วคราว {}", s.paused));
    }
    if !s.receiver_ok {
        parts.push("รับข้อความไม่ได้".to_owned());
    }
    if s.start_failed {
        parts.push("เปิด Auto Sync ไม่ได้".to_owned());
    }
    if s.save_failed {
        parts.push("บันทึกการตั้งค่าไม่ได้".to_owned());
    }
    if !s.failed_names.is_empty() {
        parts.push(format!("ส่งไม่สำเร็จ: {}", s.failed_names.join(", ")));
    }
    let mut units = 0;
    parts
        .join(" · ")
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= TOOLTIP_MAX
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> StatusInput {
        StatusInput {
            receiver_ok: true,
            auto_on: true,
            start_failed: false,
            save_failed: false,
            online: 1,
            paired: 2,
            paused: 1,
            failed_names: vec![],
        }
    }

    #[test]
    fn normal_line() {
        assert_eq!(
            status_text(&input()),
            "Auto Sync เปิด · ออนไลน์ 1/2 · หยุดชั่วคราว 1"
        );
    }

    #[test]
    fn off_without_pauses() {
        let s = StatusInput {
            auto_on: false,
            online: 0,
            paired: 0,
            paused: 0,
            ..input()
        };
        assert_eq!(status_text(&s), "Auto Sync ปิด · ออนไลน์ 0/0");
    }

    #[test]
    fn errors_are_appended() {
        let s = StatusInput {
            receiver_ok: false,
            start_failed: true,
            online: 0,
            paired: 1,
            paused: 0,
            failed_names: vec!["PC-2".into()],
            ..input()
        };
        assert_eq!(
            status_text(&s),
            "Auto Sync เปิด · ออนไลน์ 0/1 · รับข้อความไม่ได้ · เปิด Auto Sync ไม่ได้ · ส่งไม่สำเร็จ: PC-2"
        );
    }

    #[test]
    fn save_failure_is_shown() {
        let s = StatusInput {
            save_failed: true,
            paused: 0,
            ..input()
        };
        assert_eq!(
            status_text(&s),
            "Auto Sync เปิด · ออนไลน์ 1/2 · บันทึกการตั้งค่าไม่ได้"
        );
    }

    #[test]
    fn cut_counts_utf16_units() {
        let s = StatusInput {
            failed_names: vec!["😀".repeat(64); 4],
            ..input()
        };
        let text = status_text(&s);
        assert!(text.encode_utf16().count() <= TOOLTIP_MAX);
        assert!(text.encode_utf16().count() >= TOOLTIP_MAX - 1);
        assert!(text.ends_with('😀'));
    }

    #[test]
    fn long_status_is_cut() {
        let s = StatusInput {
            failed_names: vec!["ก".repeat(64); 20],
            ..input()
        };
        assert_eq!(status_text(&s).chars().count(), TOOLTIP_MAX);
        assert_eq!(TOOLTIP_MAX, 127);
    }
}
