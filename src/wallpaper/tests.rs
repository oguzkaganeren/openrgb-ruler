use super::*;
use image::{Rgba, RgbaImage};

#[test]
fn parses_kde_plasma_appletsrc_primary_screen_and_percent_encoding() {
    let sample = r#"
[Containments][1]
plugin=org.kde.panel
lastScreen=0

[Containments][2]
lastScreen=-1
plugin=org.kde.plasma.folder
wallpaperplugin=org.kde.image

[Containments][2][Wallpaper][org.kde.image][General]
Image=file:///home/user/Old%20Monitor.jpg

[Containments][14]
lastScreen=0
plugin=org.kde.plasma.folder
wallpaperplugin=org.kde.image

[Containments][14][Wallpaper][org.kde.image][General]
Image=file:///home/user/My%20Wallpapers/G%C3%BCnbat%C4%B1m%C4%B1.png
"#;
    let detected = parse_kde_plasma_appletsrc(sample, true, |raw, _| {
        let stripped = raw.strip_prefix("file://").unwrap_or(raw);
        Some(PathBuf::from(percent_decode(stripped)))
    });
    assert_eq!(
        detected,
        Some(WallpaperSource::ImageFile(PathBuf::from(
            "/home/user/My Wallpapers/Günbatımı.png"
        )))
    );
}

#[test]
fn parses_kde_plasma_solid_color_wallpaper() {
    let sample = r#"
[Containments][3]
lastScreen=0
plugin=org.kde.plasma.desktop
wallpaperplugin=org.kde.color

[Containments][3][Wallpaper][org.kde.color][General]
Color=6,182,212
"#;
    let detected = parse_kde_plasma_appletsrc(sample, true, |_, _| None);
    assert_eq!(detected, Some(WallpaperSource::SolidColor(6, 182, 212)));
}

#[test]
fn parses_fehbg_quoted_paths() {
    let fehbg = "#!/bin/sh\nfeh --no-fehbg --bg-fill '/home/user/Pictures/night sky.png'\n";
    assert_eq!(
        parse_fehbg_paths(fehbg),
        vec!["/home/user/Pictures/night sky.png".to_string()]
    );
}

#[test]
fn extracts_dominant_vibrant_and_distinct_palette_colors() {
    // 60x60 image: 65% deep slate blue background, 20% vivid orange sun, 15% bright cyan glow
    let mut img = RgbaImage::new(60, 60);
    for y in 0..60 {
        for x in 0..60 {
            let px = if y < 39 {
                Rgba([28, 42, 74, 255]) // dark navy background (dominant)
            } else if y < 51 {
                Rgba([245, 115, 22, 255]) // vivid orange accent
            } else {
                Rgba([6, 200, 220, 255]) // vivid cyan accent
            };
            img.put_pixel(x, y, px);
        }
    }

    let (vibrant, dominant, palette) = extract_colors_from_image(&DynamicImage::ImageRgba8(img));
    let (vr, vg, vb) = parse_hex_rgb(&vibrant).expect("valid vibrant hex");
    let (dr, dg, db) = parse_hex_rgb(&dominant).expect("valid dominant hex");

    // Dominant should be bluish (B > R and B > G)
    assert!(db > dr && db > dg, "expected dominant blue, got #{dominant}");
    // Vibrant should be vivid orange or cyan (high saturation, noticeably different from dark navy)
    let (_, vs, vv) = rgb_to_hsv(vr as f32, vg as f32, vb as f32);
    assert!(vs > 0.70 && vv > 0.70, "expected saturated vibrant color, got #{vibrant}");
    // Palette should contain all 3 distinct hues
    assert!(
        palette.len() >= 3,
        "expected at least 3 distinct palette colors, got {palette:?}"
    );
}

#[test]
fn extracts_monochrome_and_solid_images_without_panicking() {
    let solid = RgbaImage::from_pixel(16, 16, Rgba([180, 180, 180, 255]));
    let (vibrant, dominant, palette) =
        extract_colors_from_image(&DynamicImage::ImageRgba8(solid));
    assert_eq!(vibrant, "B4B4B4");
    assert_eq!(dominant, "B4B4B4");
    assert_eq!(palette, vec!["B4B4B4".to_string()]);

    let black = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 0, 255]));
    let (v2, d2, p2) = extract_colors_from_image(&DynamicImage::ImageRgba8(black));
    assert_eq!(v2, "000000");
    assert_eq!(d2, "000000");
    assert_eq!(p2, vec!["000000".to_string()]);
}

#[test]
fn resolves_kde_wallpaper_package_directory() {
    let tmp = std::env::temp_dir().join(format!(
        "openrgb_ruler_wp_test_{}",
        std::process::id()
    ));
    let images_dir = tmp.join("contents/images");
    let dark_dir = tmp.join("contents/images_dark");
    fs::create_dir_all(&images_dir).unwrap();
    fs::create_dir_all(&dark_dir).unwrap();
    fs::write(images_dir.join("1920x1080.png"), b"small").unwrap();
    fs::write(images_dir.join("3840x2160.png"), b"large").unwrap();
    fs::write(dark_dir.join("2560x1440.png"), b"dark").unwrap();

    let dark_pick = resolve_wallpaper_path(tmp.to_str().unwrap(), true);
    assert_eq!(dark_pick, Some(dark_dir.join("2560x1440.png")));

    let light_pick = resolve_wallpaper_path(tmp.to_str().unwrap(), false);
    assert_eq!(light_pick, Some(images_dir.join("3840x2160.png")));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn parses_waywallen_status_and_wallpaper_detail_json() {
    let status_json = r#"{
        "state": "healthy",
        "stopped": false,
        "playback": {
            "displays": [
                {"display_id": "3", "current_id": "9392", "playlist_id": "1"}
            ]
        }
    }"#;
    assert_eq!(
        parse_waywallen_status_active_id(status_json),
        Some("9392".to_string())
    );

    let stopped_json = r#"{"state":"healthy","stopped":true,"playback":{"displays":[{"current_id":"9392"}]}}"#;
    assert_eq!(parse_waywallen_status_active_id(stopped_json), None);

    let detail_json = r#"{
        "wallpaper": {
            "id": "9392",
            "name": "Galaxy Home 4K #3",
            "type": "video",
            "preview": "/tmp/preview.jpg",
            "resource": "/tmp/galaxy.mp4",
            "schema_json": "{\"waywallen.scheme_color\":{\"type\":\"color\",\"value\":\"0.11765 0.21176 0.34118\"}}"
        }
    }"#;
    let parsed = parse_waywallen_wallpaper_detail(detail_json).expect("parse detail");
    assert_eq!(
        parsed,
        WallpaperSource::Waywallen {
            id: "9392".into(),
            name: "Galaxy Home 4K #3".into(),
            kind: "video".into(),
            preview: Some(PathBuf::from("/tmp/preview.jpg")),
            resource: Some(PathBuf::from("/tmp/galaxy.mp4")),
            scheme_color: Some((30, 54, 87)),
        }
    );
}

#[test]
fn strip_quotes_handles_single_quote_and_empty() {
    assert_eq!(strip_quotes(""), "");
    assert_eq!(strip_quotes("'"), "'");
    assert_eq!(strip_quotes("\""), "\"");
    assert_eq!(strip_quotes("''"), "");
    assert_eq!(strip_quotes("\"hello\""), "hello");
    assert_eq!(strip_quotes(" 'world' "), "world");
}

#[test]
#[ignore]
fn live_wallpaper_palette_detection() {
    let t0 = std::time::Instant::now();
    let palette = current_wallpaper_palette_fresh().expect("detect live wallpaper");
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "Detected in {ms:.1}ms: {} (fp={}) -> vibrant=#{}, dominant=#{}, palette={:?}",
        palette.source_label,
        palette.fingerprint,
        palette.vibrant,
        palette.dominant,
        palette.colors
    );
    assert!(!palette.colors.is_empty());
}
