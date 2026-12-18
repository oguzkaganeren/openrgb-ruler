use super::*;

#[test]
fn resolve_device_and_zone_by_name_when_indices_shift() {
    let ctrls = vec![
        (0, "Corsair RAM".to_string()),
        (1, "MSI Motherboard".to_string()),
        (2, "Corsair RAM".to_string()),
    ];
    // Preferred ID matches name -> stays at 2 (distinguishes duplicate models)
    assert_eq!(resolve_device_index(&ctrls, 2, Some("Corsair RAM")), Some(2));
    // Preferred ID shifted from 0 to 1 -> resolves by name to 1
    assert_eq!(
        resolve_device_index(&ctrls, 0, Some("msi motherboard")),
        Some(1)
    );
    // Unknown name -> falls back to preferred ID if in range
    assert_eq!(resolve_device_index(&ctrls, 1, Some("Removed Device")), Some(1));

    let ctrl = SdkController {
        name: "MSI".into(),
        active_mode: 0,
        modes: vec![],
        zones: vec![
            SdkZone {
                name: "JRGB1".into(),
                leds_min: 1,
                leds_max: 1,
                leds_count: 1,
            },
            SdkZone {
                name: "JARGB_V2_1".into(),
                leds_min: 0,
                leds_max: 240,
                leds_count: 12,
            },
        ],
        num_leds: 13,
        led_colors: vec![],
    };
    assert_eq!(resolve_zone_index(&ctrl, 0, Some("JARGB_V2_1")), 1);
    assert_eq!(resolve_zone_index(&ctrl, 1, Some("Missing")), 1);

    let payload = encode_update_leds_slice_payload(&[[1, 2, 3, 0], [4, 5, 6, 0]]);
    assert_eq!(payload.len(), 4 + 2 + 8);
}

fn make_mode(name: &str, flags: u32, color_mode: u32) -> SdkMode {
    SdkMode {
        name: name.to_string(),
        value: 0,
        flags,
        speed_min: 0,
        speed_max: 0,
        brightness_min: 0,
        brightness_max: 100,
        colors_min: 0,
        colors_max: 0,
        speed: 0,
        brightness: 100,
        direction: 0,
        color_mode,
        colors: Vec::new(),
    }
}

#[test]
fn action_to_args_scales_brightness_safely() {
    let args = action_to_args(&RgbAction::SetColor {
        hex: "FF8040".into(),
        percent: 50,
        transition_ms: 0,
    });
    assert_eq!(args, vec!["-m", "Static", "-c", "7F4020"]);

    let args_turnoff = action_to_args(&RgbAction::TurnOff);
    assert_eq!(args_turnoff, vec!["-m", "Off"]);

    let args_profile = action_to_args(&RgbAction::LoadProfile {
        name: "Gaming".into(),
    });
    assert_eq!(args_profile, vec!["-p", "Gaming"]);

    let args_mode = action_to_args(&RgbAction::SetMode {
        mode_name: "Breathing".into(),
        hex: Some("FF0000".into()),
        percent: 100,
        speed: Some(50),
    });
    assert_eq!(args_mode, vec!["-m", "Breathing", "-c", "FF0000"]);

    let args_short = action_to_args(&RgbAction::SetColor {
        hex: "abc".into(),
        percent: 50,
        transition_ms: 0,
    });
    assert_eq!(args_short, vec!["-m", "Static", "-c", "ABC"]);
}

#[test]
fn parses_openrgb_device_and_profile_output() {
    let dev_out = "\
Attempting to connect to local OpenRGB server.
0: Corsair Vengeance RGB DDR5
  Zones: 'DRAM'
1: Palit GeForce RTX 5070 Ti GamingPro-S
  Type: GPU
2: MSI PRO Z790-A MAX WIFI (MS-7E07)
  Zones: 'JRGB1', 'JARGB_V2_1', 'JARGB_V2_2', 'Onboard LEDs'
";
    let devices = parse_devices_output(dev_out);
    assert_eq!(devices.len(), 3);
    assert_eq!(devices[0].id, 0);
    assert_eq!(devices[0].name, "Corsair Vengeance RGB DDR5");
    assert_eq!(devices[0].zones.len(), 1);
    assert_eq!(devices[0].zones[0].name, "DRAM");
    assert_eq!(devices[2].id, 2);
    assert_eq!(devices[2].zones.len(), 4);
    assert_eq!(devices[2].zones[1].name, "JARGB_V2_1");
    assert_eq!(devices[2].zones[3].id, 3);

    let prof_out = "Gaming\n\nNightMode\n  Work  \n";
    let profiles = parse_profiles_output(prof_out);
    assert_eq!(profiles, vec!["Gaming", "NightMode", "Work"]);
}

#[test]
fn selects_modes_across_real_controller_types() {
    // Corsair RAM: Direct + Custom (no Static, no Off)
    let corsair = SdkController {
        name: "Corsair Vengeance RGB DDR5".into(),
        active_mode: 0,
        modes: vec![
            make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
            make_mode("Custom", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
        ],
        zones: Vec::new(),
        num_leds: 10,
        led_colors: Vec::new(),
    };
    assert_eq!(select_mode_for_color(&corsair), Some(0));
    assert_eq!(select_mode_for_off(&corsair), Some(SelectedMode::Color(0)));

    // Palit GPU: Off + Direct (no Static)
    let palit = SdkController {
        name: "Palit RTX 5070 Ti".into(),
        active_mode: 0,
        modes: vec![
            make_mode("Off", 0, 0),
            make_mode(
                "Direct",
                MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_BRIGHTNESS,
                MODE_COLORS_PER_LED,
            ),
        ],
        zones: Vec::new(),
        num_leds: 1,
        led_colors: Vec::new(),
    };
    assert_eq!(select_mode_for_color(&palit), Some(1));
    assert_eq!(
        select_mode_for_off(&palit),
        Some(SelectedMode::NativeOff(0))
    );

    // MSI Motherboard: Direct + Static (no Off)
    let msi = SdkController {
        name: "MSI PRO Z790-A".into(),
        active_mode: 1,
        modes: vec![
            make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
            make_mode(
                "Static",
                MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_BRIGHTNESS,
                MODE_COLORS_PER_LED,
            ),
        ],
        zones: Vec::new(),
        num_leds: 1,
        led_colors: Vec::new(),
    };
    assert_eq!(select_mode_for_color(&msi), Some(1));
    assert_eq!(select_mode_for_off(&msi), Some(SelectedMode::Color(1)));

    // Controller where Static is mode-specific only, Direct is per-LED:
    // per-LED zone selection must prefer Direct over mode-specific Static.
    let split_modes = SdkController {
        name: "Mixed Controller".into(),
        active_mode: 0,
        modes: vec![
            make_mode(
                "Static",
                MODE_FLAG_HAS_MODE_SPECIFIC_COLOR,
                MODE_COLORS_MODE_SPECIFIC,
            ),
            make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
        ],
        zones: Vec::new(),
        num_leds: 6,
        led_colors: Vec::new(),
    };
    assert_eq!(select_mode_for_color(&split_modes), Some(0));
    assert_eq!(select_mode_for_per_led_color(&split_modes), Some(1));
}

#[test]
fn encodes_update_leds_zone_leds_and_mode_payloads_with_exact_lengths() {
    let leds = encode_update_leds_payload(3, [0xEF, 0x44, 0x44, 0x00]);
    assert_eq!(leds.len(), 4 + 2 + 12);
    assert_eq!(u32::from_le_bytes(leds[0..4].try_into().unwrap()), 18);
    assert_eq!(u16::from_le_bytes(leds[4..6].try_into().unwrap()), 3);
    assert_eq!(&leds[6..10], &[0xEF, 0x44, 0x44, 0x00]);

    let zleds = encode_update_zone_leds_payload(2, 4, [0x06, 0xB6, 0xD4, 0x00]);
    assert_eq!(zleds.len(), 4 + 4 + 2 + 16);
    assert_eq!(u32::from_le_bytes(zleds[0..4].try_into().unwrap()), 26);
    assert_eq!(u32::from_le_bytes(zleds[4..8].try_into().unwrap()), 2);
    assert_eq!(u16::from_le_bytes(zleds[8..10].try_into().unwrap()), 4);
    assert_eq!(&zleds[10..14], &[0x06, 0xB6, 0xD4, 0x00]);
    assert_eq!(&zleds[22..26], &[0x06, 0xB6, 0xD4, 0x00]);

    let mode = make_mode("Static", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED);
    let mode_payload = encode_update_mode_payload(1, &mode, 4);
    let declared = u32::from_le_bytes(mode_payload[0..4].try_into().unwrap()) as usize;
    assert_eq!(declared, mode_payload.len());
    assert_eq!(i32::from_le_bytes(mode_payload[4..8].try_into().unwrap()), 1);
}

#[test]
fn parses_profile_list_binary_packet() {
    let mut pkt = Vec::new();
    pkt.extend_from_slice(&0u32.to_le_bytes());
    pkt.extend_from_slice(&2u16.to_le_bytes());
    for name in ["Gaming", "Night"] {
        let len = (name.len() + 1) as u16;
        pkt.extend_from_slice(&len.to_le_bytes());
        pkt.extend_from_slice(name.as_bytes());
        pkt.push(0);
    }
    let len = pkt.len() as u32;
    pkt[0..4].copy_from_slice(&len.to_le_bytes());

    let parsed = parse_profile_list_packet(&pkt).expect("parse profiles");
    assert_eq!(parsed, vec!["Gaming", "Night"]);
}

fn encode_test_string(out: &mut Vec<u8>, s: &str) {
    let len = (s.len() + 1) as u16;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    out.push(0);
}

fn encode_test_controller_v4(
    name: &str,
    active_mode: i32,
    modes: &[SdkMode],
    num_leds: u16,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u32.to_le_bytes()); // data_size
    out.extend_from_slice(&0i32.to_le_bytes()); // device_type
    encode_test_string(&mut out, name);
    encode_test_string(&mut out, "Vendor");
    encode_test_string(&mut out, "Desc");
    encode_test_string(&mut out, "1.0");
    encode_test_string(&mut out, "SN");
    encode_test_string(&mut out, "I2C");
    out.extend_from_slice(&(modes.len() as u16).to_le_bytes());
    out.extend_from_slice(&active_mode.to_le_bytes());
    for m in modes {
        encode_test_string(&mut out, &m.name);
        out.extend_from_slice(&m.value.to_le_bytes());
        out.extend_from_slice(&m.flags.to_le_bytes());
        out.extend_from_slice(&m.speed_min.to_le_bytes());
        out.extend_from_slice(&m.speed_max.to_le_bytes());
        out.extend_from_slice(&m.brightness_min.to_le_bytes());
        out.extend_from_slice(&m.brightness_max.to_le_bytes());
        out.extend_from_slice(&m.colors_min.to_le_bytes());
        out.extend_from_slice(&m.colors_max.to_le_bytes());
        out.extend_from_slice(&m.speed.to_le_bytes());
        out.extend_from_slice(&m.brightness.to_le_bytes());
        out.extend_from_slice(&m.direction.to_le_bytes());
        out.extend_from_slice(&m.color_mode.to_le_bytes());
        out.extend_from_slice(&(m.colors.len() as u16).to_le_bytes());
        for c in &m.colors {
            out.extend_from_slice(c);
        }
    }
    // 1 zone with 1 v4 segment
    out.extend_from_slice(&1u16.to_le_bytes());
    encode_test_string(&mut out, "Main");
    out.extend_from_slice(&0i32.to_le_bytes()); // zone_type
    out.extend_from_slice(&(num_leds as u32).to_le_bytes());
    out.extend_from_slice(&(num_leds as u32).to_le_bytes());
    out.extend_from_slice(&(num_leds as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // matrix_len
    out.extend_from_slice(&1u16.to_le_bytes()); // num_segments (v4)
    encode_test_string(&mut out, "Seg0");
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(num_leds as u32).to_le_bytes());
    // num_leds
    out.extend_from_slice(&num_leds.to_le_bytes());
    let len = out.len() as u32;
    out[0..4].copy_from_slice(&len.to_le_bytes());
    out
}

#[test]
fn sdk_client_roundtrip_and_unsolicited_update_handling() {
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().unwrap().port();

    let server_thread = thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut received_packets: Vec<(u32, u32, Vec<u8>)> = Vec::new();

        let read_one = |s: &mut TcpStream| -> io::Result<(u32, u32, Vec<u8>)> {
            let mut hdr = [0u8; HEADER_LEN];
            s.read_exact(&mut hdr)?;
            assert_eq!(&hdr[0..4], HEADER_MAGIC);
            let dev = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
            let pid = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
            let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            if len > 0 {
                s.read_exact(&mut body)?;
            }
            Ok((dev, pid, body))
        };

        let send_one = |s: &mut TcpStream, dev: u32, pid: u32, body: &[u8]| {
            let mut hdr = [0u8; HEADER_LEN];
            hdr[0..4].copy_from_slice(HEADER_MAGIC);
            hdr[4..8].copy_from_slice(&dev.to_le_bytes());
            hdr[8..12].copy_from_slice(&pid.to_le_bytes());
            hdr[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
            s.write_all(&hdr).unwrap();
            s.write_all(body).unwrap();
        };

        let ctrl0 = encode_test_controller_v4(
            "Mock RAM",
            0,
            &[make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED)],
            4,
        );
        let ctrl1 = encode_test_controller_v4(
            "Mock GPU",
            0,
            &[
                make_mode("Off", 0, 0),
                make_mode(
                    "Direct",
                    MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_BRIGHTNESS,
                    MODE_COLORS_PER_LED,
                ),
            ],
            1,
        );

        while let Ok((dev, pid, body)) = read_one(&mut sock) {
            received_packets.push((dev, pid, body));
            match pid {
                PKT_REQUEST_PROTOCOL_VERSION => {
                    send_one(&mut sock, 0, PKT_REQUEST_PROTOCOL_VERSION, &6u32.to_le_bytes());
                }
                PKT_REQUEST_CONTROLLER_COUNT => {
                    // Inject an unsolicited DEVICE_LIST_UPDATED before replying!
                    send_one(&mut sock, 0, PKT_DEVICE_LIST_UPDATED, &[]);
                    send_one(&mut sock, 0, PKT_REQUEST_CONTROLLER_COUNT, &2u32.to_le_bytes());
                }
                PKT_REQUEST_CONTROLLER_DATA => {
                    let resp = if dev == 0 { &ctrl0 } else { &ctrl1 };
                    send_one(&mut sock, dev, PKT_REQUEST_CONTROLLER_DATA, resp);
                }
                _ => {}
            }
        }
        received_packets
    });

    let mut client =
        SdkClient::connect("127.0.0.1", port, Duration::from_secs(1)).expect("connect");
    assert_eq!(client.protocol_version, 4);
    assert_eq!(client.request_controller_count().unwrap(), 2);

    // TurnOff device 0 (Direct-only, already in Direct) -> skips UPDATE_MODE, sends UPDATE_LEDS black
    let c0 = client.request_controller_data(0).unwrap();
    assert_eq!(c0.name, "Mock RAM");
    assert_eq!(c0.num_leds, 4);
    apply_turn_off(&mut client, 0, &c0, false).unwrap();

    // SetColor device 1 (currently Off -> must switch to Direct mode 1 then UPDATE_LEDS)
    let c1 = client.request_controller_data(1).unwrap();
    assert_eq!(c1.name, "Mock GPU");
    apply_set_color(&mut client, 1, &c1, 0xEF, 0x44, 0x44, false).unwrap();
    client.flush().unwrap();
    drop(client);

    let packets = server_thread.join().unwrap();
    let ops: Vec<(u32, u32)> = packets.iter().map(|(d, p, _)| (*d, *p)).collect();
    // Device 0 TurnOff should NOT emit UPDATE_MODE (already Direct), only UPDATE_LEDS
    assert!(!ops.contains(&(0, PKT_UPDATE_MODE)));
    assert!(ops.contains(&(0, PKT_UPDATE_LEDS)));
    // Device 1 SetColor should emit UPDATE_MODE (Off -> Direct) AND UPDATE_LEDS
    let idx_mode = ops.iter().position(|x| *x == (1, PKT_UPDATE_MODE)).unwrap();
    let idx_leds = ops.iter().position(|x| *x == (1, PKT_UPDATE_LEDS)).unwrap();
    assert!(idx_mode < idx_leds);
}

fn encode_test_multizone_controller_v4(
    name: &str,
    active_mode: i32,
    modes: &[SdkMode],
    zones: &[(&str, u32, [u8; 4])],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u32.to_le_bytes()); // data_size
    out.extend_from_slice(&0i32.to_le_bytes()); // device_type
    encode_test_string(&mut out, name);
    encode_test_string(&mut out, "MSI");
    encode_test_string(&mut out, "Motherboard");
    encode_test_string(&mut out, "1.0");
    encode_test_string(&mut out, "SN");
    encode_test_string(&mut out, "HID");
    out.extend_from_slice(&(modes.len() as u16).to_le_bytes());
    out.extend_from_slice(&active_mode.to_le_bytes());
    for m in modes {
        encode_test_string(&mut out, &m.name);
        out.extend_from_slice(&m.value.to_le_bytes());
        out.extend_from_slice(&m.flags.to_le_bytes());
        out.extend_from_slice(&m.speed_min.to_le_bytes());
        out.extend_from_slice(&m.speed_max.to_le_bytes());
        out.extend_from_slice(&m.brightness_min.to_le_bytes());
        out.extend_from_slice(&m.brightness_max.to_le_bytes());
        out.extend_from_slice(&m.colors_min.to_le_bytes());
        out.extend_from_slice(&m.colors_max.to_le_bytes());
        out.extend_from_slice(&m.speed.to_le_bytes());
        out.extend_from_slice(&m.brightness.to_le_bytes());
        out.extend_from_slice(&m.direction.to_le_bytes());
        out.extend_from_slice(&m.color_mode.to_le_bytes());
        out.extend_from_slice(&(m.colors.len() as u16).to_le_bytes());
        for c in &m.colors {
            out.extend_from_slice(c);
        }
    }
    out.extend_from_slice(&(zones.len() as u16).to_le_bytes());
    let mut total_leds = 0u32;
    for &(z_name, count, _) in zones {
        encode_test_string(&mut out, z_name);
        out.extend_from_slice(&1i32.to_le_bytes()); // linear
        out.extend_from_slice(&0u32.to_le_bytes()); // leds_min
        out.extend_from_slice(&240u32.to_le_bytes()); // leds_max
        out.extend_from_slice(&count.to_le_bytes()); // leds_count
        out.extend_from_slice(&0u16.to_le_bytes()); // matrix_len
        out.extend_from_slice(&0u16.to_le_bytes()); // num_segments (v4)
        total_leds += count;
    }
    out.extend_from_slice(&(total_leds as u16).to_le_bytes());
    for i in 0..total_leds {
        encode_test_string(&mut out, &format!("LED {i}"));
        out.extend_from_slice(&i.to_le_bytes());
    }
    out.extend_from_slice(&(total_leds as u16).to_le_bytes());
    for &(_, count, color) in zones {
        for _ in 0..count {
            out.extend_from_slice(&color);
        }
    }
    let len = out.len() as u32;
    out[0..4].copy_from_slice(&len.to_le_bytes());
    out
}

#[test]
fn parses_multizone_controller_and_updates_individual_zones() {
    use std::net::TcpListener;

    let mobo_bytes = encode_test_multizone_controller_v4(
        "MSI PRO Z790-A MAX WIFI (MS-7E07)",
        0,
        &[
            make_mode("Off", 0, 0),
            make_mode(
                "Static",
                MODE_FLAG_HAS_PER_LED_COLOR | MODE_FLAG_HAS_BRIGHTNESS,
                MODE_COLORS_PER_LED,
            ),
        ],
        &[
            ("JRGB1", 1, [0xEF, 0x44, 0x44, 0x00]),
            ("JARGB_V2_1", 8, [0x06, 0xB6, 0xD4, 0x00]),
            ("JARGB_V2_2", 0, [0x00, 0x00, 0x00, 0x00]),
            ("JARGB_V2_3", 4, [0x8B, 0x5C, 0xF6, 0x00]),
        ],
    );

    let parsed = parse_controller_data(&mobo_bytes, 4).expect("parse mobo");
    assert_eq!(parsed.zones.len(), 4);
    assert_eq!(parsed.num_leds, 13);
    let dev = parsed.clone().into_rgb_device(3);
    assert_eq!(dev.zones[0].name, "JRGB1");
    assert_eq!(dev.zones[0].current_hex.as_deref(), Some("EF4444"));
    assert_eq!(dev.zones[1].name, "JARGB_V2_1");
    assert_eq!(dev.zones[1].leds_count, 8);
    assert_eq!(dev.zones[1].current_hex.as_deref(), Some("06B6D4"));
    assert_eq!(dev.zones[2].leds_count, 0);
    assert_eq!(dev.zones[2].current_hex, None);
    assert_eq!(dev.zones[3].current_hex.as_deref(), Some("8B5CF6"));

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().unwrap().port();
    let mobo_for_server = mobo_bytes.clone();

    let server_thread = thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut received_packets: Vec<(u32, u32, Vec<u8>)> = Vec::new();

        let read_one = |s: &mut TcpStream| -> io::Result<(u32, u32, Vec<u8>)> {
            let mut hdr = [0u8; HEADER_LEN];
            s.read_exact(&mut hdr)?;
            let dev = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
            let pid = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
            let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            if len > 0 {
                s.read_exact(&mut body)?;
            }
            Ok((dev, pid, body))
        };

        let send_one = |s: &mut TcpStream, dev: u32, pid: u32, body: &[u8]| {
            let mut hdr = [0u8; HEADER_LEN];
            hdr[0..4].copy_from_slice(HEADER_MAGIC);
            hdr[4..8].copy_from_slice(&dev.to_le_bytes());
            hdr[8..12].copy_from_slice(&pid.to_le_bytes());
            hdr[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
            s.write_all(&hdr).unwrap();
            s.write_all(body).unwrap();
        };

        while let Ok((dev, pid, body)) = read_one(&mut sock) {
            received_packets.push((dev, pid, body));
            match pid {
                PKT_REQUEST_PROTOCOL_VERSION => {
                    send_one(&mut sock, 0, PKT_REQUEST_PROTOCOL_VERSION, &4u32.to_le_bytes());
                }
                PKT_REQUEST_CONTROLLER_COUNT => {
                    send_one(&mut sock, 0, PKT_REQUEST_CONTROLLER_COUNT, &1u32.to_le_bytes());
                }
                PKT_REQUEST_CONTROLLER_DATA => {
                    send_one(&mut sock, dev, PKT_REQUEST_CONTROLLER_DATA, &mobo_for_server);
                }
                _ => {}
            }
        }
        received_packets
    });

    let mut client =
        SdkClient::connect("127.0.0.1", port, Duration::from_secs(1)).expect("connect");
    let ctrl = client.request_controller_data(0).unwrap();

    // Update zone 0 (Red), zone 1 (Cyan), zone 2 (0 LEDs, skipped in batch), zone 3 (Off = black, NOT NativeOff!)
    let mut mode_synced = false;
    apply_zone_color(&mut client, 0, &ctrl, 0, 0xFF, 0x00, 0x00, true, false, false, &mut mode_synced).unwrap();
    apply_zone_color(&mut client, 0, &ctrl, 1, 0x06, 0xB6, 0xD4, true, false, false, &mut mode_synced).unwrap();
    apply_zone_color(&mut client, 0, &ctrl, 2, 0xFF, 0xFF, 0xFF, true, false, false, &mut mode_synced).unwrap();
    apply_zone_color(&mut client, 0, &ctrl, 3, 0x00, 0x00, 0x00, false, false, false, &mut mode_synced).unwrap();
    client.flush().unwrap();
    drop(client);

    let packets = server_thread.join().unwrap();
    let mode_updates: Vec<_> = packets
        .iter()
        .filter(|(_, p, _)| *p == PKT_UPDATE_MODE)
        .collect();
    // Mode switches once from Off (0) -> Static (1)
    assert_eq!(mode_updates.len(), 1);
    assert_eq!(i32::from_le_bytes(mode_updates[0].2[4..8].try_into().unwrap()), 1);

    let zone_updates: Vec<_> = packets
        .iter()
        .filter(|(_, p, _)| *p == PKT_UPDATE_ZONE_LEDS)
        .collect();
    // Zones 0, 1, 3 updated (zone 2 skipped because 0 LEDs)
    assert_eq!(zone_updates.len(), 3);
    assert_eq!(u32::from_le_bytes(zone_updates[0].2[4..8].try_into().unwrap()), 0);
    assert_eq!(&zone_updates[0].2[10..14], &[0xFF, 0x00, 0x00, 0x00]);
    assert_eq!(u32::from_le_bytes(zone_updates[1].2[4..8].try_into().unwrap()), 1);
    assert_eq!(u16::from_le_bytes(zone_updates[1].2[8..10].try_into().unwrap()), 8);
    assert_eq!(&zone_updates[1].2[10..14], &[0x06, 0xB6, 0xD4, 0x00]);
    assert_eq!(u32::from_le_bytes(zone_updates[2].2[4..8].try_into().unwrap()), 3);
    assert_eq!(u16::from_le_bytes(zone_updates[2].2[8..10].try_into().unwrap()), 4);
    assert_eq!(&zone_updates[2].2[10..14], &[0x00, 0x00, 0x00, 0x00]);
}

#[test]
fn encodes_resize_zone_and_auto_restores_zero_led_zones() {
    use std::net::TcpListener;

    let payload = encode_resize_zone_payload(2, 24);
    assert_eq!(payload.len(), 8);
    assert_eq!(i32::from_le_bytes(payload[0..4].try_into().unwrap()), 2);
    assert_eq!(i32::from_le_bytes(payload[4..8].try_into().unwrap()), 24);

    let before = encode_test_multizone_controller_v4(
        "MSI PRO Z790-A MAX WIFI (MS-7E07)",
        1,
        &[make_mode(
            "Static",
            MODE_FLAG_HAS_PER_LED_COLOR,
            MODE_COLORS_PER_LED,
        )],
        &[
            ("JRGB1", 1, [0xEF, 0x44, 0x44, 0x00]),
            ("JRAINBOW1", 0, [0x00, 0x00, 0x00, 0x00]),
        ],
    );
    let after = encode_test_multizone_controller_v4(
        "MSI PRO Z790-A MAX WIFI (MS-7E07)",
        1,
        &[make_mode(
            "Static",
            MODE_FLAG_HAS_PER_LED_COLOR,
            MODE_COLORS_PER_LED,
        )],
        &[
            ("JRGB1", 1, [0xEF, 0x44, 0x44, 0x00]),
            ("JRAINBOW1", 16, [0x00, 0x00, 0x00, 0x00]),
        ],
    );

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().unwrap().port();

    let server_thread = thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut resized = false;
        let mut resize_packets: Vec<(u32, i32, i32)> = Vec::new();

        let read_one = |s: &mut TcpStream| -> io::Result<(u32, u32, Vec<u8>)> {
            let mut hdr = [0u8; HEADER_LEN];
            s.read_exact(&mut hdr)?;
            let dev = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
            let pid = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
            let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            if len > 0 {
                s.read_exact(&mut body)?;
            }
            Ok((dev, pid, body))
        };

        let send_one = |s: &mut TcpStream, dev: u32, pid: u32, body: &[u8]| {
            let mut hdr = [0u8; HEADER_LEN];
            hdr[0..4].copy_from_slice(HEADER_MAGIC);
            hdr[4..8].copy_from_slice(&dev.to_le_bytes());
            hdr[8..12].copy_from_slice(&pid.to_le_bytes());
            hdr[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
            s.write_all(&hdr).unwrap();
            s.write_all(body).unwrap();
        };

        while let Ok((dev, pid, body)) = read_one(&mut sock) {
            match pid {
                PKT_REQUEST_PROTOCOL_VERSION => {
                    send_one(&mut sock, 0, PKT_REQUEST_PROTOCOL_VERSION, &4u32.to_le_bytes());
                }
                PKT_RESIZE_ZONE => {
                    let z = i32::from_le_bytes(body[0..4].try_into().unwrap());
                    let sz = i32::from_le_bytes(body[4..8].try_into().unwrap());
                    resize_packets.push((dev, z, sz));
                    resized = true;
                }
                PKT_REQUEST_CONTROLLER_DATA => {
                    let resp = if resized { &after } else { &before };
                    send_one(&mut sock, dev, PKT_REQUEST_CONTROLLER_DATA, resp);
                }
                _ => {}
            }
        }
        resize_packets
    });

    let mut client =
        SdkClient::connect("127.0.0.1", port, Duration::from_secs(1)).expect("connect");
    let ctrl = client.request_controller_data(3).unwrap();
    assert_eq!(ctrl.zones[1].leds_count, 0);

    let mut saved = BTreeMap::new();
    saved.insert(
        config::zone_size_key("MSI PRO Z790-A MAX WIFI (MS-7E07)", "JRAINBOW1"),
        16,
    );
    let updated = maybe_restore_saved_zone_sizes(&mut client, 3, ctrl, &saved).unwrap();
    assert_eq!(updated.zones[1].leds_count, 16);
    drop(client);

    let resize_packets = server_thread.join().unwrap();
    assert_eq!(resize_packets, vec![(3, 1, 16)]);
}

#[test]
fn wallpaper_palette_distributes_across_multizone_devices() {
    use std::net::TcpListener;

    let ctrl_buf = encode_test_multizone_controller_v4(
        "Test Motherboard",
        0,
        &[make_mode(
            "Static",
            MODE_FLAG_HAS_PER_LED_COLOR,
            MODE_COLORS_PER_LED,
        )],
        &[
            ("JRGB1", 1, [0x00, 0x00, 0x00, 0x00]),
            ("JARGB1", 4, [0x00, 0x00, 0x00, 0x00]),
            ("JARGB2", 4, [0x00, 0x00, 0x00, 0x00]),
        ],
    );

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().unwrap().port();

    let server_thread = thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut zone_updates: Vec<(u32, u32, [u8; 4])> = Vec::new();

        let read_one = |s: &mut TcpStream| -> io::Result<(u32, u32, Vec<u8>)> {
            let mut hdr = [0u8; HEADER_LEN];
            s.read_exact(&mut hdr)?;
            let dev = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
            let pid = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
            let len = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
            let mut body = vec![0u8; len];
            if len > 0 {
                s.read_exact(&mut body)?;
            }
            Ok((dev, pid, body))
        };

        let send_one = |s: &mut TcpStream, dev: u32, pid: u32, body: &[u8]| {
            let mut hdr = [0u8; HEADER_LEN];
            hdr[0..4].copy_from_slice(HEADER_MAGIC);
            hdr[4..8].copy_from_slice(&dev.to_le_bytes());
            hdr[8..12].copy_from_slice(&pid.to_le_bytes());
            hdr[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
            s.write_all(&hdr).unwrap();
            s.write_all(body).unwrap();
        };

        while let Ok((dev, pid, body)) = read_one(&mut sock) {
            match pid {
                PKT_REQUEST_PROTOCOL_VERSION => {
                    send_one(&mut sock, 0, PKT_REQUEST_PROTOCOL_VERSION, &4u32.to_le_bytes());
                }
                PKT_REQUEST_CONTROLLER_COUNT => {
                    send_one(&mut sock, 0, PKT_REQUEST_CONTROLLER_COUNT, &1u32.to_le_bytes());
                }
                PKT_REQUEST_CONTROLLER_DATA => {
                    send_one(&mut sock, dev, PKT_REQUEST_CONTROLLER_DATA, &ctrl_buf);
                }
                PKT_UPDATE_ZONE_LEDS => {
                    let zone_idx = u32::from_le_bytes(body[4..8].try_into().unwrap());
                    let first_color = [body[10], body[11], body[12], body[13]];
                    zone_updates.push((dev, zone_idx, first_color));
                }
                _ => {}
            }
        }
        zone_updates
    });

    let palette = WallpaperPalette {
        source_label: "test.png".into(),
        image_path: None,
        fingerprint: "test".into(),
        vibrant: "FF0000".into(),
        dominant: "00FF00".into(),
        colors: vec!["FF0000".into(), "00FF00".into(), "0000FF".into()],
    };

    let mut client =
        SdkClient::connect("127.0.0.1", port, Duration::from_secs(1)).expect("connect");
    apply_wallpaper_palette_sdk(
        &mut client,
        &palette,
        WallpaperColorMode::Palette,
        50,
        &DeviceTarget::All,
        false,
        &BTreeMap::new(),
    )
    .expect("apply palette");
    drop(client);

    let updates = server_thread.join().unwrap();
    assert_eq!(
        updates,
        vec![
            (0, 0, [127, 0, 0, 0]),
            (0, 1, [0, 127, 0, 0]),
            (0, 2, [0, 0, 127, 0]),
        ]
    );
}

#[test]
fn flow_color_interpolation_and_direct_mode_selection() {
    let keys = vec![(255, 0, 0), (0, 0, 255)];
    assert_eq!(sample_flow_color(&keys, 0.0), (255, 0, 0));
    assert_eq!(sample_flow_color(&keys, 0.5), (128, 0, 128));
    assert_eq!(sample_flow_color(&keys, 1.0), (0, 0, 255));
    assert_eq!(sample_flow_color(&keys, 2.0), (255, 0, 0));

    // Single-color wallpaper expands into a subtle 3-stop breathing transition loop
    let single_palette = WallpaperPalette {
        source_label: "Solid #0080FF".into(),
        image_path: None,
        fingerprint: "solid:0080FF".into(),
        vibrant: "0080FF".into(),
        dominant: "0080FF".into(),
        colors: vec!["0080FF".into()],
    };
    assert_eq!(build_flow_keyframes(&single_palette, 100).len(), 3);

    // Direct mode is preferred over Static for smooth real-time transitions
    let ctrl = SdkController {
        name: "Board".into(),
        active_mode: 0,
        modes: vec![
            make_mode("Static", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
            make_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, MODE_COLORS_PER_LED),
        ],
        zones: vec![],
        num_leds: 12,
        led_colors: vec![],
    };
    assert_eq!(select_mode_for_direct_animation(&ctrl), Some(1));
}

#[test]
#[ignore]
fn live_openrgb_managed_server_lifecycle_and_latency() {
    let t0 = Instant::now();
    let (avail1, devs1, profs1, err1) = refresh_hardware();
    let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!("Cold start (auto-spawn + discover): {cold_ms:.2} ms, avail={avail1}, devs={}, profs={}, err={err1:?}", devs1.len(), profs1.len());
    assert!(avail1);
    assert!(err1.is_none());

    let t1 = Instant::now();
    let (avail2, devs2, _profs2, err2) = refresh_hardware();
    let warm_ms = t1.elapsed().as_secs_f64() * 1000.0;
    println!("Warm persistent SDK query: {warm_ms:.2} ms, devs={:?}", devs2);
    assert!(avail2);
    assert!(err2.is_none());
    assert_eq!(devs1, devs2);
    assert!(warm_ms < 100.0, "expected warm SDK query < 100ms, got {warm_ms:.2}ms");

    shutdown();
}

#[test]
fn battery_gradient_maps_low_mid_and_full() {
    assert_eq!(battery_percent_to_rgb(0), (239, 68, 68));
    assert_eq!(battery_percent_to_rgb(50), (245, 158, 11));
    assert_eq!(battery_percent_to_rgb(100), (34, 197, 94));
}

#[test]
fn average_rgb_from_ppm_parses_p6_and_handles_invalid() {
    // 2x1 P6 image: pure red + pure blue -> average (127, 0, 127)
    let mut ppm = b"P6\n# comment\n2 1\n255\n".to_vec();
    ppm.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
    assert_eq!(average_rgb_from_ppm(&ppm), Some((127, 0, 127)));
    assert_eq!(average_rgb_from_ppm(b"P3\n1 1\n255\n0 0 0"), None);
    assert_eq!(average_rgb_from_ppm(b"invalid"), None);
}
