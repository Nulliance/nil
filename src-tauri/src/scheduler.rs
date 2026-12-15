//! Zero-dependency 5-field cron parser and background schedule runner,
//! including quiet-hours enforcement, skill gating, and missed-run catch-up.

use std::{collections::HashSet, sync::Arc, time::Duration};

use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};

use crate::{
    agent,
    protocol::{LogLevel, RoutineDto},
    state::{AppState, BackgroundJob, BackgroundJobKind},
    tools::EnabledSkills,
};

/// Spawns the background scheduler loop that catches up missed runs on launch
/// (when `schedules.catch_up_missed` is enabled) and checks enabled routines every 30s.
pub fn spawn_scheduler(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        // Optional startup catch-up for schedules missed while the app was closed
        run_missed_catch_up(&state, Local::now());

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

fn run_missed_catch_up(state: &Arc<AppState>, now: DateTime<Local>) {
    let settings = state.settings();
    let (last_tick, has_routines) = {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        let prev = guard.last_scheduler_tick_unix;
        guard.last_scheduler_tick_unix = Some(now.timestamp());
        (prev, !guard.bootstrap.routines.is_empty())
    };
    if settings.schedules.catch_up_missed && has_routines {
        state.save();
    }

    if !settings.schedules.catch_up_missed || !settings.schedules.run_in_background {
        return;
    }
    if settings.schedules.quiet_hours
        && in_quiet_hours(now, &settings.schedules.quiet_start, &settings.schedules.quiet_end)
    {
        return;
    }
    let Some(prev_ts) = last_tick else {
        return;
    };
    let Some(prev_dt) = Local.timestamp_opt(prev_ts, 0).single() else {
        return;
    };
    if now <= prev_dt + chrono::Duration::minutes(1) {
        return;
    }

    let routines = {
        let guard = state.data.lock().expect("state mutex poisoned");
        guard.bootstrap.routines.clone()
    };
    let missed = find_missed_routines(&routines, prev_dt, now);
    if missed.is_empty() {
        return;
    }

    state.log(
        LogLevel::Info,
        "scheduler",
        &format!("Catching up {} missed schedule(s)", missed.len()),
    );

    for r in missed {
        if !EnabledSkills::for_session(state, Some(r.bot)).schedules {
            continue;
        }
        let session_id = {
            let guard = state.data.lock().expect("state mutex poisoned");
            guard
                .bootstrap
                .bots
                .iter()
                .find(|b| b.id == r.bot)
                .map(|b| b.session)
        };
        if let Some(session_id) = session_id {
            let job = BackgroundJob {
                id: state.next_id(),
                label: format!("Catch-up · {}", r.name),
                kind: BackgroundJobKind::Routine {
                    routine_id: r.id,
                    bot_id: r.bot,
                    name: r.name,
                    about: r.about,
                    cron: r.cron,
                },
            };
            agent::dispatch_background_job(state.clone(), session_id, job);
        }
    }
}

fn tick_schedules(state: &Arc<AppState>, now: DateTime<Local>) {
    {
        let mut guard = state.data.lock().expect("state mutex poisoned");
        guard.last_scheduler_tick_unix = Some(now.timestamp());
    }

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

    for (routine_id, bot_id, name, about, cron) in due {
        // Respect both global and per-bot "Schedules" skill toggle
        if !EnabledSkills::for_session(state, Some(bot_id)).schedules {
            continue;
        }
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
        state.log(
            LogLevel::Info,
            "scheduler",
            &format!("Triggering schedule '{name}' (routine #{routine_id}) on session {session_id}"),
        );
        // Never interrupt an active direct user conversation: queue politely behind it!
        let job = BackgroundJob {
            id: state.next_id(),
            label: format!("Schedule · {name}"),
            kind: BackgroundJobKind::Routine {
                routine_id,
                bot_id,
                name,
                about,
                cron,
            },
        };
        agent::dispatch_background_job(state.clone(), session_id, job);
    }
}

/// Immediately triggers a routine on its owning bot session (used when user clicks "Run now").
pub fn trigger_routine(
    state: Arc<AppState>,
    routine_id: u32,
    session_id: u32,
    bot_id: u32,
    name: String,
    about: String,
    cron: String,
) {
    let job = BackgroundJob {
        id: state.next_id(),
        label: format!("Schedule · {name}"),
        kind: BackgroundJobKind::Routine {
            routine_id,
            bot_id,
            name,
            about,
            cron,
        },
    };
    agent::dispatch_background_job(state, session_id, job);
}

/// Pre-parsed 5-field cron bitmask for O(1) allocation-free timestamp checks.
#[derive(Clone, Copy)]
struct ParsedCron {
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
}

impl ParsedCron {
    fn parse(expr: &str) -> Option<Self> {
        let mut iter = expr.split_whitespace();
        let (m, h, dom, mon, dow) = (
            iter.next()?,
            iter.next()?,
            iter.next()?,
            iter.next()?,
            iter.next()?,
        );
        if iter.next().is_some() {
            return None;
        }
        let minutes = field_mask(m, 0, 59)?;
        let hours = field_mask(h, 0, 23)? as u32;
        let days = field_mask(dom, 1, 31)? as u32;
        let months = field_mask(mon, 1, 12)? as u16;
        let mut raw_dow = field_mask(dow, 0, 7)?;
        // Both 0 and 7 represent Sunday
        if (raw_dow & (1 << 7)) != 0 {
            raw_dow |= 1;
        }
        let weekdays = (raw_dow & 0x7f) as u8;
        Some(Self {
            minutes,
            hours,
            days,
            months,
            weekdays,
        })
    }

    #[inline]
    fn matches_day(&self, dt: DateTime<Local>) -> bool {
        let dow = dt.weekday().num_days_from_sunday();
        (self.months & (1u16 << dt.month())) != 0
            && (self.days & (1u32 << dt.day())) != 0
            && (self.weekdays & (1u8 << dow)) != 0
    }

    #[inline]
    fn matches(&self, dt: DateTime<Local>) -> bool {
        (self.minutes & (1u64 << dt.minute())) != 0
            && (self.hours & (1u32 << dt.hour())) != 0
            && self.matches_day(dt)
    }
}

fn field_mask(spec: &str, min: u32, max: u32) -> Option<u64> {
    if spec.is_empty() {
        return None;
    }
    let mut mask = 0u64;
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
            let mut v = min;
            while v <= max {
                mask |= 1u64 << v;
                v += step;
            }
        } else if let Some((start_s, end_s)) = range_part.split_once('-') {
            if let (Ok(start), Ok(end)) = (start_s.parse::<u32>(), end_s.parse::<u32>()) {
                let mut v = start.max(min);
                let hi = end.min(max);
                while v <= hi {
                    if (v - start) % step == 0 {
                        mask |= 1u64 << v;
                    }
                    v += 1;
                }
            }
        } else if let Ok(exact) = range_part.parse::<u32>() {
            if exact >= min && exact <= max {
                mask |= 1u64 << exact;
            }
            if step > 1 {
                let mut v = exact.max(min);
                while v <= max {
                    if v >= exact && (v - exact) % step == 0 {
                        mask |= 1u64 << v;
                    }
                    v += 1;
                }
            }
        }
    }
    Some(mask)
}

/// Finds enabled routines that would have fired at least once between `since` (exclusive)
/// and `now` (inclusive), scanning at most the last 24 hours.
pub fn find_missed_routines(
    routines: &[RoutineDto],
    since: DateTime<Local>,
    now: DateTime<Local>,
) -> Vec<RoutineDto> {
    let mut pending: Vec<(&RoutineDto, ParsedCron)> = routines
        .iter()
        .filter(|r| r.on)
        .filter_map(|r| ParsedCron::parse(&r.cron).map(|p| (r, p)))
        .collect();
    if pending.is_empty() {
        return Vec::new();
    }
    let earliest = (now - chrono::Duration::hours(24)).max(since);
    let mut cursor = earliest + chrono::Duration::minutes(1);
    let mut seen: HashSet<u32> = HashSet::new();
    let mut missed = Vec::new();
    while cursor <= now && !pending.is_empty() {
        // Retain preserves schedule order for ties. Once a routine has matched,
        // stop polling it; duplicate IDs still produce just one catch-up job.
        pending.retain(|(r, cron)| {
            if !cron.matches(cursor) {
                return true;
            }
            if seen.insert(r.id) {
                missed.push((*r).clone());
            }
            false
        });
        cursor += chrono::Duration::minutes(1);
    }
    missed
}

/// Validates that `expr` is a syntactically valid 5-field cron expression.
pub fn is_valid_cron(expr: &str) -> bool {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return false;
    }
    let bounds = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];
    parts.iter().zip(bounds).all(|(spec, (min, max))| {
        !spec.is_empty()
            && spec.split(',').all(|part| {
                let part = part.trim();
                let (range_part, step_ok) = match part.split_once('/') {
                    Some((lhs, rhs)) => (lhs, rhs.parse::<u32>().is_ok_and(|s| s > 0)),
                    None => (part, true),
                };
                if !step_ok {
                    return false;
                }
                if range_part == "*" {
                    return true;
                }
                if let Some((a, b)) = range_part.split_once('-') {
                    matches!(
                        (a.parse::<u32>(), b.parse::<u32>()),
                        (Ok(s), Ok(e)) if s >= min && e <= max && s <= e
                    )
                } else {
                    range_part
                        .parse::<u32>()
                        .is_ok_and(|v| v >= min && v <= max)
                }
            })
    })
}

/// Evaluates a standard 5-field cron expression: `minute hour day-of-month month day-of-week`.
pub fn cron_matches(expr: &str, dt: DateTime<Local>) -> bool {
    ParsedCron::parse(expr).is_some_and(|c| c.matches(dt))
}

pub fn describe_next_run(cron: &str, from: DateTime<Local>) -> String {
    let Some(parsed) = ParsedCron::parse(cron) else {
        return "Scheduled".into();
    };
    if parsed.minutes == 0 || parsed.hours == 0 || parsed.days == 0 || parsed.months == 0 || parsed.weekdays == 0 {
        return "Scheduled".into();
    }
    let limit = from + chrono::Duration::days(8);
    let mut candidate = from + chrono::Duration::minutes(1);
    while candidate <= limit {
        if !parsed.matches_day(candidate) {
            // Jump to 00:00 of the next day
            let remaining_mins = (24 - candidate.hour()) * 60 - candidate.minute();
            candidate += chrono::Duration::minutes(i64::from(remaining_mins));
            continue;
        }
        if (parsed.hours & (1u32 << candidate.hour())) == 0 {
            // Jump to minute 0 of the next hour
            let remaining_mins = 60 - candidate.minute();
            candidate += chrono::Duration::minutes(i64::from(remaining_mins));
            continue;
        }
        if (parsed.minutes & (1u64 << candidate.minute())) != 0 {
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

    #[test]
    fn cron_parser_handles_wildcards_steps_ranges_and_lists() {
        let dt = Local.with_ymd_and_hms(2026, 12, 7, 9, 30, 0).unwrap(); // Monday
        assert!(cron_matches("30 9 * * 1-5", dt));
        assert!(cron_matches("*/15 9 * * *", dt));
        assert!(cron_matches("0,30 8,9 * * 1", dt));
        assert!(!cron_matches("0 9 * * 1-5", dt));
        assert!(!cron_matches("30 9 * * 0,6", dt));
        assert!(cron_matches("0/15 9 * * *", dt));
        assert!(!cron_matches("10/15 9 * * *", dt));
        assert!(is_valid_cron("30 9 * * 1-5"));
        assert!(!is_valid_cron("99 9 * * *"));
        assert!(!is_valid_cron("invalid"));
    }

    #[test]
    fn catch_up_preserves_first_run_and_input_order_for_ties() {
        let since = Local.with_ymd_and_hms(2026, 12, 7, 8, 59, 0).unwrap();
        let now = since + chrono::Duration::hours(2);
        let routine = |id, cron: &str| RoutineDto {
            id, bot: 1, name: format!("Check {id}"), cron: cron.into(),
            when: String::new(), about: String::new(), next: String::new(),
            on: true, ran_in: None, last_run: None, last_error: None,
        };
        let routines = [
            routine(4, "15 9 * * *"),
            routine(2, "*/5 * * * *"),
            routine(8, "0 9 * * *"),
            routine(2, "1 9 * * *"),
            routine(9, "0 15 * * *"),
        ];
        let missed = find_missed_routines(&routines, since, now);
        assert_eq!(missed.iter().map(|r| r.id).collect::<Vec<_>>(), [2, 8, 4]);
        assert_eq!(missed[0].cron, "*/5 * * * *");
    }

    #[test]
    fn catch_up_detects_missed_routines_once() {
        let since = Local.with_ymd_and_hms(2026, 12, 7, 8, 50, 0).unwrap();
        let now = Local.with_ymd_and_hms(2026, 12, 7, 9, 20, 0).unwrap();
        let routines = vec![
            RoutineDto {
                id: 1,
                bot: 1,
                name: "Morning check".into(),
                cron: "0 9 * * 1-5".into(),
                when: "Weekdays 9:00".into(),
                about: "Check status".into(),
                next: String::new(),
                on: true,
                ran_in: None,
                last_run: None,
                last_error: None,
            },
            RoutineDto {
                id: 2,
                bot: 1,
                name: "Paused check".into(),
                cron: "5 9 * * *".into(),
                when: "Daily 9:05".into(),
                about: "Paused".into(),
                next: String::new(),
                on: false,
                ran_in: None,
                last_run: None,
                last_error: None,
            },
            RoutineDto {
                id: 3,
                bot: 1,
                name: "Afternoon check".into(),
                cron: "0 16 * * *".into(),
                when: "Daily 16:00".into(),
                about: "Later".into(),
                next: String::new(),
                on: true,
                ran_in: None,
                last_run: None,
                last_error: None,
            },
        ];
        let missed = find_missed_routines(&routines, since, now);
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].id, 1);
    }
}
