//! Zero-dependency 5-field cron parser and background schedule runner.

use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Datelike, Local, Timelike};

use crate::{
    agent,
    protocol::{BackendEvent, EntryDto, EntryKindDto},
    state::AppState,
};

/// Spawns the background scheduler loop that checks enabled routines every 30s.
pub fn spawn_scheduler(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let mut last_minute_key = String::new();
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let now = Local::now();
            let minute_key = now.format("%Y-%m-%d %H:%M").to_string();
            if minute_key == last_minute_key {
                continue;
            }
            last_minute_key = minute_key;
            tick_schedules(&state, now);
        }
    });
}

fn tick_schedules(state: &Arc<AppState>, now: DateTime<Local>) {
    let settings = state.settings();
    if !settings.schedules.run_in_background {
        return;
    }
    if settings.schedules.quiet_hours
        && in_quiet_hours(now, &settings.schedules.quiet_start, &settings.schedules.quiet_end)
    {
        return;
    }

    let due: Vec<(u32, u32, String, String, String)> = {
        let guard = state.data.lock().expect("state mutex poisoned");
        guard
            .bootstrap
            .routines
            .iter()
            .filter(|r| r.on && cron_matches(&r.cron, now))
            .map(|r| {
                (
                    r.id,
                    r.bot,
                    r.name.clone(),
                    r.about.clone(),
                    r.cron.clone(),
                )
            })
            .collect()
    };

    for (routine_id, bot_id, name, about, cron) in due
        .into_iter()
        .take(settings.schedules.max_concurrent.max(1) as usize)
    {
        let session_id = {
            let guard = state.data.lock().expect("state mutex poisoned");
            guard
                .bootstrap
                .bots
                .iter()
                .find(|b| b.id == bot_id)
                .map(|b| b.session)
        };
        let Some(session_id) = session_id else {
            continue;
        };
        // Never interrupt an active direct user conversation in that bot
        if state.is_session_running(session_id) {
            continue;
        }
        trigger_routine(state.clone(), routine_id, session_id, bot_id, name, about, cron);
    }
}

/// Immediately triggers a routine on its owning bot session (used by both the
/// background cron tick and the user clicking "Run now").
pub fn trigger_routine(
    state: Arc<AppState>,
    routine_id: u32,
    session_id: u32,
    bot_id: u32,
    name: String,
    about: String,
    cron: String,
) {
    let now = Local::now();
    let last_run = now.format("Today %H:%M").to_string();
    let next = describe_next_run(&cron, now);

    let note_id = state.next_id();
    let prompt_id = state.next_id();
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        if let Some(r) = guard
            .bootstrap
            .routines
            .iter_mut()
            .find(|r| r.id == routine_id)
        {
            r.ran_in = Some(session_id);
            r.last_run = Some(last_run.clone());
            r.last_error = None;
            r.next = next.clone();
        }
        if let Some(s) = guard
            .bootstrap
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            s.entries.push(EntryDto {
                id: note_id,
                body: EntryKindDto::Routine { name: name.clone() },
                at: Some("Now".into()),
                read: true,
                from: Some(bot_id),
                reactions: Vec::new(),
                reply_to: None,
                edited: false,
            });
            s.entries.push(EntryDto {
                id: prompt_id,
                body: EntryKindDto::Said {
                    text: format!("[Scheduled run · {name}]: {about}"),
                    files: Vec::new(),
                },
                at: None,
                read: true,
                from: Some(bot_id),
                reactions: Vec::new(),
                reply_to: None,
                edited: false,
            });
        }
    }
    state.save();

    state.emit(BackendEvent::ScheduleStatus {
        routine_id,
        last_run,
        last_error: None,
        next,
    });

    agent::spawn_session_turn(
        state,
        session_id,
        vec![Some(bot_id)],
        None,
        Some((routine_id, name)),
    );
}

/// Evaluates a standard 5-field cron expression: `minute hour day-of-month month day-of-week`.
pub fn cron_matches(expr: &str, dt: DateTime<Local>) -> bool {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return false;
    }
    let dow = dt.weekday().num_days_from_sunday(); // 0 = Sun .. 6 = Sat
    field_matches(parts[0], dt.minute(), 0, 59)
        && field_matches(parts[1], dt.hour(), 0, 23)
        && field_matches(parts[2], dt.day(), 1, 31)
        && field_matches(parts[3], dt.month(), 1, 12)
        && (field_matches(parts[4], dow, 0, 7) || (dow == 0 && field_matches(parts[4], 7, 0, 7)))
}

fn field_matches(spec: &str, value: u32, min: u32, max: u32) -> bool {
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (range_part, step) = match part.split_once('/') {
            Some((lhs, rhs)) => {
                let Ok(s) = rhs.parse::<u32>() else {
                    continue;
                };
                if s == 0 {
                    continue;
                }
                (lhs, s)
            }
            None => (part, 1),
        };
        if range_part == "*" {
            if (value - min) % step == 0 {
                return true;
            }
            continue;
        }
        if let Some((start_s, end_s)) = range_part.split_once('-') {
            if let (Ok(start), Ok(end)) = (start_s.parse::<u32>(), end_s.parse::<u32>()) {
                if value >= start.max(min)
                    && value <= end.min(max)
                    && (value - start) % step == 0
                {
                    return true;
                }
            }
        } else if let Ok(exact) = range_part.parse::<u32>() {
            if value == exact {
                return true;
            }
        }
    }
    false
}

pub fn describe_next_run(cron: &str, from: DateTime<Local>) -> String {
    let mut candidate = from + chrono::Duration::minutes(1);
    for _ in 0..(60 * 24 * 8) {
        if cron_matches(cron, candidate) {
            return if candidate.date_naive() == from.date_naive() {
                candidate.format("Today at %H:%M").to_string()
            } else {
                candidate.format("%a %H:%M").to_string()
            };
        }
        candidate += chrono::Duration::minutes(1);
    }
    "Scheduled".into()
}

fn in_quiet_hours(now: DateTime<Local>, start: &str, end: &str) -> bool {
    let parse_hm = |s: &str| -> Option<u32> {
        let (h, m) = s.trim().split_once(':')?;
        Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?)
    };
    let (Some(s), Some(e)) = (parse_hm(start), parse_hm(end)) else {
        return false;
    };
    let cur = now.hour() * 60 + now.minute();
    if s <= e {
        cur >= s && cur < e
    } else {
        // Overnight window (e.g. 22:00 -> 08:00)
        cur >= s || cur < e
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn cron_parser_handles_wildcards_steps_ranges_and_lists() {
        let dt = Local.with_ymd_and_hms(2026, 12, 7, 9, 30, 0).unwrap(); // Monday
        assert!(cron_matches("30 9 * * 1-5", dt));
        assert!(cron_matches("*/15 9 * * *", dt));
        assert!(cron_matches("0,30 8,9 * * 1", dt));
        assert!(!cron_matches("0 9 * * 1-5", dt));
        assert!(!cron_matches("30 9 * * 0,6", dt));
    }
}
