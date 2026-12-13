//! `codec` module: hardware video acceleration capabilities, ported from
//! codec_linux.c. Upstream dlopens libva/libva-drm and interrogates each
//! /dev/dri/renderD node; this port runs vainfo per render node instead
//! and maps its profile/entrypoint listing onto codec types. The RT
//! format attribute check upstream performs has no vainfo equivalent, so
//! listed entrypoints are taken at face value. The VDPAU fallback needs
//! a live X11 display and is not ported.

use crate::{
    instance::Instance,
    json::{Json, JsonOutcome},
    modules::Row,
};

/// The FFCodecType bitfield, in print order.
#[derive(Clone, Copy, PartialEq, Eq)]
struct CodecType(u32);

const H263: CodecType = CodecType(1 << 2);
const MJPEG: CodecType = CodecType(1 << 3);
const MPEG2: CodecType = CodecType(1 << 5);
const DIVX_XVID: CodecType = CodecType(1 << 6);
const H264: CodecType = CodecType(1 << 7);
const VC1: CodecType = CodecType(1 << 10);
const VP8: CodecType = CodecType(1 << 11);
const HEVC: CodecType = CodecType(1 << 12);
const VP9: CodecType = CodecType(1 << 13);
const AV1: CodecType = CodecType(1 << 14);
const VVC: CodecType = CodecType(1 << 15);

/// Every type bit VA-API can produce, in ffCodecTypeToString print order.
const VA_TYPES: [CodecType; 11] = [
    H263, MJPEG, MPEG2, DIVX_XVID, H264, VC1, VP8, HEVC, VP9, AV1, VVC,
];

/// ffCodecTypeToString.
fn codec_type_name(type_: CodecType) -> &'static str {
    match type_ {
        H263 => "H.263",
        MJPEG => "MJPEG",
        MPEG2 => "MPEG-2",
        DIVX_XVID => "DivX / Xvid",
        H264 => "H.264",
        VC1 => "VC-1",
        VP8 => "VP8",
        HEVC => "HEVC / H.265",
        VP9 => "VP9",
        AV1 => "AV1",
        VVC => "VVC / H.266",
        _ => "Unknown",
    }
}

/// vaProfileToType by profile name (vainfo prints names, not ids): the
/// same families the numeric table maps.
fn profile_name_to_type(profile: &str) -> CodecType {
    if profile.starts_with("VAProfileVP9") {
        VP9
    } else if profile.starts_with("VAProfileHEVC") {
        HEVC
    } else if profile.starts_with("VAProfileAV1") {
        AV1
    } else if profile.starts_with("VAProfileVVC") {
        VVC
    } else if profile.starts_with("VAProfileH263") {
        H263
    } else if profile.starts_with("VAProfileJPEG") {
        MJPEG
    } else if profile.starts_with("VAProfileH264") {
        H264
    } else if profile.starts_with("VAProfileVC1") {
        VC1
    } else if profile.starts_with("VAProfileVP8") {
        VP8
    } else if profile.starts_with("VAProfileMPEG2") {
        MPEG2
    } else if profile.starts_with("VAProfileMPEG4") {
        DIVX_XVID
    } else {
        CodecType(0)
    }
}

/// vaGetEntrypointType by entrypoint name.
fn entrypoint_name_show_type(entrypoint: &str) -> u8 {
    match entrypoint {
        "VAEntrypointVLD" | "VAEntrypointIDCT" | "VAEntrypointMoComp" => 1,
        "VAEntrypointEncSlice" | "VAEntrypointEncSliceLP" | "VAEntrypointFEI" => 2,
        _ => 0,
    }
}

struct CodecResult {
    gpu: String,
    decoders: CodecType,
    encoders: CodecType,
    /// The detection backend that produced the entry.
    platform_api: &'static str,
}

/// Parse one vainfo run: driver string plus profile/entrypoint pairs.
fn parse_vainfo(text: &str) -> CodecResult {
    let mut result = CodecResult {
        gpu: String::new(),
        decoders: CodecType(0),
        encoders: CodecType(0),
        platform_api: "VA-API (DRM)",
    };
    let mut current_profile: Option<String> = None;
    fn apply(result: &mut CodecResult, profile: &Option<String>, entrypoint: &str) {
        let Some(profile) = profile else {
            return;
        };
        let type_ = profile_name_to_type(profile);
        if type_.0 == 0 {
            return;
        }
        match entrypoint_name_show_type(entrypoint) {
            1 => result.decoders.0 |= type_.0,
            2 => result.encoders.0 |= type_.0,
            _ => {},
        }
    }
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("vainfo: Driver version:") {
            result.gpu = rest.trim().to_string();
            continue;
        }
        if trimmed.starts_with("VAEntrypoint") {
            let entrypoint = trimmed.split_whitespace().next().unwrap_or("");
            apply(&mut result, &current_profile, entrypoint);
            continue;
        }
        if let Some((left, right)) = trimmed.split_once(':') {
            let left = left.trim();
            let entrypoint = right.trim();
            if left.starts_with("VAProfile") {
                current_profile = Some(left.to_string());
            }
            if entrypoint.starts_with("VAEntrypoint") {
                apply(&mut result, &current_profile, entrypoint);
            }
        }
    }
    result
}

/// detectCodecByVaDrm reduced to vainfo per render node.
fn detect() -> Result<Vec<CodecResult>, &'static str> {
    let Ok(entries) = std::fs::read_dir("/dev/dri") else {
        return Err("opendir(/dev/dri/) failed");
    };
    let mut nodes: Vec<std::path::PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .map(|entry| entry.path())
        .collect();
    nodes.sort();

    let mut results = Vec::new();
    let mut spawn_failed = false;
    for node in nodes {
        let output = std::process::Command::new("vainfo")
            .args(["--display", "drm", "--device"])
            .arg(&node)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        match output {
            Err(_) => spawn_failed = true,
            Ok(output) if output.status.success() => {
                let result = parse_vainfo(&String::from_utf8_lossy(&output.stdout));
                if result.decoders.0 != 0 || result.encoders.0 != 0 {
                    results.push(result);
                }
            },
            Ok(_) => {},
        }
    }
    if results.is_empty() {
        // Keep upstream's loader error string when vainfo itself is
        // absent, so the JSON error matches a library-less system.
        if spawn_failed {
            return Err("dlopen(libva.so) failed");
        }
        return Err("No DRM device could initialize VA-API");
    }
    Ok(results)
}

/// Module options: showType both, splitGPU off (ffInitCodecOptions).
#[derive(Default)]
pub(crate) struct CodecOptions {
    split_gpu: bool,
    show_encoder: bool,
    show_decoder: bool,
}

impl CodecOptions {
    fn from_instance(instance: &Instance) -> Self {
        let mut options = Self { show_encoder: true, show_decoder: true, ..Self::default() };
        let Some(entry) = instance.entry else {
            return options;
        };
        options.split_gpu = entry.get("splitGPU").and_then(crate::jsonc::Value::as_bool).unwrap_or(false);
        match entry.get("showType").and_then(crate::jsonc::Value::as_str) {
            Some("encoder") => {
                options.show_encoder = true;
                options.show_decoder = false;
            },
            Some("decoder") => {
                options.show_encoder = false;
                options.show_decoder = true;
            },
            Some("both") => {
                options.show_encoder = true;
                options.show_decoder = true;
            },
            _ => {},
        }
        options
    }
}

/// printCodecLine: "Codec (Direction - gpu)" when the device string is
/// non-empty, "Codec (Direction)" otherwise; empty lists print "None".
fn codec_row(instance: &Instance, index: u32, direction: &str, gpu: &str, types: CodecType) -> Row {
    let mut value = String::new();
    for type_ in VA_TYPES {
        if types.0 & type_.0 != 0 {
            if !value.is_empty() {
                value.push_str(", ");
            }
            value.push_str(codec_type_name(type_));
        }
    }
    if value.is_empty() {
        value.push_str("None");
    }
    let key = if gpu.is_empty() {
        format!("{} ({direction})", instance.display_name("codec"))
    } else {
        format!("{} ({direction} - {gpu})", instance.display_name("codec"))
    };
    Row::new(&key, value).with_key_args(vec![
        crate::modules::RowKeyArg::uint("index", index),
        crate::modules::RowKeyArg::text("gpu", gpu),
        crate::modules::RowKeyArg::text("direction", direction),
    ])
}

/// ffPrintCodec: with splitGPU, one Encoder/Decoder row per device; else
/// the devices merged with an empty gpu string.
pub fn run(instance: &Instance) -> Vec<Row> {
    let options = CodecOptions::from_instance(instance);
    let Ok(results) = detect() else {
        // The load/detection error rows are hidden by default.
        return Vec::new();
    };
    if results.is_empty() {
        // "No hardware video acceleration found" is hidden by default.
        return Vec::new();
    }

    let mut rows = Vec::new();
    if options.split_gpu {
        for (i, result) in results.iter().enumerate() {
            // Upstream numbers GPU results, not the two Encoder/Decoder
            // rows they expand into; both share the same {index}.
            let index = crate::modules::numbered_index(i, results.len());
            if options.show_encoder {
                rows.push(codec_row(instance, index, "Encoder", &result.gpu, result.encoders));
            }
            if options.show_decoder {
                rows.push(codec_row(instance, index, "Decoder", &result.gpu, result.decoders));
            }
        }
    } else {
        let mut merged = CodecResult {
            gpu: String::new(),
            decoders: CodecType(0),
            encoders: CodecType(0),
            platform_api: "",
        };
        for result in &results {
            merged.decoders.0 |= result.decoders.0;
            merged.encoders.0 |= result.encoders.0;
            merged.platform_api = result.platform_api;
        }
        if options.show_encoder {
            rows.push(codec_row(instance, 0, "Encoder", &merged.gpu, merged.encoders));
        }
        if options.show_decoder {
            rows.push(codec_row(instance, 0, "Decoder", &merged.gpu, merged.decoders));
        }
    }
    rows
}

/// ffGenerateCodecJsonResult.
pub fn json(_instance: &Instance) -> JsonOutcome {
    match detect() {
        Err(error) => JsonOutcome::Error(error.to_string()),
        Ok(results) => {
            let mut arr = Json::Array(Vec::new());
            for result in &results {
                let mut obj = Json::obj();
                obj.push("gpu", result.gpu.clone());

                let mut encoders = Json::Array(Vec::new());
                let mut decoders = Json::Array(Vec::new());
                for type_ in VA_TYPES {
                    if result.encoders.0 & type_.0 != 0 {
                        encoders.push_value(codec_type_name(type_));
                    }
                    if result.decoders.0 & type_.0 != 0 {
                        decoders.push_value(codec_type_name(type_));
                    }
                }
                obj.push("encoders", encoders);
                obj.push("decoders", decoders);
                obj.push("platformApi", result.platform_api);
                arr.push_value(obj);
            }
            JsonOutcome::Result(arr)
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn maps_profile_and_entrypoint_names() {
        assert_eq!(super::profile_name_to_type("VAProfileVP9Profile0").0, 1 << 13);
        assert_eq!(super::profile_name_to_type("VAProfileHEVCMain10").0, 1 << 12);
        assert_eq!(super::profile_name_to_type("VAProfileMPEG2Simple").0, 1 << 5);
        assert_eq!(super::profile_name_to_type("VAProfileH263Baseline").0, 1 << 2);
        assert_eq!(super::profile_name_to_type("VAProfileNone").0, 0);
        assert_eq!(super::entrypoint_name_show_type("VAEntrypointVLD"), 1);
        assert_eq!(super::entrypoint_name_show_type("VAEntrypointEncSlice"), 2);
        assert_eq!(super::entrypoint_name_show_type("VAEntrypointVideoProc"), 0);
    }

    #[test]
    fn parses_vainfo_listing() {
        let text = "vainfo: VA-API version: 1.22 (libva 2.22.0)
vainfo: Driver version: VA-API NVDEC driver [direct backend]
vainfo: Supported profile and entrypoints
      VAProfileH264High               :	VAEntrypointVLD
                                          VAEntrypointEncSlice
      VAProfileVP9Profile0            :	VAEntrypointVLD
";
        let result = super::parse_vainfo(text);
        assert_eq!(result.gpu, "VA-API NVDEC driver [direct backend]");
        assert_eq!(result.decoders.0, super::H264.0 | super::VP9.0);
        assert_eq!(result.encoders.0, super::H264.0);
    }

    #[test]
    fn joins_codec_names() {
        let names: Vec<&str> = super::VA_TYPES
            .iter()
            .filter(|t| super::AV1.0 & t.0 != 0 || super::H264.0 & t.0 != 0)
            .map(|t| super::codec_type_name(*t))
            .collect();
        assert_eq!(names, ["H.264", "AV1"]);
    }
}
