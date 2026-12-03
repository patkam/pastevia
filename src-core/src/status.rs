use crate::i18n::Lang;

pub const TOOLTIP_MAX: usize = 127;

pub struct StatusInput {
    pub receiver_ok: bool,
    pub auto_on: bool,
    pub start_failed: bool,
    pub save_failed: bool,
    pub online: usize,
    pub paired: usize,
    pub paused: usize,
    pub failed_names: Vec<String>,
}

struct Words {
    auto_on: &'static str,
    auto_off: &'static str,
    online: &'static str,
    paused: &'static str,
    no_receive: &'static str,
    no_auto: &'static str,
    not_saved: &'static str,
    send_failed: &'static str,
}

const TH: Words = Words {
    auto_on: "Auto Sync เปิด",
    auto_off: "Auto Sync ปิด",
    online: "ออนไลน์",
    paused: "หยุดชั่วคราว",
    no_receive: "รับข้อความไม่ได้",
    no_auto: "เปิด Auto Sync ไม่ได้",
    not_saved: "บันทึกการตั้งค่าไม่ได้",
    send_failed: "ส่งไม่สำเร็จ",
};

const EN: Words = Words {
    auto_on: "Auto Sync on",
    auto_off: "Auto Sync off",
    online: "Online",
    paused: "Paused",
    no_receive: "Can't receive text",
    no_auto: "Can't turn on Auto Sync",
    not_saved: "Settings not saved",
    send_failed: "Send failed",
};

pub fn status_text(s: &StatusInput, lang: Lang) -> String {
    let w = match lang {
        Lang::Th => &TH,
        Lang::En => &EN,
    };
    let mut parts = vec![
        if s.auto_on { w.auto_on } else { w.auto_off }.to_owned(),
        format!("{} {}/{}", w.online, s.online, s.paired),
    ];
    if s.paused > 0 {
        parts.push(format!("{} {}", w.paused, s.paused));
    }
    if !s.receiver_ok {
        parts.push(w.no_receive.to_owned());
    }
    if s.start_failed {
        parts.push(w.no_auto.to_owned());
    }
    if s.save_failed {
        parts.push(w.not_saved.to_owned());
    }
    if !s.failed_names.is_empty() {
        parts.push(format!("{}: {}", w.send_failed, s.failed_names.join(", ")));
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
            status_text(&input(), Lang::Th),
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
        assert_eq!(status_text(&s, Lang::Th), "Auto Sync ปิด · ออนไลน์ 0/0");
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
            status_text(&s, Lang::Th),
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
            status_text(&s, Lang::Th),
            "Auto Sync เปิด · ออนไลน์ 1/2 · บันทึกการตั้งค่าไม่ได้"
        );
    }

    #[test]
    fn english_line_has_every_part() {
        let s = StatusInput {
            auto_on: false,
            receiver_ok: false,
            start_failed: true,
            save_failed: true,
            failed_names: vec!["PC-2".into()],
            ..input()
        };
        assert_eq!(
            status_text(&s, Lang::En),
            "Auto Sync off · Online 1/2 · Paused 1 · Can't receive text · Can't turn on Auto Sync · Settings not saved · Send failed: PC-2"
        );
        assert_eq!(
            status_text(&input(), Lang::En),
            "Auto Sync on · Online 1/2 · Paused 1"
        );
    }

    #[test]
    fn cut_counts_utf16_units() {
        let s = StatusInput {
            failed_names: vec!["😀".repeat(64); 4],
            ..input()
        };
        let text = status_text(&s, Lang::Th);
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
        assert_eq!(status_text(&s, Lang::Th).chars().count(), TOOLTIP_MAX);
        assert_eq!(TOOLTIP_MAX, 127);
    }
}
