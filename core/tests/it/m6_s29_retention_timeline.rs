// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S29: the retention simulation of the timeline matches `restic forget`, and the preview of
//! a destination becomes the same timeline. Real restic with temp
//! repositories and backdated snapshots (`restic backup --time`) in Europe/Zurich.

use crate::common;
use common::VersionDependent;

use kestic_core::backup::execute_forget_dry_run_with;
use kestic_core::model::{
    Backup, Destination, ForgetReason, KeepCount, ResticDuration, RetentionPolicy, Source,
};
use kestic_core::retention::sim::{RetentionRule, apply_policy};
use kestic_core::retention::timeline::preview_timeline;
use kestic_core::schedule::scheduler::TimezoneSpec;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;
use time::macros::datetime;

const ZONE: &str = "Europe/Zurich";

/// Local times (Europe/Zurich) of the snapshots: two per day and per hour, gaps, both DST
/// changes of 2026, a time exactly one and eight days and 40 days and a half hour before the
/// newest, month ends, a leap day, the year change with ISO week 1 starting in December and
/// ISO week 53 of 2020.
const TIMES: [&str; 44] = [
    "2026-11-29 12:00:00",
    "2026-11-29 11:40:00",
    "2026-11-29 09:30:00",
    "2026-11-28 22:00:00",
    "2026-11-28 12:00:00",
    "2026-11-27 12:00:00",
    "2026-11-25 08:00:00",
    "2026-11-24 12:00:00",
    "2026-11-22 18:00:00",
    "2026-11-21 12:00:00",
    "2026-11-16 07:00:00",
    "2026-11-15 12:00:00",
    "2026-11-09 12:00:00",
    "2026-11-01 00:30:00",
    "2026-10-31 23:30:00",
    "2026-10-29 12:00:00",
    "2026-10-25 12:00:00",
    "2026-10-25 01:30:00",
    "2026-10-24 12:00:00",
    "2026-10-20 12:30:00",
    "2026-10-20 12:00:00",
    "2026-09-30 12:00:00",
    "2026-08-31 12:00:00",
    "2026-07-15 12:00:00",
    "2026-06-30 12:00:00",
    "2026-05-31 12:00:00",
    "2026-04-30 12:00:00",
    "2026-03-31 12:00:00",
    "2026-03-29 12:00:00",
    "2026-03-28 12:00:00",
    "2026-03-03 12:00:00",
    "2026-02-28 12:00:00",
    "2026-01-01 12:00:00",
    "2025-12-31 12:00:00",
    "2025-12-29 12:00:00",
    "2025-12-28 12:00:00",
    "2025-06-15 12:00:00",
    "2024-12-31 12:00:00",
    "2024-02-29 12:00:00",
    "2023-12-31 12:00:00",
    "2022-07-01 12:00:00",
    "2021-01-03 12:00:00",
    "2020-12-31 12:00:00",
    "2020-12-28 12:00:00",
];

/// A temp repository with snapshots of backup `b1` and the rig to run restic on it.
struct Scenario {
    _dir: TempDir,
    rig: common::ResticRig,
    dest: Destination,
    password: String,
    repo_dir: PathBuf,
    src_dir: PathBuf,
    backup: Backup,
    label: &'static str,
}

impl Scenario {
    fn new(label: &'static str, restic_bin: &Path) -> Self {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::write(src_dir.join("data.txt"), b"retention timeline").expect("write data");
        let rig =
            common::ResticRig::new(dir.path(), restic_bin, datetime!(2026-11-29 12:00:00 UTC));
        let (dest, password) = rig.local_repo("Timeline", &repo_dir);
        let backup = Backup::new("b1", Source::folder(&src_dir), dest.id.clone()).expect("b1");
        Self {
            _dir: dir,
            rig,
            dest,
            password,
            repo_dir,
            src_dir,
            backup,
            label,
        }
    }

    fn restic(&self) -> Command {
        let mut cmd = Command::new(&self.rig.resolved.binary);
        cmd.arg("-r")
            .arg(&self.repo_dir)
            .env("RESTIC_PASSWORD", &self.password)
            .env("RESTIC_CACHE_DIR", &self.rig.cache_dir)
            .env("TZ", ZONE);
        cmd
    }

    /// Writes a snapshot of the backup at the local time `time`.
    fn snapshot(&self, time: &str) {
        let out = self
            .restic()
            .args(["backup", "--quiet", "--time", time, "--tag"])
            .arg(self.backup.tag())
            .arg(&self.src_dir)
            .output()
            .expect("spawn restic backup");
        assert!(
            out.status.success(),
            "{}: restic backup --time {time} failed: {}",
            self.label,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The snapshot times of the repository as restic writes them.
    fn snapshot_times(&self) -> Vec<String> {
        let out = self
            .restic()
            .args(["snapshots", "--json", "--no-lock"])
            .output()
            .expect("spawn restic snapshots");
        assert!(out.status.success(), "{}: restic snapshots", self.label);
        let list: Vec<serde_json::Value> =
            serde_json::from_slice(&out.stdout).expect("parse snapshots");
        list.iter()
            .filter_map(|s| s["time"].as_str().map(str::to_string))
            .collect()
    }

    /// What `restic forget --dry-run --json` keeps with `policy`: per kept snapshot time its
    /// reasons, and the times it removes.
    fn restic_forget(&self, policy: &RetentionPolicy) -> Verdict {
        let out = self
            .restic()
            .args(["forget", "--dry-run", "--json", "--no-lock"])
            .args(policy.to_forget_args())
            .output()
            .expect("spawn restic forget");
        assert!(
            out.status.success(),
            "{}: restic forget failed: {}",
            self.label,
            String::from_utf8_lossy(&out.stderr)
        );
        let groups: Vec<serde_json::Value> =
            serde_json::from_slice(&out.stdout).expect("parse forget output");
        assert_eq!(groups.len(), 1, "{}: one group", self.label);
        let group = &groups[0];
        let instant =
            |s: &serde_json::Value| instant_of(s["time"].as_str().expect("snapshot time"));
        let kept = group["reasons"]
            .as_array()
            .expect("reasons")
            .iter()
            .map(|r| {
                let reasons = r["matches"]
                    .as_array()
                    .expect("matches")
                    .iter()
                    .map(|m| normalized(m.as_str().expect("match")))
                    .collect();
                (instant(&r["snapshot"]), reasons)
            })
            .collect();
        let removed = group["remove"]
            .as_array()
            .map_or_else(Vec::new, |list| list.iter().map(instant).collect());
        Verdict { kept, removed }
    }
}

/// Kept snapshots (instant → reasons) and removed snapshots (instants).
#[derive(Debug, PartialEq)]
struct Verdict {
    kept: BTreeMap<i128, Vec<String>>,
    removed: Vec<i128>,
}

/// The instant of a time restic writes, in nanoseconds.
fn instant_of(raw: &str) -> i128 {
    raw.parse::<jiff::Timestamp>()
        .unwrap_or_else(|e| panic!("restic time {raw}: {e}"))
        .as_nanosecond()
}

/// A reason of restic as Kestic writes it back; one Kestic does not know stays as it is.
fn normalized(raw: &str) -> String {
    ForgetReason::parse(raw).map_or_else(|| raw.to_string(), |r| r.to_string())
}

/// What the simulation keeps with `policy` on the snapshots at `times`.
fn simulated(times: &[String], policy: &RetentionPolicy) -> Verdict {
    let zone = jiff::tz::TimeZone::get(ZONE).expect("time zone");
    let zoned: Vec<jiff::ZonedDateTime> = times
        .iter()
        .map(|t| {
            t.parse::<jiff::Timestamp>()
                .expect("time")
                .to_zoned_datetime(zone.clone())
        })
        .collect();
    let snaps = apply_policy(&zoned, policy);
    let kept = snaps
        .iter()
        .filter(|s| s.keep)
        .map(|s| {
            (
                s.time.timestamp().as_nanosecond(),
                s.reasons.iter().map(ToString::to_string).collect(),
            )
        })
        .collect();
    let removed = snaps
        .iter()
        .filter(|s| !s.keep)
        .map(|s| s.time.timestamp().as_nanosecond())
        .collect();
    Verdict { kept, removed }
}

fn count(n: u32) -> Option<KeepCount> {
    Some(KeepCount::Count(n))
}

fn within(raw: &str) -> Option<ResticDuration> {
    Some(ResticDuration::parse(raw).expect("valid duration"))
}

/// The policies compared: every rule by count, every rule by period, both mixed, counts beyond
/// the snapshots («oldest») with «unlimited», and cutoffs exactly on a snapshot and across the
/// DST change.
fn policies() -> Vec<(&'static str, RetentionPolicy)> {
    let empty = RetentionPolicy::empty;
    vec![
        (
            "by count",
            RetentionPolicy {
                keep_last: count(3),
                keep_hourly: count(5),
                keep_daily: count(7),
                keep_weekly: count(5),
                keep_monthly: count(12),
                keep_yearly: count(3),
                ..empty()
            },
        ),
        (
            "by period",
            RetentionPolicy {
                keep_within: within("3d"),
                keep_within_hourly: within("48h"),
                keep_within_daily: within("10d"),
                keep_within_weekly: within("2m"),
                keep_within_monthly: within("1y"),
                keep_within_yearly: within("4y"),
                ..empty()
            },
        ),
        (
            "mixed",
            RetentionPolicy {
                keep_within_daily: within("14d"),
                keep_yearly: Some(KeepCount::Unlimited),
                ..RetentionPolicy::standard()
            },
        ),
        (
            "counts left",
            RetentionPolicy {
                keep_monthly: count(100),
                keep_weekly: Some(KeepCount::Unlimited),
                keep_yearly: count(50),
                ..empty()
            },
        ),
        (
            "periods with the oldest inside",
            RetentionPolicy {
                keep_within_weekly: within("6y"),
                keep_within_monthly: within("7y"),
                keep_within_yearly: within("10y"),
                ..empty()
            },
        ),
        (
            "cutoffs",
            RetentionPolicy {
                keep_within: within("1m"),
                keep_within_daily: within("8d"),
                keep_within_weekly: within("40d"),
                ..empty()
            },
        ),
    ]
}

/// Local times (Europe/Zurich) whose newest is at 02:30, so that «one month back» lands in the
/// hour that occurs twice at the end of summer time.
const FOLD_TIMES: [&str; 5] = [
    "2026-11-25 02:30:00",
    "2026-10-25 02:45:00",
    "2026-10-25 02:30:00",
    "2026-10-25 02:15:00",
    "2026-10-24 12:00:00",
];

/// AC-M6-29-2 (a), (b) for a cutoff in the repeated hour and for rules by period that keep the
/// oldest snapshot.
#[test]
fn ac_m6_29_2_simulation_matches_restic_at_the_dst_fold() {
    for (label, restic_bin) in
        common::restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M6-29-2"))
    {
        let sc = Scenario::new(label, &restic_bin);
        for time in FOLD_TIMES {
            sc.snapshot(time);
        }
        let times = sc.snapshot_times();
        let policies = [
            RetentionPolicy {
                keep_within: within("1m"),
                ..RetentionPolicy::empty()
            },
            RetentionPolicy {
                keep_within_daily: within("1m"),
                keep_within_yearly: within("1y"),
                ..RetentionPolicy::empty()
            },
        ];
        for policy in policies {
            let restic = sc.restic_forget(&policy);
            let sim = simulated(&times, &policy);
            let restic_kept: Vec<&i128> = restic.kept.keys().collect();
            let sim_kept: Vec<&i128> = sim.kept.keys().collect();
            assert_eq!(
                sim_kept, restic_kept,
                "{label}, {policy:?}: (a) the same kept snapshots"
            );
            assert_eq!(
                sim.kept, restic.kept,
                "{label}, {policy:?}: (b) the same reasons"
            );
        }
    }
}

/// AC-M6-29-2: with backdated snapshots in a temp repository and the same rules, (a) the
/// simulation keeps and removes the same snapshots as `forget --dry-run --json`, and (b) gives
/// every kept snapshot the reasons restic gives, for rules by count and by period.
#[test]
fn ac_m6_29_2_simulation_matches_restic_forget() {
    for (label, restic_bin) in
        common::restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M6-29-2"))
    {
        let sc = Scenario::new(label, &restic_bin);
        for time in TIMES {
            sc.snapshot(time);
        }
        let times = sc.snapshot_times();
        assert_eq!(times.len(), TIMES.len(), "{label}: every snapshot written");
        for (name, policy) in policies() {
            let restic = sc.restic_forget(&policy);
            let sim = simulated(&times, &policy);
            let restic_kept: Vec<&i128> = restic.kept.keys().collect();
            let sim_kept: Vec<&i128> = sim.kept.keys().collect();
            assert_eq!(
                sim_kept, restic_kept,
                "{label}, {name}: (a) the same kept snapshots"
            );
            let mut restic_removed = restic.removed.clone();
            let mut sim_removed = sim.removed.clone();
            restic_removed.sort_unstable();
            sim_removed.sort_unstable();
            assert_eq!(
                sim_removed, restic_removed,
                "{label}, {name}: (a) the same removed snapshots"
            );
            assert_eq!(
                sim.kept, restic.kept,
                "{label}, {name}: (b) the same reasons"
            );
        }
    }
}

/// AC-M6-29-3 (a): the retention preview of a destination (`forget --dry-run --json` through
/// Kestic) becomes the timeline: the snapshots that go are on it as removed, every kept one
/// carries restic's reasons and sits in the lanes of its rules. (b) is the GUI smoke: the page
/// previews its rules before they are saved.
#[test]
fn ac_m6_29_3_preview_timeline_from_forget() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let mut sc = Scenario::new(label, &restic_bin);
        for time in &TIMES[..12] {
            sc.snapshot(time);
        }
        let edited = RetentionPolicy {
            keep_daily: count(3),
            keep_within_weekly: within("10d"),
            ..RetentionPolicy::empty()
        };
        sc.backup.retention = edited.clone();
        let preview = execute_forget_dry_run_with(
            &sc.backup,
            &sc.dest,
            &sc.rig.runtime(),
            None,
            &[("TZ", ZONE)],
        )
        .unwrap_or_else(|e| panic!("{label}: preview failed: {e}"));
        let restic = sc.restic_forget(&edited);
        let timeline = preview_timeline(
            &preview,
            &edited,
            datetime!(2026-11-29 12:00:00 UTC),
            &TimezoneSpec::Named(ZONE.to_string()),
        );

        assert_eq!(
            timeline.snapshots.len(),
            12,
            "{label}: every snapshot on the timeline"
        );
        assert_eq!(
            timeline.removed,
            restic.removed.len(),
            "{label}: (a) removed ones"
        );
        assert!(
            timeline.removed > 0,
            "{label}: the scenario removes snapshots"
        );
        for snap in &timeline.snapshots {
            let instant = snap.time.unix_timestamp_nanos();
            match restic.kept.get(&instant) {
                Some(reasons) => {
                    assert!(snap.keep, "{label}: (a) {} is kept", snap.time);
                    let shown: Vec<String> = snap.reasons.iter().map(|r| normalized(r)).collect();
                    assert_eq!(
                        &shown, reasons,
                        "{label}: (a) restic's reasons of {}",
                        snap.time
                    );
                    assert!(snap.lane.is_some(), "{label}: a kept one is in a lane");
                }
                None => {
                    assert!(!snap.keep, "{label}: (a) {} is shown as removed", snap.time);
                    assert_eq!(snap.lane, None, "{label}: (a) no lane for a removed one");
                }
            }
        }
        let rules: Vec<RetentionRule> = timeline.lanes.iter().map(|l| l.rule).collect();
        assert_eq!(
            rules,
            vec![RetentionRule::KeepDaily, RetentionRule::KeepWithinWeekly],
            "{label}: the lanes of the previewed rules"
        );
    }
}
