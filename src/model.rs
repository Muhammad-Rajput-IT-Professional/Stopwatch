use serde::{Deserialize, Serialize};

pub const APP_TITLE: &str = "Stop Watch";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Theme {
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Lap {
    pub number: usize,
    pub split_ms: u64,
    pub total_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Stopwatch {
    pub id: u64,
    pub name: String,
    pub elapsed_ms: u64,
    pub started_at_ms: Option<u64>,
    pub laps: Vec<Lap>,
}

impl Stopwatch {
    pub fn new(id: u64, name: String) -> Self {
        Self {
            id,
            name,
            elapsed_ms: 0,
            started_at_ms: None,
            laps: Vec::new(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.started_at_ms.is_some()
    }

    pub fn elapsed_at(&self, now_ms: u64) -> u64 {
        self.elapsed_ms.saturating_add(
            self.started_at_ms
                .map(|started| now_ms.saturating_sub(started))
                .unwrap_or_default(),
        )
    }

    pub fn toggle(&mut self, now_ms: u64) {
        if let Some(started_at_ms) = self.started_at_ms.take() {
            self.elapsed_ms = self
                .elapsed_ms
                .saturating_add(now_ms.saturating_sub(started_at_ms));
        } else {
            self.started_at_ms = Some(now_ms);
        }
    }

    pub fn reset(&mut self) {
        self.elapsed_ms = 0;
        if self.is_running() {
            self.started_at_ms = Some(epoch_millis());
        }
        self.laps.clear();
    }

    pub fn adjust(&mut self, delta_ms: i64, now_ms: u64) {
        let current = self.elapsed_at(now_ms) as i128;
        let adjusted = (current + i128::from(delta_ms)).max(0) as u64;
        if self.is_running() {
            self.elapsed_ms = adjusted;
            self.started_at_ms = Some(now_ms);
        } else {
            self.elapsed_ms = adjusted;
        }
    }

    pub fn record_lap(&mut self, now_ms: u64) {
        let total_ms = self.elapsed_at(now_ms);
        let previous_total = self.laps.last().map(|lap| lap.total_ms).unwrap_or_default();
        self.laps.push(Lap {
            number: self.laps.len() + 1,
            split_ms: total_ms.saturating_sub(previous_total),
            total_ms,
        });
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AppData {
    pub title: String,
    pub theme: Theme,
    pub stopwatches: Vec<Stopwatch>,
    #[serde(default)]
    pub floating_position: Option<[i32; 2]>,
}

impl Default for AppData {
    fn default() -> Self {
        Self {
            title: APP_TITLE.to_owned(),
            theme: Theme::Dark,
            stopwatches: Vec::new(),
            floating_position: None,
        }
    }
}

pub fn format_duration(milliseconds: u64) -> String {
    let centiseconds = (milliseconds % 1_000) / 10;
    let seconds = (milliseconds / 1_000) % 60;
    let minutes = (milliseconds / 60_000) % 60;
    let hours = milliseconds / 3_600_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{centiseconds:02}")
}

pub fn epoch_millis() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};

    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_time_uses_elapsed_delta_and_pause_accumulates() {
        let mut stopwatch = Stopwatch::new(1, "Test".to_owned());
        stopwatch.toggle(1_000);
        assert_eq!(stopwatch.elapsed_at(3_250), 2_250);
        stopwatch.toggle(4_000);
        assert_eq!(stopwatch.elapsed_at(9_000), 3_000);
    }

    #[test]
    fn lap_splits_are_differences_from_previous_lap() {
        let mut stopwatch = Stopwatch::new(1, "Test".to_owned());
        stopwatch.elapsed_ms = 3_000;
        stopwatch.record_lap(0);
        stopwatch.elapsed_ms = 8_500;
        stopwatch.record_lap(0);
        assert_eq!(stopwatch.laps[1].split_ms, 5_500);
        assert_eq!(stopwatch.laps[1].total_ms, 8_500);
    }

    #[test]
    fn adjustments_never_make_elapsed_time_negative() {
        let mut stopwatch = Stopwatch::new(1, "Test".to_owned());
        stopwatch.elapsed_ms = 250;
        stopwatch.adjust(-1_000, 0);
        assert_eq!(stopwatch.elapsed_ms, 0);
    }

    #[test]
    fn formatting_keeps_hours_and_centiseconds() {
        assert_eq!(format_duration(3_723_450), "01:02:03.45");
    }

    #[test]
    fn settings_without_a_floating_position_remain_compatible() {
        let data: AppData =
            serde_json::from_str(r#"{"title":"Stopwatch","theme":"Dark","stopwatches":[]}"#)
                .unwrap();
        assert!(data.floating_position.is_none());
    }
}
