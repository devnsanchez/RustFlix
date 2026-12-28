use image::{
    ExtendedColorType,
    codecs::ico::{IcoEncoder, IcoFrame},
    imageops::{FilterType, resize},
};
use std::{env, error::Error, fs::File, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/rustflix.png");
    let out = PathBuf::from(env::var("OUT_DIR")?).join("rustflix.ico");
    let mut logo = image::open("assets/rustflix.png")?.into_rgba32f();
    if logo.width() != logo.height() {
        return Err("assets/rustflix.png must be square".into());
    }

    // Resize premultiplied colors so transparent pixels do not tint the edges.
    for pixel in logo.pixels_mut() {
        let alpha = pixel[3];
        for channel in &mut pixel.0[..3] {
            *channel *= alpha;
        }
    }
    let mut frames = Vec::new();
    for size in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
        let mut frame = resize(&logo, size, size, FilterType::Lanczos3);
        for pixel in frame.pixels_mut() {
            let alpha = pixel[3];
            if alpha > 0. {
                for channel in &mut pixel.0[..3] {
                    *channel /= alpha;
                }
            }
        }
        let bytes = image::DynamicImage::ImageRgba32F(frame).into_rgba8();
        frames.push(IcoFrame::as_png(
            &bytes,
            size,
            size,
            ExtendedColorType::Rgba8,
        )?);
    }
    IcoEncoder::new(File::create(&out)?).encode_images(&frames)?;
    winresource::WindowsResource::new()
        .set_icon(&out.to_string_lossy())
        .set("FileDescription", "RustFlix — Client natif pour Plex")
        .set("ProductName", "RustFlix")
        .set("InternalName", "RustFlix")
        .set("OriginalFilename", "RustFlix.exe")
        .compile()?;
    Ok(())
}
