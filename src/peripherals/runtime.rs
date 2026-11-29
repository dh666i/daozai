use super::{Device, Transport};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct Discharge {
    samples: Vec<f64>, // Minutes per percentage point in completed observation windows.
    anchor: Option<(i64, u8)>,
    last: Option<(i64, u8)>,
    armed: bool,
    full_announced: bool,
}

impl Discharge {
    fn observe(&mut self, now: i64, d: &Device) -> bool {
        let Some(level) = d.level.filter(|n| *n <= 100) else {
            self.anchor = None;
            self.last = None;
            return false;
        };
        let continuous = self
            .last
            .is_some_and(|(t, _)| (0..=180).contains(&(now - t)));
        if !continuous {
            self.forget_live();
        }
        let mut notify = false;
        if level < 95 {
            self.full_announced = false;
        }
        if level == 100 {
            notify = self.armed && !self.full_announced;
            self.full_announced |= notify;
            self.armed = false;
        } else if d.charging == Some(true) {
            self.armed = true;
        } else if d.charging == Some(false) {
            self.armed = false;
            self.full_announced = false;
        }
        // An unknown charge flag can still yield a measured wireless discharge slope.
        if d.charging == Some(true)
            || (d.charging.is_none() && d.transport == Transport::Usb)
            || level == 100
        {
            self.anchor = None;
        } else {
            if self.last.is_some_and(|(_, old)| level > old) {
                self.anchor = None;
            }
            let (at, first) = *self.anchor.get_or_insert((now, level));
            let drop = first.saturating_sub(level);
            let minutes = (now - at) as f64 / 60.0;
            if drop >= 2 && minutes >= 5.0 {
                let rate = minutes / f64::from(drop);
                if (0.2..=1440.0).contains(&rate) {
                    self.samples.push(rate);
                    if self.samples.len() > 16 {
                        self.samples.remove(0);
                    }
                }
                self.anchor = Some((now, level));
            }
        }
        self.last = Some((now, level));
        notify
    }
    fn forget_live(&mut self) {
        self.last = None;
        self.anchor = None;
        self.armed = false;
    }
    fn estimate(&self, level: u8) -> Option<(u64, u64)> {
        let mut rates: Vec<_> = self
            .samples
            .iter()
            .copied()
            .filter(|v| v.is_finite() && *v > 0.0)
            .collect();
        if rates.len() < 3 {
            return None;
        }
        rates.sort_by(f64::total_cmp);
        let quantile = |index: usize| (rates[index] * f64::from(level)).round().max(1.0) as u64;
        Some((
            quantile(rates.len() / 4),
            quantile((rates.len() - 1) * 3 / 4),
        ))
    }
}

#[derive(Default)]
pub(super) struct History {
    entries: BTreeMap<String, Discharge>,
    path: Option<PathBuf>,
    observed: Option<i64>,
    saved: i64,
}
impl History {
    pub(super) fn poll(&mut self, devices: &[Device], now: i64) -> Vec<String> {
        if self.observed.is_some_and(|t| (0..10).contains(&(now - t))) {
            return vec![];
        }
        self.observed = Some(now);
        let path = self
            .path
            .get_or_insert_with(|| crate::model::config_dir().join("peripheral-runtime.json"));
        if self.saved == 0 {
            self.entries = std::fs::read(&*path)
                .ok()
                .and_then(|v| serde_json::from_slice(&v).ok())
                .unwrap_or_default();
            self.saved = now;
        }
        let mut events = vec![];
        let mut changed = false;
        for (id, entry) in &mut self.entries {
            if entry.last.is_some() && !devices.iter().any(|d| d.id == *id && d.level.is_some()) {
                entry.forget_live();
                changed = true;
            }
        }
        for d in devices {
            if d.level.is_none() {
                continue;
            }
            let entry = self.entries.entry(d.id.clone()).or_default();
            let before = (
                entry.samples.len(),
                entry.armed,
                entry.full_announced,
                entry.anchor,
            );
            if entry.observe(now, d) {
                events.push(d.name.clone());
            }
            changed |= before
                != (
                    entry.samples.len(),
                    entry.armed,
                    entry.full_announced,
                    entry.anchor,
                );
        }
        if changed || (!devices.is_empty() && now - self.saved >= 120) {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(body) = serde_json::to_vec(&self.entries) {
                let _ = crate::model::atomic_write(path, &body);
            }
            self.saved = now;
        }
        events
    }
    pub(super) fn label(&self, d: &Device) -> Option<String> {
        let level = d.level?;
        if level == 0
            || level == 100
            || d.charging == Some(true)
            || (d.charging.is_none() && d.transport == Transport::Usb)
        {
            return None;
        }
        let Some((lo, hi)) = self.entries.get(&d.id).and_then(|e| e.estimate(level)) else {
            return Some("续航学习中".into());
        };
        if hi < 90 {
            return Some(if lo == hi {
                format!("约 {lo} 分钟")
            } else {
                format!("约 {lo}–{hi} 分钟")
            });
        }
        let lo = (lo as f64 / 60.0).round() as u64;
        let hi = (hi as f64 / 60.0).round() as u64;
        Some(if lo == hi {
            format!("约 {hi} 小时")
        } else {
            format!("约 {lo}–{hi} 小时")
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn d(n: u8, c: bool) -> Device {
        Device {
            id: "test".into(),
            name: "鼠标".into(),
            kind: crate::bt::DeviceKind::Mouse,
            transport: Transport::Wireless24,
            level: Some(n),
            charging: Some(c),
            threshold: None,
        }
    }
    #[test]
    fn full_requires_observed_charge_and_fires_once() {
        let mut r = Discharge::default();
        assert!(!r.observe(100, &d(100, false)));
        assert!(!r.observe(130, &d(89, true)));
        assert!(r.observe(160, &d(100, true)));
        assert!(!r.observe(190, &d(100, false)));
        assert!(!r.observe(220, &d(83, true)));
        assert!(!r.observe(900, &d(100, false)));
    }
    #[test]
    fn estimates_require_real_discharge_and_ignore_sleep() {
        let mut r = Discharge::default();
        for i in 0..=36 {
            r.observe(100 + 60 * i, &d(75 - (i / 4) as u8, false));
        }
        assert_eq!(r.estimate(60), Some((240, 240)));
        let n = r.samples.len();
        r.observe(99999, &d(40, false));
        assert_eq!(n, r.samples.len());
    }
    #[test]
    fn a_new_charge_can_start_above_ninety_five() {
        let mut r = Discharge::default();
        assert!(!r.observe(100, &d(98, true)));
        assert!(r.observe(130, &d(100, true)));
        assert!(!r.observe(150, &d(99, true)));
        assert!(!r.observe(170, &d(100, true)));
        assert!(!r.observe(190, &d(98, false)));
        assert!(!r.observe(210, &d(99, true)));
        assert!(r.observe(230, &d(100, false)));
    }
}
