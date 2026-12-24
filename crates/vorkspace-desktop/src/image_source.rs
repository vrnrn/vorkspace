//! Bounded image input and conversion to VorkUI’s straight-alpha BGRA sprites.
use image::{Frame, RgbaImage};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::PathBuf, sync::Arc};
use vorkui::RenderImage;

pub(crate) const MAX_ATTACHMENT_SOURCE_BYTES: usize = 64 * 1024 * 1024;

pub(crate) fn read_attachment_file(path: PathBuf) -> Result<Vec<u8>, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("Attachment is not a regular file.".into());
    }
    if metadata.len() > MAX_ATTACHMENT_SOURCE_BYTES as u64 {
        return Err("attachment image exceeds the encoded size limit".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_ATTACHMENT_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_ATTACHMENT_SOURCE_BYTES {
        return Err("attachment image exceeds the encoded size limit".into());
    }
    Ok(bytes)
}

pub(crate) fn swap_red_blue(pixels: &mut RgbaImage) {
    for pixel in pixels.as_flat_samples_mut().samples.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}

pub(crate) fn to_render_image(mut pixels: RgbaImage) -> Arc<RenderImage> {
    swap_red_blue(&mut pixels);
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}
