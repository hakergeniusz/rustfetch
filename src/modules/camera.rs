//! `camera` module: video capture devices, ported from camera_linux.c.
//! Devices are enumerated from /sys/class/video4linux (name per node);
//! upstream additionally filters by V4L2 capture capability and reads
//! the current format over ioctls, which have no safe-Rust API, so
//! resolution/colorspace stay unset and metadata-only nodes may appear
//! on some systems.

use crate::{
    instance::Instance,
    json::{Json, JsonOutcome},
    modules::Row,
    util,
};

pub struct CameraDevice {
    pub name: String,
    pub id: String,
    pub colorspace: String,
    pub width: u32,
    pub height: u32,
}

fn detect() -> Vec<CameraDevice> {
    let Ok(entries) = std::fs::read_dir("/sys/class/video4linux") else {
        return Vec::new();
    };
    let mut nodes: Vec<(u32, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(index) = name.strip_prefix("video").and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        nodes.push((index, entry.path()));
    }
    nodes.sort_by_key(|(index, _)| *index);
    let mut result = Vec::new();
    for (_, dir) in nodes {
        let Some(name) = util::read_trimmed_in(&dir, "name") else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        result.push(CameraDevice {
            name,
            id: String::new(),
            colorspace: String::new(),
            width: 0,
            height: 0,
        });
    }
    result
}

pub fn run(instance: &Instance) -> Vec<Row> {
    let cameras = detect();
    if cameras.is_empty() {
        // "No camera found" is an error row, hidden by default.
        return Vec::new();
    }

    cameras
        .iter()
        .enumerate()
        .map(|(index, dev)| {
            let name = &dev.name;
            let colorspace = &dev.colorspace;
            let (width, height) = (dev.width, dev.height);
            let index = if cameras.len() == 1 { 0 } else { index + 1 };
            let key = if index == 0 {
                "Camera".to_string()
            } else {
                format!("{} {index}", instance.display_name("camera"))
            };
            let mut value = name.clone();
            if !colorspace.is_empty() {
                value.push_str(&format!(" - {colorspace}"));
            }
            if width > 0 && height > 0 {
                value.push_str(&format!(" ({width}x{height} px)"));
            }
            Row::new(&key, value).with_index(index as u32)
        })
        .collect()
}

/// ffGenerateCameraJsonResult: vendor is never filled on Linux detection.
pub fn json(_instance: &Instance) -> JsonOutcome {
    let cameras = detect();
    let mut arr = Json::Array(Vec::new());
    for dev in &cameras {
        let mut obj = Json::obj();
        obj.push("name", dev.name.clone());
        obj.push("vendor", "");
        obj.push("colorSpace", dev.colorspace.clone());
        obj.push("id", dev.id.clone());
        obj.push("width", dev.width as u64);
        obj.push("height", dev.height as u64);
        arr.push_value(obj);
    }
    JsonOutcome::Result(arr)
}
