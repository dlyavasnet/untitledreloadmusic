//! The ten band equaliser for the mpv backend.

use crate::store::Config;

const NORMALIZE: &str = "loudnorm=I=-16:LRA=11:TP=-2:dual_mono=true,aresample=48000";

pub const BANDS: [(u32, &str); 10] = [
    (32, "32"), (64, "64"), (125, "125"), (250, "250"), (500, "500"),
    (1000, "1k"), (2000, "2k"), (4000, "4k"), (8000, "8k"), (16000, "16k"),
];

pub const PRESETS: [(&str, [f32; 10]); 7] = [
    ("Flat", [0.0; 10]),
    ("Bass+", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Treble+", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 3.0, 4.0, 5.0]),
    ("Vocal", [-2.0, -1.0, 0.0, 1.0, 3.0, 4.0, 3.0, 1.0, 0.0, -1.0]),
    ("Lo-Fi", [3.0, 2.0, 0.0, -2.0, -4.0, -4.0, -3.0, -3.0, -4.0, -5.0]),
    ("Loudness", [5.0, 4.0, 2.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0]),
    ("Acoustic", [3.0, 2.0, 0.0, 1.0, 2.0, 3.0, 2.0, 1.0, 1.0, 2.0]),
];

pub fn filter(cfg: &Config) -> String {
    if cfg.eq_bypass || (cfg.preamp == 0.0 && cfg.eq.iter().all(|g| *g == 0.0)) {
        return format!("lavfi=[{NORMALIZE}]");
    }
    let mut chain = vec![NORMALIZE.to_string(), format!("volume={:.1}dB", cfg.preamp)];
    for ((frequency, _), gain) in BANDS.iter().zip(cfg.eq) {
        if gain != 0.0 {
            chain.push(format!("equalizer=f={frequency}:t=o:w=1:g={gain:.1}"));
        }
    }
    chain.push("alimiter=limit=0.891:level=false:latency=true".into());
    format!("lavfi=[{}]", chain.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_bypass_keeps_normalization() {
        let mut cfg = Config::default();
        assert_eq!(filter(&cfg), format!("lavfi=[{NORMALIZE}]"));
        cfg.eq[0] = 6.0;
        assert!(filter(&cfg).contains("volume=0.0dB,equalizer=f=32:t=o:w=1:g=6.0"));
        cfg.eq_bypass = true;
        assert_eq!(filter(&cfg), format!("lavfi=[{NORMALIZE}]"));
    }

    /// mpv must accept the chain it is given.
    #[test]
    #[ignore = "mpv"]
    fn mpv_accepts_filter() {
        let cfg = Config { eq: PRESETS[1].1, preamp: -3.0, ..Config::default() };
        let out = std::process::Command::new(crate::tools::find("mpv").unwrap())
            .args(["--no-video", "--ao=null", "--length=1", "av://lavfi:sine"])
            .arg(format!("--af={}", filter(&cfg)))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    }
}
