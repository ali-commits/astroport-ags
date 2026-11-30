use serde_json::Value;

/// This machine as AGS describes it (protocol 3 device facts); the adapter never probes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Device {
    pub gpu: String,
    pub vram_mib: Option<u64>,
    pub screen: Option<(u32, u32)>,
    pub nvidia: bool,
    /// For example `AuthenticAMD`; empty when unknown.
    pub cpu_vendor: String,
}

impl Device {
    /// From the `device` object AGS sends with `hello`, `launch.plan` and `job.plan`. Missing
    /// or malformed fields read as unknown, which gives the safe defaults.
    pub fn from_facts(facts: &Value) -> Device {
        let text = |key: &str| facts[key].as_str().unwrap_or_default().to_owned();
        let screen = facts["screen"].as_array().and_then(|size| match &size[..] {
            [w, h] => Some((
                u32::try_from(w.as_u64()?).ok()?,
                u32::try_from(h.as_u64()?).ok()?,
            )),
            _ => None,
        });
        let name = text("gpu_name");
        Device {
            gpu: if name.is_empty() {
                "unknown".into()
            } else {
                name
            },
            vram_mib: facts["vram_mib"].as_u64(),
            screen,
            nvidia: facts["gpu_vendor"] == "nvidia",
            cpu_vendor: text("cpu_vendor"),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Defaults {
    pub lighting: &'static str,
    pub dlss: bool,
}

pub fn defaults(d: &Device) -> Defaults {
    let vram = d.vram_mib.unwrap_or(0);
    Defaults {
        lighting: if vram >= 16 * 1024 {
            "original"
        } else {
            "fast"
        },
        dlss: d.nvidia,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nvidia_facts() {
        let d = Device::from_facts(&json!({
            "gpu_vendor": "nvidia", "gpu_name": "NVIDIA GeForce RTX 4080", "vram_mib": 16376,
            "cpu_vendor": "GenuineIntel", "cpu_level": "x86_64_v3", "os": "Linux",
            "screen": [3840, 2160]
        }));
        assert_eq!(
            d,
            Device {
                gpu: "NVIDIA GeForce RTX 4080".into(),
                vram_mib: Some(16376),
                screen: Some((3840, 2160)),
                nvidia: true,
                cpu_vendor: "GenuineIntel".into(),
            }
        );
        assert_eq!(
            defaults(&d),
            Defaults {
                lighting: "fast",
                dlss: true,
            }
        );
    }

    #[test]
    fn amd_facts_with_large_vram() {
        let d = Device::from_facts(&json!({
            "gpu_vendor": "amd", "gpu_name": "", "vram_mib": 16384, "cpu_vendor": "AuthenticAMD",
            "cpu_level": "x86_64_v3", "os": "Linux", "screen": null
        }));
        assert_eq!(d.gpu, "unknown");
        assert_eq!((d.screen, d.nvidia), (None, false));
        assert_eq!(
            defaults(&d),
            Defaults {
                lighting: "original",
                dlss: false,
            }
        );
    }

    #[test]
    fn missing_or_malformed_facts_are_safe() {
        let safe = Defaults {
            lighting: "fast",
            dlss: false,
        };
        for facts in [
            json!(null),
            json!({}),
            json!({"gpu_vendor": 3, "vram_mib": "lots", "screen": [1, -2]}),
            json!({"screen": [99999999999u64, 1]}),
        ] {
            let d = Device::from_facts(&facts);
            assert_eq!(defaults(&d), safe, "{facts}");
            assert_eq!(d.screen, None, "{facts}");
        }
    }
}
