//! Bot and project identity colors and shapes.

pub const COLORS: [u32; 9] = [
    0x8b949c, 0x459cf7, 0xea603e, 0xf4bf25, 0x39c363, 0xe45a9f, 0xb168d4, 0x37beb4, 0xef8c39,
];
pub const BADGE_SHAPES: [&str; 8] = [
    "squircle", "circle", "rounded", "pill", "hex", "octagon", "ghost", "tv",
];
/// Perceived brightness, from 0 for black to 1 for white.
pub fn brightness(color: u32) -> f32 {
    let r = ((color >> 16) & 0xff) as f32;
    let g = ((color >> 8) & 0xff) as f32;
    let b = (color & 0xff) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
}

/// Derive a contrasting color for the Bot's eyes.
pub fn auto_contrast_color(bg: u32) -> u32 {
    if brightness(bg) > 0.36 {
        0x0d1117
    } else {
        0xf4f4f7
    }
}

/// Resolve the saved body shape.
pub fn normalize_badge_shape(shape: &str) -> &'static str {
    match shape {
        "squircle" => "squircle",
        "circle" => "circle",
        "rounded" => "rounded",
        "pill" => "pill",
        "hex" => "hex",
        "octagon" => "octagon",
        "ghost" => "ghost",
        "tv" => "tv",
        _ => "squircle",
    }
}

/// Stable folder color keyed by the project path.
pub fn project_color(project: &str) -> u32 {
    let hash = project.encode_utf16().fold(0u32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(unit.into())
    });
    COLORS[(hash as usize % (COLORS.len() - 1)) + 1]
}
