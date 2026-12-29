use std::time::{Duration, Instant};

/// Feedback rate for a live task. A steady edit gets a short 8 Hz burst,
/// an unchanged display settles at 2 Hz. Parked sessions have no capturer.
#[derive(Default)]
pub(super) struct Cadence {
    last: Option<(u64, Instant)>,
    last_frame: Option<Instant>,
}

impl Cadence {
    pub(super) fn sample(&mut self, signature: u64, now: Instant) -> (Duration, Duration) {
        let changed = match self.last {
            Some((previous, at)) if previous == signature => at,
            _ => now,
        };
        self.last = Some((signature, changed));
        let period = match now.saturating_duration_since(changed).as_millis() {
            0..=500 => Duration::from_millis(125),
            501..=2000 => Duration::from_millis(250),
            _ => Duration::from_millis(500),
        };
        let elapsed = self.last_frame.replace(now).map_or(period, |last| now.saturating_duration_since(last));
        (period, elapsed.clamp(Duration::from_millis(1), Duration::from_secs(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(windows, feature = "portable-mcp"))]
    #[test]
    fn hardware_or_fallback_encodes_current_picture_and_privacy_keyframes() {
        use opendyv_platform::{DisplayInfo, H264ScreenCapturer, inspect_annex_b_frame};
        let display = DisplayInfo {
            id: 1,
            name: "synthetic".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1200,
            scale_factor: 1.0,
            is_primary: true,
        };
        let frames = [20u8, 20, 240, 20].map(|v| vec![v; 1920 * 1200 * 4]).to_vec();
        let mut video = H264ScreenCapturer::from_rgba_frames(display, frames, 1280, 8).unwrap();
        let hardware = video.try_hardware();
        eprintln!("hardware activation: {hardware:?}");
        let mut samples = Vec::new();
        for index in 0..4 {
            if index == 2 {
                video.request_keyframe();
            }
            let picture = video.capture_and_encode().unwrap();
            if index == 0 || index == 2 {
                let nal = inspect_annex_b_frame(&picture.annex_b);
                assert!(
                    picture.is_keyframe && nal.has_idr && nal.has_pps && nal.sps.unwrap().is_compatible_with_42e01f()
                );
            }
            samples.push(video.activity_signature());
        }
        assert_eq!(samples[0], samples[1]);
        assert_ne!(samples[1], samples[2]);
        assert_eq!(samples[0], samples[3]);
    }

    #[test]
    fn slows_on_still_images_and_restores_on_change() {
        let mut cadence = Cadence::default();
        let epoch = Instant::now();
        for (ms, stamp, want) in [(0, 1, 125), (501, 1, 250), (2100, 1, 500), (2600, 1, 500), (2700, 2, 125)] {
            let (interval, elapsed) = cadence.sample(stamp, epoch + Duration::from_millis(ms));
            assert_eq!(interval.as_millis(), want);
            if ms == 2700 {
                assert_eq!(elapsed.as_millis(), 100);
            }
        }
    }
}
