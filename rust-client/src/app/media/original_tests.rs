//! Independent synthetic decoding checks for explicit native original viewing.
use super::{original::decode_original, MediaFailure, MAX_ORIGINAL_ENCODED_BYTES};

fn png(width: u32, height: u32) -> (Vec<u8>, Vec<u8>) {
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|index| [(index % 251) as u8, 37, 191, 255])
        .collect();
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    (bytes, pixels)
}

#[test]
fn original_pixels_above_thumbnail_limit_are_preserved_without_upscale_or_resize() {
    for (width, height) in [(1537, 3), (3, 1537), (4096, 1), (1, 4096), (1, 1)] {
        let (bytes, pixels) = png(width, height);
        let image = decode_original(&bytes).unwrap();
        assert_eq!((image.width, image.height), (width, height));
        assert_eq!(image.rgba.as_slice(), pixels.as_slice());
        if width > 1024 || height > 1024 {
            let thumbnail = super::decode(&bytes).unwrap();
            assert!(thumbnail.width <= 1024 && thumbnail.height <= 1024);
            assert_ne!((thumbnail.width, thumbnail.height), (width, height));
        }
    }
}

#[test]
fn original_rejects_out_of_budget_sources_instead_of_showing_a_downsample() {
    for (width, height) in [(4097, 1), (1, 4097)] {
        let (bytes, _) = png(width, height);
        assert!(matches!(
            decode_original(&bytes),
            Err(MediaFailure::Resource)
        ));
        // The same image remains eligible for the intentionally reduced preview.
        assert!(super::decode(&bytes).is_ok());
    }
    assert!(matches!(
        decode_original(&vec![0; MAX_ORIGINAL_ENCODED_BYTES + 1]),
        Err(MediaFailure::Resource)
    ));
    assert!(matches!(
        decode_original(b"not an image"),
        Err(MediaFailure::Format)
    ));
}

#[test]
fn original_supported_static_formats_keep_source_dimensions_and_reject_truncation() {
    for bytes in [
        include_bytes!("../../../tests/fixtures/media/photo.png").as_slice(),
        include_bytes!("../../../tests/fixtures/media/photo.jpg").as_slice(),
        include_bytes!("../../../tests/fixtures/media/photo.webp").as_slice(),
        include_bytes!("../../../tests/fixtures/media/photo.jxl").as_slice(),
    ] {
        let image = decode_original(bytes).unwrap();
        assert_eq!((image.width, image.height), (96, 64));
        assert_eq!(image.rgba.len(), 96 * 64 * 4);
        for end in [0, 1, 2, 8] {
            assert!(decode_original(&bytes[..end]).is_err());
        }
    }
}
