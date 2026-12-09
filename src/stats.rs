#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub count: usize,
    pub min_ms: i32,
    pub max_ms: i32,
    pub average_ms: f64,
    pub p95_ms: f64,
    pub suggested_threshold_ms: i32,
}

/// Summarises measured playback durations; the suggested threshold is the longest
/// sub-second event (a notification ping) plus `headroom_ms`.
pub fn compute(durations_ms: &[f64], headroom_ms: i32) -> Summary {
    if durations_ms.is_empty() {
        return Summary::default();
    }

    let mut ordered = durations_ms.to_vec();
    ordered.sort_by(f64::total_cmp);

    let min = ordered[0].round_ties_even() as i32;
    let max = ordered[ordered.len() - 1].round_ties_even() as i32;
    let average = ordered.iter().sum::<f64>() / ordered.len() as f64;
    let p95_index = ((ordered.len() as f64 * 0.95).ceil() as usize).saturating_sub(1).min(ordered.len() - 1);
    let p95 = ordered[p95_index];

    let notification_max = ordered
        .iter()
        .rev()
        .find(|d| **d < 1000.0)
        .map_or(min, |d| d.round_ties_even() as i32);

    Summary {
        count: ordered.len(),
        min_ms: min,
        max_ms: max,
        average_ms: average,
        p95_ms: p95,
        suggested_threshold_ms: notification_max + headroom_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_longest_notification_plus_headroom() {
        let s = compute(&[300.0, 452.0, 2500.0, 3000.0], 150);
        assert_eq!(s.suggested_threshold_ms, 602);
        assert_eq!((s.min_ms, s.max_ms, s.count), (300, 3000, 4));
    }

    #[test]
    fn falls_back_to_min_when_no_short_events() {
        assert_eq!(compute(&[2000.0, 4000.0], 100).suggested_threshold_ms, 2100);
    }

    #[test]
    fn p95_uses_ceiling_index() {
        let durations: Vec<f64> = (1..=20).map(|d| d as f64 * 10.0).collect();
        assert_eq!(compute(&durations, 0).p95_ms, 190.0);
    }

    #[test]
    fn empty_is_default() {
        assert_eq!(compute(&[], 150), Summary::default());
    }
}
