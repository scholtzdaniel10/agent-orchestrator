//! Reads the Cursor plan's usage from the Cursor CLI's own `/usage` screen. The CLI has no flag for
//! it, so this types the command into a terminal nobody sees. No prompt is sent, so it spends
//! nothing, and Legate never touches Cursor's sign-in.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use legate_core::UsageWindow;
use legate_providers::{Bin, cursor_history};
use legate_pty::{Typed, run_typed};

const TIMEOUT: Duration = Duration::from_secs(45);
/// Printed instead of the numbers when Cursor cannot give them.
const REFUSALS: [&str; 3] = [
    "Not logged in",
    "Failed to load usage",
    "not available for this",
];

/// Blocking: call it from a blocking task. `dir` is a folder only this check uses.
pub(crate) fn read(bin: &Bin, dir: &Path) -> Result<UsageWindow, String> {
    std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let mut args = bin.args.clone();
    args.push("--trust".into());
    let cwd = dir.to_string_lossy().into_owned();
    let mut typed = 0;
    let out = run_typed(&bin.command, &args, &cwd, TIMEOUT, |text, quiet| {
        let settled = quiet >= Duration::from_millis(600);
        match typed {
            0 if settled && text.contains('→') => {
                typed = 1;
                Typed::Type("/usage")
            }
            1 if settled => {
                typed = 2;
                Typed::Type("\r")
            }
            2 if settled && (parse(text, Utc::now()).is_some() || refusal(text).is_some()) => {
                Typed::Done
            }
            _ => Typed::Wait,
        }
    });
    forget_chats(&cwd);
    let out = out.map_err(|err| err.to_string())?;
    parse(&out.output, Utc::now()).ok_or_else(|| match refusal(&out.output) {
        Some(line) => format!("Cursor: {line}"),
        None => "The Cursor CLI did not show its usage.".into(),
    })
}

fn refusal(text: &str) -> Option<&str> {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| REFUSALS.iter().any(|word| line.contains(word)))
}

/// The CLI files an empty chat for each start; this folder's are all ours, so they go.
fn forget_chats(cwd: &str) {
    let Some(root) = cursor_history::chats_root() else {
        return;
    };
    for dir in cursor_history::folder_dirs(&root) {
        if cursor_history::folder_cwd(&dir).as_deref() == Some(cwd) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// `Included 12% used` and `Resets 02 Jan` off the screen. The day is in UTC and has no year.
fn parse(text: &str, now: DateTime<Utc>) -> Option<UsageWindow> {
    let used = text.rsplit_once("Included")?.1.split_once('%')?.0;
    let used: f64 = used.trim().trim_start_matches('<').trim().parse().ok()?;
    if !(0.0..=1000.0).contains(&used) {
        return None;
    }
    Some(UsageWindow {
        name: legate_router::DASHBOARD_WINDOW.into(),
        utilization: (used / 100.0).min(1.0),
        resets_at: text
            .rsplit_once("Resets ")
            .and_then(|(_, rest)| reset_day(rest, now)),
    })
}

fn reset_day(text: &str, now: DateTime<Utc>) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let (mut day, mut month) = (None, None);
    for word in text.split_whitespace().take(2) {
        if let Ok(number) = word.parse::<u32>() {
            day = Some(number);
        } else {
            let word = word.to_lowercase();
            month = MONTHS.iter().position(|name| word.starts_with(name));
        }
    }
    let (day, month) = (day?, u32::try_from(month?).ok()? + 1);
    let today = now.date_naive();
    [today.year(), today.year() + 1]
        .into_iter()
        .filter_map(|year| NaiveDate::from_ymd_opt(year, month, day))
        .find(|date| *date > today)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|date| date.and_utc().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: &str = "→ Plan, search, build anything\n   → /usageShow plan and on-demand usage\n  Loading usage data...\n Usage • PremiumResets 02 Jan   \n Monthly plan and on-demand usage\n\n Category        CurrentUsage\n Included        12% used█░░░   \n   Auto14% used█░░   \n   API0% used░░   \n On-Demand       $0———   \n\n No monthly limit";

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn reads_the_included_share_and_the_next_reset() {
        let read = parse(SCREEN, at("2026-12-27T18:51:00Z")).unwrap();
        assert_eq!(read.name, "dashboard");
        assert!((read.utilization - 0.12).abs() < 1e-9);
        assert_eq!(read.resets_at, Some(at("2027-01-02T00:00:00Z").timestamp()));
        let american = SCREEN.replace("02 Jan", "Jan 30");
        assert_eq!(
            parse(&american, at("2026-01-03T00:00:00Z"))
                .unwrap()
                .resets_at,
            Some(at("2026-01-30T00:00:00Z").timestamp())
        );
    }

    #[test]
    fn a_screen_without_numbers_is_not_a_reading() {
        let now = at("2026-12-27T18:51:00Z");
        assert!(parse("Loading usage data...", now).is_none());
        assert!(refusal(" Not logged in. Run /login first.").is_some());
        let unknown_day = SCREEN.replace("Resets 02 Jan", "Current period");
        assert_eq!(parse(&unknown_day, now).unwrap().resets_at, None);
    }

    /// Asks the CLI on this computer: cargo test -p legate-app real_cursor -- --ignored --nocapture
    #[test]
    #[ignore = "needs a signed-in Cursor CLI"]
    fn real_cursor_usage() {
        let dir = std::env::temp_dir().join("legate-cursor-usage");
        let bin = legate_providers::CursorAdapter::new(None).resolved_bin();
        let started = std::time::Instant::now();
        println!("{:?} in {:?}", read(&bin, &dir).unwrap(), started.elapsed());
    }
}
