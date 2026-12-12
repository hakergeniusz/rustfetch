//! `brightness` module: monitor brightness, ported from brightness_linux.c.
//! Backlight devices under /sys/class/backlight. External displays over
//! DDC/CI (I2C ioctls in upstream) are not probed: there is no safe-Rust
//! ioctl API, so only kernel backlight devices are reported.

use crate::{
    instance::Instance,
    json::{Json, JsonOutcome},
    modules::Row,
    util,
};

/// Monitor name from a 128-byte EDID block (descriptor tag 0xFC, else
/// PNP vendor + model hex).
fn edid_name(edid: &[u8; 128]) -> String {
    let mut i = 0x36;
    while i < 0x7E {
        if edid[i] == 0 && edid[i + 3] == 0xFC {
            let mut j = 0;
            while j < 13 {
                if edid[i + 5 + j] == 0x0A {
                    return String::from_utf8_lossy(&edid[i + 5..i + 5 + j]).into_owned();
                }
                j += 1;
            }
        }
        i += 0x12;
    }

    // Vendor + model: three letters from the PNP id bits and the model hex.
    let vendor: [char; 3] = [
        ((((edid[8] >> 2) & 0x1F) as u16) + b'A' as u16 - 1) as u8 as char,
        ((((((edid[8] & 0x3) as u16) << 3) | (((edid[9] & 0xE0) as u16) >> 5)) + b'A' as u16 - 1)
            as u8) as char,
        ((((edid[9] & 0x1F) as u16) + b'A' as u16 - 1) as u8) as char,
    ];
    let model = edid[10] as u32 + ((edid[11] as u32) << 8);
    format!("{}{:04X}", vendor.iter().collect::<String>(), model)
}

struct Brightness {
    name: String,
    current: f64,
    max: f64,
    /// The backlight and DDC/CI backends both report a zero minimum.
    min: f64,
    builtin: bool,
}

fn detect_with_backlight(result: &mut Vec<Brightness>) {
    let Ok(entries) = std::fs::read_dir("/sys/class/backlight") else {
        return;
    };
    for entry in entries.flatten() {
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        if entry_name.starts_with('.') {
            continue;
        }
        let Some(current) =
            util::read_trimmed_in(&entry.path(), "brightness").and_then(|v| v.parse::<f64>().ok())
        else {
            continue;
        };
        let Some(max) = util::read_trimmed_in(&entry.path(), "max_brightness")
            .and_then(|v| v.parse::<f64>().ok())
        else {
            continue;
        };

        // Monitor name: the EDID behind the device, else the DRM connector
        // name (cardN-XYZ → XYZ), else the sysfs entry name.
        let mut name = entry_name.clone();
        if let Ok(device) = std::fs::canonicalize(entry.path().join("device")) {
            let named = std::fs::read(device.join("edid"))
                .ok()
                .filter(|data| data.len() >= 128)
                .map(|data| {
                    let mut edid = [0u8; 128];
                    edid.copy_from_slice(&data[..128]);
                    edid_name(&edid)
                });
            name = match named {
                Some(name) => name,
                None => {
                    let connector =
                        device.to_string_lossy().rsplit('/').next().unwrap_or("").to_string();
                    if connector.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                        entry_name.clone()
                    } else if connector.starts_with("card")
                        && connector.chars().nth(4).is_some_and(|c| c.is_ascii_digit())
                    {
                        connector
                            .split_once('-')
                            .map_or(connector.clone(), |(_, rest)| rest.to_string())
                    } else {
                        connector
                    }
                },
            };
        }
        result.push(Brightness {
            name,
            current,
            max,
            min: 0.0,
            builtin: true,
        });
    }
}

/// The bus numbers probed successfully last time, shared with fastfetch's
/// own cache file.
/// ffDetectBrightness: backlight entries only (see module docs).
fn detect() -> Vec<Brightness> {
    let mut result = Vec::new();
    detect_with_backlight(&mut result);
    result
}

pub fn run(instance: &Instance) -> Vec<Row> {
    let percent = super::percent_config(instance.entry, crate::format::PercentModuleConfig { green: 100, yellow: 100, type_flags: 0 });
    let ctx = super::print_ctx(instance);
    let df = &instance.display_format;
    let percent_type_flags = if percent.type_flags == 0 { df.percent_type } else { percent.type_flags };
    let result = detect();

    if result.is_empty() {
        // ffPrintError is gated behind --show-errors, off by default.
        return Vec::new();
    }

    result
        .iter()
        .enumerate()
        .map(|(i, display)| {
            // Brightness hardcodes green=100/yellow=100: the number is
            // green (red only past 100, impossible here).
            let pct = display.current / display.max * 100.0;
            let mut value = String::new();
            if percent_type_flags & crate::format::percent_type::BAR_BIT != 0 {
                crate::format::percent_append_bar(&mut value, pct, percent, &ctx, df);
            }
            if percent_type_flags & crate::format::percent_type::NUM_BIT != 0 {
                if !value.is_empty() {
                    value.push(' ');
                }
                let parentheses = !value.is_empty();
                crate::format::percent_append_num(&mut value, pct, percent, parentheses, &ctx, df);
            }
            value.push_str(if display.builtin { " [Built-in]" } else { " [External]" });
            Row::new(
                &format!("{} ({})", instance.display_name("brightness"), display.name),
                value,
            )
            .with_key_args(vec![
                crate::modules::RowKeyArg::uint("index", crate::modules::numbered_index(i, result.len())),
                crate::modules::RowKeyArg::text("name", display.name.clone()),
            ])
        })
        .collect()
}

/// ffGenerateBrightnessJsonResult.
pub fn json(_instance: &Instance) -> JsonOutcome {
    let result = detect();
    let mut arr = Json::Array(Vec::new());
    for display in &result {
        let mut obj = Json::obj();
        obj.push("name", display.name.clone());
        obj.push("max", display.max);
        obj.push("min", display.min);
        obj.push("current", display.current);
        obj.push("builtin", display.builtin);
        arr.push_value(obj);
    }
    JsonOutcome::Result(arr)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_edid_model_names() {
        let mut edid = [0u8; 128];
        edid[0x36] = 0;
        edid[0x39] = 0xFC;
        edid[0x3B] = b'X';
        edid[0x3C] = b'V';
        edid[0x3D] = b'2';
        edid[0x3E] = b'7';
        edid[0x3F] = b'1';
        edid[0x40] = b'U';
        edid[0x41] = 0x0A;
        assert_eq!(super::edid_name(&edid), "XV271U");

        let mut edid = [0u8; 128];
        edid[8] = 0x04;
        edid[9] = 0x43;
        assert_eq!(super::edid_name(&edid), "ABC0000");
    }
}
