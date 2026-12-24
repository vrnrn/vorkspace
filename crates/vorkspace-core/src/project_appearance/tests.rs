use super::*;

#[test]
fn dither_uses_two_pixel_bayer_cells_and_preserves_alpha() {
    let source = RgbaImage::from_pixel(9, 9, image::Rgba([130, 180, 210, 127]));
    let result = background_texture(source.clone(), Effect::Dither);
    let bayer = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    for (x, y, pixel) in result.enumerate_pixels() {
        let expected = if bayer[(y / 2 % 4) as usize][(x / 2 % 4) as usize] <= 12 {
            [158, 219, 255, 127]
        } else {
            [10, 14, 17, 127]
        };
        assert_eq!(pixel.0, expected, "Dither sample at {x},{y}");
    }
    assert_eq!(background_texture(source.clone(), Effect::None), source);
    assert_eq!(
        background_texture(source.clone(), Effect::GradientBlur),
        source
    );
}
#[test]
fn empty_only_artwork_is_hidden_after_the_first_prompt() {
    let background = Background {
        scope: Scope::Empty,
        ..Default::default()
    };
    assert_eq!(background.opacity(true), 0.24);
    assert_eq!(background.opacity(false), 0.);
}
#[test]
fn importing_owns_the_image_and_rejects_invalid_files() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("original.png");
    RgbaImage::from_pixel(12, 8, image::Rgba([100, 180, 90, 255]))
        .save(&source)
        .unwrap();
    let imported = import_image(&source, &directory.path().join("assets"), "/project").unwrap();
    std::fs::remove_file(source).unwrap();
    assert_eq!(
        read_image(Path::new(&imported)).unwrap().dimensions(),
        (12, 8)
    );
    let rotated = directory.path().join("rotated.png");
    RgbaImage::from_pixel(8, 12, image::Rgba([100, 180, 90, 255]))
        .save(&rotated)
        .unwrap();
    let other = import_image(&rotated, &directory.path().join("assets"), "/project").unwrap();
    assert_ne!(
        imported, other,
        "equal pixel bytes with a different shape need separate assets"
    );
    assert_eq!(read_image(Path::new(&other)).unwrap().dimensions(), (8, 12));
    let bad = directory.path().join("bad.png");
    std::fs::write(&bad, b"not an image").unwrap();
    assert!(import_image(&bad, &directory.path().join("assets"), "/project").is_err());
}
