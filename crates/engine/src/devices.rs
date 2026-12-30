//! Audio device enumeration and settings.
//!
//! Everything here is best-effort and panic-free: on a headless machine
//! (no host, no devices, enumeration error) the list functions return an
//! empty vec, and the config choosers fall back to the device default.

use cpal::traits::{DeviceTrait, HostTrait};

/// User-facing audio settings. `None` everywhere means "device default".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioSettings {
    /// Output device name as reported by [`list_output_devices`].
    /// Unknown names fall back to the default device.
    pub output_device: Option<String>,
    /// Input device name as reported by [`list_input_devices`].
    /// Unknown names fall back to the default device.
    pub input_device: Option<String>,
    /// Requested sample rate in Hz; honoured only when a supported
    /// config range on the chosen device covers it.
    pub sample_rate: Option<u32>,
    /// Requested buffer size in frames; clamped into the supported
    /// range when the device reports one, ignored when it does not.
    pub buffer_frames: Option<u32>,
}

/// One enumerated device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub is_default: bool,
    /// Common sample rates covered by the device's supported ranges,
    /// ascending. May be empty if the device reports no ranges.
    pub sample_rates: Vec<u32>,
    /// Channel count of the device's default config (or the widest
    /// supported range when there is no default config).
    pub channels: u16,
    /// Supported buffer-size range in frames, when reported.
    pub buffer_range: Option<(u32, u32)>,
}

const COMMON_RATES: [u32; 11] = [
    8_000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
];

fn describe(device: &cpal::Device, default_name: Option<&str>, input: bool) -> Option<DeviceInfo> {
    let name = device.to_string();
    if name.is_empty() {
        return None;
    }
    let ranges: Vec<cpal::SupportedStreamConfigRange> = if input {
        device
            .supported_input_configs()
            .map(|it| it.collect())
            .unwrap_or_default()
    } else {
        device
            .supported_output_configs()
            .map(|it| it.collect())
            .unwrap_or_default()
    };
    let mut sample_rates: Vec<u32> = Vec::new();
    let mut buffer_range: Option<(u32, u32)> = None;
    let mut widest_channels = 0u16;
    for range in &ranges {
        widest_channels = widest_channels.max(range.channels());
        for &rate in &COMMON_RATES {
            if rate >= range.min_sample_rate()
                && rate <= range.max_sample_rate()
                && !sample_rates.contains(&rate)
            {
                sample_rates.push(rate);
            }
        }
        if let cpal::SupportedBufferSize::Range { min, max } = range.buffer_size() {
            buffer_range = Some(match buffer_range {
                None => (*min, *max),
                Some((lo, hi)) => (lo.min(*min), hi.max(*max)),
            });
        }
    }
    sample_rates.sort_unstable();
    let default_config = if input {
        device.default_input_config().ok()
    } else {
        device.default_output_config().ok()
    };
    let channels = default_config
        .as_ref()
        .map(|c| c.channels())
        .unwrap_or(widest_channels);
    if let Some(cfg) = &default_config {
        let rate = cfg.sample_rate();
        if rate > 0 && !sample_rates.contains(&rate) {
            sample_rates.push(rate);
            sample_rates.sort_unstable();
        }
        if buffer_range.is_none() {
            if let cpal::SupportedBufferSize::Range { min, max } = cfg.buffer_size() {
                buffer_range = Some((*min, *max));
            }
        }
    }
    Some(DeviceInfo {
        is_default: default_name == Some(name.as_str()),
        name,
        sample_rates,
        channels,
        buffer_range,
    })
}

fn list_devices(input: bool) -> Vec<DeviceInfo> {
    let host = cpal::default_host();
    let default_name = if input {
        host.default_input_device().map(|d| d.to_string())
    } else {
        host.default_output_device().map(|d| d.to_string())
    };
    let devices: Vec<cpal::Device> = if input {
        match host.input_devices() {
            Ok(it) => it.collect(),
            Err(_) => return Vec::new(),
        }
    } else {
        match host.output_devices() {
            Ok(it) => it.collect(),
            Err(_) => return Vec::new(),
        }
    };
    // Some backends list the same device several times; keep the first
    // entry per name, OR-ing the default flag.
    let mut out: Vec<DeviceInfo> = Vec::new();
    for device in &devices {
        if let Some(info) = describe(device, default_name.as_deref(), input) {
            if let Some(existing) = out.iter_mut().find(|d| d.name == info.name) {
                existing.is_default |= info.is_default;
            } else {
                out.push(info);
            }
        }
    }
    out
}

/// Output devices on the default host; empty when none/headless.
pub fn list_output_devices() -> Vec<DeviceInfo> {
    list_devices(false)
}

/// Input devices on the default host; empty when none/headless.
pub fn list_input_devices() -> Vec<DeviceInfo> {
    list_devices(true)
}

/// Sample rate the output stream would run at for `settings`
/// (same config choice as playback), or `None` headless. Lets the
/// GUI build a mixer snapshot at the device rate before starting.
pub fn output_sample_rate(settings: &AudioSettings) -> Option<u32> {
    let device = find_output_device(settings)?;
    choose_config(&device, settings, false)
        .ok()
        .map(|(_, _, r)| r)
}

pub(crate) fn find_output_device(settings: &AudioSettings) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Some(name) = &settings.output_device {
        if let Ok(devices) = host.output_devices() {
            for device in devices {
                if &device.to_string() == name {
                    return Some(device);
                }
            }
        }
    }
    host.default_output_device()
}

pub(crate) fn find_input_device(settings: &AudioSettings) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Some(name) = &settings.input_device {
        if let Ok(devices) = host.input_devices() {
            for device in devices {
                if &device.to_string() == name {
                    return Some(device);
                }
            }
        }
    }
    host.default_input_device()
}

/// Choose a stream config for `device`, honouring the requested rate /
/// buffer only where a supported range covers them. Returns the config
/// plus its channel count and sample rate. `Err` only when the device
/// has no default config at all.
pub(crate) fn choose_config(
    device: &cpal::Device,
    settings: &AudioSettings,
    input: bool,
) -> Result<(cpal::StreamConfig, usize, u32), String> {
    let default = if input {
        device.default_input_config()
    } else {
        device.default_output_config()
    }
    .map_err(|e| format!("no {} config: {e}", if input { "input" } else { "output" }))?;

    let mut chosen: Option<cpal::SupportedStreamConfig> = None;
    if let Some(rate) = settings.sample_rate.filter(|&r| r > 0) {
        let ranges: Vec<cpal::SupportedStreamConfigRange> = if input {
            device
                .supported_input_configs()
                .map(|it| it.collect())
                .unwrap_or_default()
        } else {
            device
                .supported_output_configs()
                .map(|it| it.collect())
                .unwrap_or_default()
        };
        // Prefer f32 (our callback type) at the default channel count,
        // then f32 at any width, then anything covering the rate.
        let score = |r: &cpal::SupportedStreamConfigRange| -> u8 {
            let f32_fmt = r.sample_format() == cpal::SampleFormat::F32;
            let same_ch = r.channels() == default.channels();
            match (f32_fmt, same_ch) {
                (true, true) => 3,
                (true, false) => 2,
                (false, true) => 1,
                (false, false) => 0,
            }
        };
        let mut best: Option<(u8, cpal::SupportedStreamConfigRange)> = None;
        for range in ranges {
            if rate < range.min_sample_rate() || rate > range.max_sample_rate() {
                continue;
            }
            let s = score(&range);
            if best.as_ref().map(|(bs, _)| s > *bs).unwrap_or(true) {
                best = Some((s, range));
            }
        }
        if let Some((_, range)) = best {
            chosen = range.try_with_sample_rate(rate);
        }
    }

    let supported = chosen.unwrap_or(default);
    let channels = supported.channels() as usize;
    let sample_rate = supported.sample_rate();
    let mut config = supported.config();
    if let Some(frames) = settings.buffer_frames.filter(|&f| f > 0) {
        if let cpal::SupportedBufferSize::Range { min, max } = supported.buffer_size() {
            if min <= max {
                config.buffer_size = cpal::BufferSize::Fixed(frames.clamp(*min, *max));
            }
        }
        // Unknown range: leave the backend default rather than risk a
        // stream-build failure for an unverifiable request.
    }
    Ok((config, channels.max(1), sample_rate.max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_default_is_all_none() {
        let s = AudioSettings::default();
        assert_eq!(s.output_device, None);
        assert_eq!(s.input_device, None);
        assert_eq!(s.sample_rate, None);
        assert_eq!(s.buffer_frames, None);
    }

    #[test]
    fn device_lists_do_not_panic() {
        for info in list_output_devices()
            .into_iter()
            .chain(list_input_devices())
        {
            assert!(!info.name.is_empty());
            let mut sorted = info.sample_rates.clone();
            sorted.sort_unstable();
            assert_eq!(info.sample_rates, sorted);
            if let Some((lo, hi)) = info.buffer_range {
                assert!(lo <= hi);
            }
        }
    }
}
