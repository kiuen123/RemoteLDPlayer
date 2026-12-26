//! What apps have posted to Android, from `dumpsys notification --noredact`.
use serde::Serialize;

/// The part of Android's list that is worth showing, and how much of each text.
const MAX: usize = 50;
const MAX_CHARS: usize = 500;

/// The text is written by apps and may be private: it must not be logged.
#[derive(Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Notification {
    pub package: String,
    pub title: String,
    pub text: String,
    /// Unix seconds of the last change.
    pub at: Option<i64>,
}

#[derive(Default)]
struct Record {
    package: String,
    hidden: bool,
    extras: Vec<(String, String)>,
    at: Option<i64>,
}

impl Record {
    fn extra(&self, key: &str) -> Option<String> {
        let (_, value) = self.extras.iter().find(|(k, _)| k == key)?;
        // `String (the text)`, `SpannableString (the text)` or `null`.
        let text = value.split_once(" (")?.1;
        let text = text.strip_suffix(')').unwrap_or(text).trim();
        (!text.is_empty()).then(|| text.chars().take(MAX_CHARS).collect())
    }

    /// Android itself always says something about the keyboard or the VPN, and running services,
    /// downloads and summaries of a group are not news either.
    fn show(self) -> Option<Notification> {
        if self.hidden || matches!(self.package.as_str(), "" | "android" | "com.android.systemui") {
            return None;
        }
        Some(Notification {
            title: self.extra("android.title").unwrap_or_default(),
            text: self
                .extra("android.bigText")
                .or_else(|| self.extra("android.text"))
                .unwrap_or_default(),
            at: self.at,
            package: self.package,
        })
    }
}

/// `0x62` on Android 9, names such as `ONGOING_EVENT|NO_CLEAR` on newer versions.
fn hidden(flags: &str) -> bool {
    const ONGOING_SERVICE_OR_SUMMARY: u32 = 0x2 | 0x40 | 0x200;
    match flags.strip_prefix("0x") {
        Some(hex) => {
            u32::from_str_radix(hex, 16).is_ok_and(|f| f & ONGOING_SERVICE_OR_SUMMARY != 0)
        }
        None => flags
            .split('|')
            .any(|f| matches!(f, "ONGOING_EVENT" | "FOREGROUND_SERVICE" | "GROUP_SUMMARY")),
    }
}

/// The current notifications, newest first. None when this is not such a dump.
pub fn parse(dump: &str) -> Option<Vec<Notification>> {
    let mut lines = dump.lines();
    if !lines.next()?.starts_with("Current Notification Manager state") {
        return None;
    }
    let mut records: Vec<Record> = Vec::new();
    let mut in_extras = false;
    // Without any notification the whole list is missing.
    for line in lines.skip_while(|l| l.trim_end() != "  Notification List:").skip(1) {
        let indent = line.len() - line.trim_start_matches(' ').len();
        if in_extras {
            let Some(record) = records.last_mut() else { break };
            let field = line.trim_start().split_once('=');
            match field.filter(|(key, _)| indent == 10 && !key.contains(' ')) {
                Some((key, value)) => record.extras.push((key.to_owned(), value.to_owned())),
                None if indent == 6 && line.trim() == "}" => in_extras = false,
                // A text of several lines goes on without any indentation of its own.
                None => {
                    if let Some((_, value)) = record.extras.last_mut() {
                        value.push('\n');
                        value.push_str(line);
                    }
                }
            }
        } else if indent == 4 && line.trim_start().starts_with("NotificationRecord(") {
            let package = line.split_once("pkg=").and_then(|(_, rest)| rest.split(' ').next());
            records.push(Record { package: package.unwrap_or("").to_owned(), ..Record::default() });
        } else if indent == 2 && !line.trim().is_empty() {
            break;
        } else if indent == 6
            && let Some(record) = records.last_mut()
        {
            let line = line.trim();
            if line == "extras={" {
                in_extras = true;
            } else if let Some(flags) = line.strip_prefix("flags=") {
                record.hidden = hidden(flags);
            } else if let Some(ms) = line.strip_prefix("mUpdateTimeMs=") {
                record.at = ms.parse::<i64>().ok().map(|ms| ms / 1000);
            }
        }
    }
    let mut shown: Vec<_> = records.into_iter().filter_map(Record::show).collect();
    shown.sort_by_key(|n| std::cmp::Reverse(n.at));
    shown.truncate(MAX);
    Some(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dump_of_android_9_without_the_noise_of_the_system() {
        let list = parse(include_str!("../../fixtures/notifications.txt")).unwrap();
        let want = |title: &str, text: &str, at| Notification {
            package: "com.example.game".into(),
            title: title.into(),
            text: text.into(),
            at: Some(at),
        };
        assert_eq!(
            list,
            [
                want(
                    "Làng của bạn (số 1)",
                    "Quân đã sẵn sàng!\n  Vào chơi ngay = có quà",
                    1797994900
                ),
                want("Khiên sắp hết", "Còn 30 phút", 1797994800),
            ]
        );
    }

    #[test]
    fn no_notifications_is_not_the_same_as_no_answer() {
        let head = "Current Notification Manager state:\n";
        assert_eq!(parse(&format!("{head}  mUseAttentionLight=false\n")), Some(vec![]));
        assert_eq!(parse(""), None);
        assert_eq!(parse("Can't find service: notification\n"), None);
    }

    #[test]
    fn flags_of_old_and_new_android() {
        for shown in ["0x0", "0x10", "AUTO_CANCEL", "", "0"] {
            assert!(!hidden(shown), "{shown}");
        }
        for not_shown in ["0x2", "0x62", "0x200", "AUTO_CANCEL|GROUP_SUMMARY", "ONGOING_EVENT"] {
            assert!(hidden(not_shown), "{not_shown}");
        }
    }
}
