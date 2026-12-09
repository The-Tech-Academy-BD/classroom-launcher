#[cfg(target_os = "macos")]
pub fn png(id: &str) -> Option<&'static [u8]> {
    match id {
        "arduino" => Some(include_bytes!("../assets/apps/arduino.png")),
        "blender" => Some(include_bytes!("../assets/apps/blender.png")),
        "godot" => Some(include_bytes!("../assets/apps/godot.png")),
        "opencode" => Some(include_bytes!("../assets/apps/opencode.png")),
        "processing" => Some(include_bytes!("../assets/apps/processing.png")),
        "vscode" => Some(include_bytes!("../assets/apps/vscode.png")),
        _ => None,
    }
}

#[cfg(windows)]
pub fn bmp(id: &str) -> Option<&'static [u8]> {
    match id {
        "arduino" => Some(include_bytes!("../assets/apps/arduino.bmp")),
        "blender" => Some(include_bytes!("../assets/apps/blender.bmp")),
        "godot" => Some(include_bytes!("../assets/apps/godot.bmp")),
        "opencode" => Some(include_bytes!("../assets/apps/opencode.bmp")),
        "processing" => Some(include_bytes!("../assets/apps/processing.bmp")),
        "vscode" => Some(include_bytes!("../assets/apps/vscode.bmp")),
        _ => None,
    }
}
