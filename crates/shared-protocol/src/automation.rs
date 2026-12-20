//! Pure, platform-agnostic automation rules ("If -> Then") engine with hysteresis and priority.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Trigger condition for an automation rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum AutomationTrigger {
    /// True when the given executable name (case-insensitive, e.g. `"code.exe"`) is running.
    ProcessRunning(String),
    /// True when current local hour is inside `[start_hour, end_hour)`. Wraps midnight.
    /// `start_hour == end_hour` means always active.
    TimeRange { start_hour: u8, end_hour: u8 },
    /// True when SMTC music playback state matches the boolean.
    MusicPlaying(bool),
    /// True when the system is running on battery power.
    OnBattery,
}

/// Action performed when an automation rule is active.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum AutomationAction {
    SwitchPreset(String),
    SetTargetFps(u32),
    SetPostFxIntensity(f32),
    SetHudVisible(bool),
}

/// A single user-configurable automation rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationRule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub priority: i32,
    pub trigger: AutomationTrigger,
    pub action: AutomationAction,
}

impl AutomationRule {
    /// Returns a sanitized copy of the rule (trimmed strings, clamped ranges).
    pub fn sanitized(&self) -> Self {
        let trigger = match &self.trigger {
            AutomationTrigger::ProcessRunning(exe) => {
                AutomationTrigger::ProcessRunning(exe.trim().to_ascii_lowercase())
            }
            AutomationTrigger::TimeRange {
                start_hour,
                end_hour,
            } => AutomationTrigger::TimeRange {
                start_hour: start_hour % 24,
                end_hour: end_hour % 24,
            },
            AutomationTrigger::MusicPlaying(v) => AutomationTrigger::MusicPlaying(*v),
            AutomationTrigger::OnBattery => AutomationTrigger::OnBattery,
        };
        let action = match &self.action {
            AutomationAction::SwitchPreset(id) => {
                AutomationAction::SwitchPreset(id.trim().to_string())
            }
            AutomationAction::SetTargetFps(fps) => {
                AutomationAction::SetTargetFps((*fps).clamp(15, 240))
            }
            AutomationAction::SetPostFxIntensity(v) => {
                AutomationAction::SetPostFxIntensity(v.clamp(0.0, 1.0))
            }
            AutomationAction::SetHudVisible(v) => AutomationAction::SetHudVisible(*v),
        };
        Self {
            id: self.id.trim().to_string(),
            name: self.name.trim().to_string(),
            enabled: self.enabled,
            priority: self.priority,
            trigger,
            action,
        }
    }
}

/// Two disabled-by-default example rules bundled with Substrata.
pub fn default_automation_rules() -> Vec<AutomationRule> {
    vec![
        AutomationRule {
            id: "example-night-mode".to_string(),
            name: "Night mode".to_string(),
            enabled: false,
            priority: 10,
            trigger: AutomationTrigger::TimeRange {
                start_hour: 22,
                end_hour: 7,
            },
            action: AutomationAction::SetPostFxIntensity(0.5),
        },
        AutomationRule {
            id: "example-coding-focus".to_string(),
            name: "Coding focus".to_string(),
            enabled: false,
            priority: 20,
            trigger: AutomationTrigger::ProcessRunning("code.exe".to_string()),
            action: AutomationAction::SetTargetFps(30),
        },
    ]
}

/// Snapshot of system signals evaluated by [`AutomationEngine`].
#[derive(Debug, Clone, Default)]
pub struct AutomationContext {
    pub running_processes: HashSet<String>,
    pub hour: u8,
    pub music_playing: bool,
    pub on_battery: bool,
}

/// Evaluates whether a trigger matches `ctx`.
pub fn trigger_matches(trigger: &AutomationTrigger, ctx: &AutomationContext) -> bool {
    match trigger {
        AutomationTrigger::ProcessRunning(exe) => {
            let needle = exe.trim().to_ascii_lowercase();
            !needle.is_empty() && ctx.running_processes.contains(&needle)
        }
        AutomationTrigger::TimeRange {
            start_hour,
            end_hour,
        } => {
            let start = start_hour % 24;
            let end = end_hour % 24;
            let h = ctx.hour % 24;
            if start == end {
                true
            } else if start < end {
                h >= start && h < end
            } else {
                h >= start || h < end
            }
        }
        AutomationTrigger::MusicPlaying(expected) => ctx.music_playing == *expected,
        AutomationTrigger::OnBattery => ctx.on_battery,
    }
}

/// Resolved winning overrides across all currently active rules.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedActions {
    pub switch_preset: Option<String>,
    pub target_fps: Option<u32>,
    pub post_fx_intensity: Option<f32>,
    pub hud_visible: Option<bool>,
}

#[derive(Debug, Clone, Default)]
struct RuleTrackState {
    active: bool,
    pending_since: Option<(bool, Duration)>,
}

/// Stateful evaluator enforcing per-rule hysteresis (~2 s hold before activating/deactivating).
#[derive(Debug, Clone, Default)]
pub struct AutomationEngine {
    states: HashMap<String, RuleTrackState>,
    hysteresis: Duration,
}

impl AutomationEngine {
    pub const DEFAULT_HYSTERESIS: Duration = Duration::from_secs(2);

    pub fn new(hysteresis: Duration) -> Self {
        Self {
            states: HashMap::new(),
            hysteresis,
        }
    }

    /// Evaluates all rules against `ctx` at timestamp `now` and returns winning actions.
    pub fn evaluate(
        &mut self,
        rules: &[AutomationRule],
        ctx: &AutomationContext,
        now: Duration,
    ) -> ResolvedActions {
        let mut active_indices: Vec<(usize, i32)> = Vec::new();
        let seen_ids: HashSet<&str> = rules.iter().map(|r| r.id.as_str()).collect();
        self.states.retain(|k, _| seen_ids.contains(k.as_str()));

        for (idx, rule) in rules.iter().enumerate() {
            if !rule.enabled {
                self.states.remove(&rule.id);
                continue;
            }
            let matched = trigger_matches(&rule.trigger, ctx);
            let entry = self.states.entry(rule.id.clone()).or_default();
            if matched == entry.active {
                entry.pending_since = None;
            } else {
                match entry.pending_since {
                    Some((target, since)) if target == matched => {
                        if now.saturating_sub(since) >= self.hysteresis {
                            entry.active = matched;
                            entry.pending_since = None;
                        }
                    }
                    _ => {
                        if self.hysteresis.is_zero() {
                            entry.active = matched;
                            entry.pending_since = None;
                        } else {
                            entry.pending_since = Some((matched, now));
                        }
                    }
                }
            }
            if entry.active {
                active_indices.push((idx, rule.priority));
            }
        }

        // Highest priority wins; ties go to earlier index.
        active_indices.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let mut out = ResolvedActions::default();
        for (idx, _) in active_indices {
            match &rules[idx].action {
                AutomationAction::SwitchPreset(id) if out.switch_preset.is_none() => {
                    out.switch_preset = Some(id.clone());
                }
                AutomationAction::SetTargetFps(fps) if out.target_fps.is_none() => {
                    out.target_fps = Some(*fps);
                }
                AutomationAction::SetPostFxIntensity(v) if out.post_fx_intensity.is_none() => {
                    out.post_fx_intensity = Some(*v);
                }
                AutomationAction::SetHudVisible(v) if out.hud_visible.is_none() => {
                    out.hud_visible = Some(*v);
                }
                _ => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_matching_covers_process_time_wrap_battery_and_music() {
        let mut procs = HashSet::new();
        procs.insert("code.exe".to_string());
        let ctx = AutomationContext {
            running_processes: procs,
            hour: 23,
            music_playing: true,
            on_battery: true,
        };
        assert!(trigger_matches(
            &AutomationTrigger::ProcessRunning("Code.EXE".into()),
            &ctx
        ));
        assert!(!trigger_matches(
            &AutomationTrigger::ProcessRunning("blender.exe".into()),
            &ctx
        ));
        assert!(trigger_matches(
            &AutomationTrigger::TimeRange {
                start_hour: 22,
                end_hour: 7,
            },
            &ctx
        ));
        assert!(!trigger_matches(
            &AutomationTrigger::TimeRange {
                start_hour: 9,
                end_hour: 18,
            },
            &ctx
        ));
        assert!(trigger_matches(
            &AutomationTrigger::TimeRange {
                start_hour: 5,
                end_hour: 5,
            },
            &ctx
        ));
        assert!(trigger_matches(&AutomationTrigger::MusicPlaying(true), &ctx));
        assert!(trigger_matches(&AutomationTrigger::OnBattery, &ctx));
    }

    #[test]
    fn engine_enforces_hysteresis_and_priority() {
        let rules = vec![
            AutomationRule {
                id: "low".into(),
                name: "Low".into(),
                enabled: true,
                priority: 1,
                trigger: AutomationTrigger::OnBattery,
                action: AutomationAction::SetTargetFps(45),
            },
            AutomationRule {
                id: "high".into(),
                name: "High".into(),
                enabled: true,
                priority: 10,
                trigger: AutomationTrigger::OnBattery,
                action: AutomationAction::SetTargetFps(30),
            },
        ];
        let mut engine = AutomationEngine::new(Duration::from_secs(2));
        let on_batt = AutomationContext {
            on_battery: true,
            ..Default::default()
        };
        let plugged = AutomationContext::default();

        // t=0: match starts, not yet active
        assert_eq!(engine.evaluate(&rules, &on_batt, Duration::from_secs(0)).target_fps, None);
        // t=1: still waiting
        assert_eq!(engine.evaluate(&rules, &on_batt, Duration::from_secs(1)).target_fps, None);
        // t=2: activates, highest priority (30) wins
        assert_eq!(engine.evaluate(&rules, &on_batt, Duration::from_secs(2)).target_fps, Some(30));
        // t=3: unplugged, still active during hysteresis
        assert_eq!(engine.evaluate(&rules, &plugged, Duration::from_secs(3)).target_fps, Some(30));
        // t=5: hysteresis expired, deactivated
        assert_eq!(engine.evaluate(&rules, &plugged, Duration::from_secs(5)).target_fps, None);
    }
}
