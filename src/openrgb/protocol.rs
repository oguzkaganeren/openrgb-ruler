use super::*;

// ── OpenRGB Binary TCP Protocol Client ───────────────────────────────────────

#[derive(Debug)]
pub(super) enum SdkError {
    Io(io::Error),
    Logical(String),
}

impl From<io::Error> for SdkError {
    fn from(e: io::Error) -> Self {
        SdkError::Io(e)
    }
}

pub(super) struct SdkClient {
    pub(super) stream: TcpStream,
    pub(super) protocol_version: u32,
}

pub(super) fn connect_tcp(host: &str, port: u16, timeout: Duration) -> io::Result<TcpStream> {
    let addrs: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
    let mut last_err = io::Error::new(io::ErrorKind::AddrNotAvailable, "no resolved address");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(IO_READ_TIMEOUT));
                let _ = stream.set_write_timeout(Some(IO_WRITE_TIMEOUT));
                return Ok(stream);
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

impl SdkClient {
    pub(super) fn connect(host: &str, port: u16, timeout: Duration) -> Result<Self, String> {
        let stream = connect_tcp(host, port, timeout)
            .map_err(|e| format!("TCP connect {host}:{port} failed: {e}"))?;

        let mut client = Self {
            stream,
            protocol_version: 0,
        };

        // Negotiate SDK protocol version
        client
            .send_packet(0, PKT_REQUEST_PROTOCOL_VERSION, &CLIENT_PROTOCOL_VERSION.to_le_bytes())
            .map_err(|e| format!("protocol version send failed: {e}"))?;
        let payload = client
            .recv_packet(PKT_REQUEST_PROTOCOL_VERSION)
            .map_err(|e| format!("protocol version recv failed: {e}"))?;
        if payload.len() < 4 {
            return Err("invalid protocol version response from OpenRGB server".into());
        }
        let server_ver = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
        client.protocol_version = server_ver.min(CLIENT_PROTOCOL_VERSION);

        // Identify client name (fire-and-forget)
        let mut name_bytes = CLIENT_NAME.as_bytes().to_vec();
        name_bytes.push(0);
        client
            .send_packet(0, PKT_SET_CLIENT_NAME, &name_bytes)
            .map_err(|e| format!("set client name failed: {e}"))?;

        Ok(client)
    }

    pub(super) fn send_packet(&mut self, device_idx: u32, packet_id: u32, payload: &[u8]) -> io::Result<()> {
        let mut hdr = [0u8; HEADER_LEN];
        hdr[0..4].copy_from_slice(HEADER_MAGIC);
        hdr[4..8].copy_from_slice(&device_idx.to_le_bytes());
        hdr[8..12].copy_from_slice(&packet_id.to_le_bytes());
        hdr[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());

        self.stream.write_all(&hdr)?;
        if !payload.is_empty() {
            self.stream.write_all(payload)?;
        }
        Ok(())
    }

    pub(super) fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }

    pub(super) fn recv_packet(&mut self, expected_id: u32) -> io::Result<Vec<u8>> {
        loop {
            let mut hdr = [0u8; HEADER_LEN];
            self.stream.read_exact(&mut hdr)?;
            if &hdr[0..4] != HEADER_MAGIC {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid OpenRGB packet magic",
                ));
            }
            let pkt_id = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
            let data_len = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
            let mut payload = vec![0u8; data_len];
            if data_len > 0 {
                self.stream.read_exact(&mut payload)?;
            }
            // Server pushes unsolicited DEVICE_LIST_UPDATED (100) notifications; skip them.
            if pkt_id == PKT_DEVICE_LIST_UPDATED {
                continue;
            }
            if pkt_id != expected_id {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected OpenRGB packet id {pkt_id} (expected {expected_id})"),
                ));
            }
            return Ok(payload);
        }
    }

    pub(super) fn request_controller_count(&mut self) -> Result<u32, SdkError> {
        self.send_packet(0, PKT_REQUEST_CONTROLLER_COUNT, &[])?;
        self.flush()?;
        let payload = self.recv_packet(PKT_REQUEST_CONTROLLER_COUNT)?;
        if payload.len() < 4 {
            return Err(SdkError::Logical("truncated controller count response".into()));
        }
        Ok(u32::from_le_bytes([
            payload[0], payload[1], payload[2], payload[3],
        ]))
    }

    pub(super) fn request_controller_data(&mut self, device_idx: u32) -> Result<SdkController, SdkError> {
        let req = if self.protocol_version >= 1 {
            self.protocol_version.to_le_bytes().to_vec()
        } else {
            Vec::new()
        };
        self.send_packet(device_idx, PKT_REQUEST_CONTROLLER_DATA, &req)?;
        self.flush()?;
        let payload = self.recv_packet(PKT_REQUEST_CONTROLLER_DATA)?;
        parse_controller_data(&payload, self.protocol_version)
            .map_err(|e| SdkError::Logical(format!("Failed to parse controller #{device_idx}: {e}")))
    }

    pub(super) fn request_profile_list(&mut self) -> Result<Vec<String>, SdkError> {
        if self.protocol_version < 2 {
            return Ok(Vec::new());
        }
        self.send_packet(0, PKT_REQUEST_PROFILE_LIST, &[])?;
        self.flush()?;
        let payload = self.recv_packet(PKT_REQUEST_PROFILE_LIST)?;
        parse_profile_list_packet(&payload)
            .map_err(|e| SdkError::Logical(format!("Failed to parse profile list: {e}")))
    }

    pub(super) fn load_profile(&mut self, name: &str) -> Result<(), SdkError> {
        let mut payload = name.as_bytes().to_vec();
        payload.push(0);
        self.send_packet(0, PKT_REQUEST_LOAD_PROFILE, &payload)?;
        self.flush()?;
        Ok(())
    }

    pub(super) fn update_mode(&mut self, device_idx: u32, mode_idx: i32, mode: &SdkMode) -> Result<(), SdkError> {
        let payload = encode_update_mode_payload(mode_idx, mode, self.protocol_version);
        self.send_packet(device_idx, PKT_UPDATE_MODE, &payload)?;
        Ok(())
    }

    pub(super) fn update_leds(&mut self, device_idx: u32, num_leds: usize, color: [u8; 4]) -> Result<(), SdkError> {
        let payload = encode_update_leds_payload(num_leds, color);
        self.send_packet(device_idx, PKT_UPDATE_LEDS, &payload)?;
        Ok(())
    }

    pub(super) fn update_leds_slice(&mut self, device_idx: u32, colors: &[[u8; 4]]) -> Result<(), SdkError> {
        let payload = encode_update_leds_slice_payload(colors);
        self.send_packet(device_idx, PKT_UPDATE_LEDS, &payload)?;
        Ok(())
    }

    pub(super) fn update_zone_leds(
        &mut self,
        device_idx: u32,
        zone_idx: u32,
        num_leds: usize,
        color: [u8; 4],
    ) -> Result<(), SdkError> {
        let payload = encode_update_zone_leds_payload(zone_idx, num_leds, color);
        self.send_packet(device_idx, PKT_UPDATE_ZONE_LEDS, &payload)?;
        Ok(())
    }

    pub(super) fn resize_zone(
        &mut self,
        device_idx: u32,
        zone_idx: u32,
        new_size: u32,
    ) -> Result<(), SdkError> {
        let payload = encode_resize_zone_payload(zone_idx, new_size);
        self.send_packet(device_idx, PKT_RESIZE_ZONE, &payload)?;
        Ok(())
    }
}

// ── Binary Serialization / Deserialization Helpers ───────────────────────────

pub(super) struct Cursor<'a> {
    pub(super) buf: &'a [u8],
    pub(super) pos: usize,
}

impl<'a> Cursor<'a> {
    pub(super) fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub(super) fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    pub(super) fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| "offset overflow".to_string())?;
        if end > self.buf.len() {
            return Err(format!(
                "unexpected EOF at {} (need {len}, len {})",
                self.pos,
                self.buf.len()
            ));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub(super) fn read_u16(&mut self) -> Result<u16, String> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(super) fn read_u32(&mut self) -> Result<u32, String> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(super) fn read_i32(&mut self) -> Result<i32, String> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(super) fn read_string(&mut self) -> Result<String, String> {
        let len = self.read_u16()? as usize;
        let raw = self.read_bytes(len)?;
        let trimmed = raw.strip_suffix(&[0]).unwrap_or(raw);
        Ok(String::from_utf8_lossy(trimmed).into_owned())
    }
}

pub(super) fn parse_controller_data(buf: &[u8], protocol_ver: u32) -> Result<SdkController, String> {
    let mut c = Cursor::new(buf);
    let _data_size = c.read_u32()?;
    let _device_type = c.read_i32()?;
    let name = c.read_string()?;
    if protocol_ver >= 1 {
        let _vendor = c.read_string()?;
    }
    let _description = c.read_string()?;
    let _version = c.read_string()?;
    let _serial = c.read_string()?;
    let _location = c.read_string()?;

    let num_modes = c.read_u16()? as usize;
    let active_mode = c.read_i32()?;

    let mut modes = Vec::with_capacity(num_modes);
    for _ in 0..num_modes {
        let m_name = c.read_string()?;
        let value = c.read_i32()?;
        let flags = c.read_u32()?;
        let speed_min = c.read_u32()?;
        let speed_max = c.read_u32()?;
        let (brightness_min, brightness_max) = if protocol_ver >= 3 {
            (c.read_u32()?, c.read_u32()?)
        } else {
            (0, 0)
        };
        let colors_min = c.read_u32()?;
        let colors_max = c.read_u32()?;
        let speed = c.read_u32()?;
        let brightness = if protocol_ver >= 3 { c.read_u32()? } else { 0 };
        let direction = c.read_u32()?;
        let color_mode = c.read_u32()?;
        let num_colors = c.read_u16()? as usize;
        let mut colors = Vec::with_capacity(num_colors);
        for _ in 0..num_colors {
            let rgba = c.read_bytes(4)?;
            colors.push([rgba[0], rgba[1], rgba[2], rgba[3]]);
        }
        modes.push(SdkMode {
            name: m_name,
            value,
            flags,
            speed_min,
            speed_max,
            brightness_min,
            brightness_max,
            colors_min,
            colors_max,
            speed,
            brightness,
            direction,
            color_mode,
            colors,
        });
    }

    let num_zones = c.read_u16()? as usize;
    let mut zones = Vec::with_capacity(num_zones);
    for _ in 0..num_zones {
        let z_name = c.read_string()?;
        let _z_type = c.read_i32()?;
        let leds_min = c.read_u32()?;
        let leds_max = c.read_u32()?;
        let leds_count = c.read_u32()?;
        let matrix_len = c.read_u16()? as usize;
        let _matrix = c.read_bytes(matrix_len)?;
        if protocol_ver >= 4 {
            let num_segments = c.read_u16()? as usize;
            for _ in 0..num_segments {
                let _s_name = c.read_string()?;
                let _s_type = c.read_i32()?;
                let _start_idx = c.read_u32()?;
                let _s_leds = c.read_u32()?;
            }
        }
        zones.push(SdkZone {
            name: z_name,
            leds_min,
            leds_max,
            leds_count,
        });
    }

    let num_leds = c.read_u16()? as usize;
    let mut led_colors = Vec::new();
    if c.remaining() > 0 {
        let mut leds_ok = true;
        for _ in 0..num_leds {
            if c.read_string().is_err() || c.read_u32().is_err() {
                leds_ok = false;
                break;
            }
        }
        if leds_ok && c.remaining() >= 2
            && let Ok(num_colors) = c.read_u16() {
                let count = num_colors as usize;
                led_colors.reserve(count);
                for _ in 0..count {
                    match c.read_bytes(4) {
                        Ok(rgba) => led_colors.push([rgba[0], rgba[1], rgba[2], rgba[3]]),
                        Err(_) => break,
                    }
                }
            }
    }

    Ok(SdkController {
        name,
        active_mode,
        modes,
        zones,
        num_leds,
        led_colors,
    })
}

pub(super) fn parse_profile_list_packet(buf: &[u8]) -> Result<Vec<String>, String> {
    let mut c = Cursor::new(buf);
    let _data_size = c.read_u32()?;
    let count = c.read_u16()? as usize;
    let mut profiles = Vec::with_capacity(count);
    for _ in 0..count {
        let name = c.read_string()?;
        if !name.is_empty() {
            profiles.push(name);
        }
    }
    Ok(profiles)
}

pub(super) fn encode_update_mode_payload(mode_idx: i32, mode: &SdkMode, protocol_ver: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(96 + mode.name.len() + mode.colors.len() * 4);
    out.extend_from_slice(&0u32.to_le_bytes()); // data_size placeholder
    out.extend_from_slice(&mode_idx.to_le_bytes());

    let name_bytes = mode.name.as_bytes();
    let name_len = (name_bytes.len() + 1) as u16;
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(name_bytes);
    out.push(0);

    out.extend_from_slice(&mode.value.to_le_bytes());
    out.extend_from_slice(&mode.flags.to_le_bytes());
    out.extend_from_slice(&mode.speed_min.to_le_bytes());
    out.extend_from_slice(&mode.speed_max.to_le_bytes());
    if protocol_ver >= 3 {
        out.extend_from_slice(&mode.brightness_min.to_le_bytes());
        out.extend_from_slice(&mode.brightness_max.to_le_bytes());
    }
    out.extend_from_slice(&mode.colors_min.to_le_bytes());
    out.extend_from_slice(&mode.colors_max.to_le_bytes());
    out.extend_from_slice(&mode.speed.to_le_bytes());
    if protocol_ver >= 3 {
        out.extend_from_slice(&mode.brightness.to_le_bytes());
    }
    out.extend_from_slice(&mode.direction.to_le_bytes());
    out.extend_from_slice(&mode.color_mode.to_le_bytes());
    out.extend_from_slice(&(mode.colors.len() as u16).to_le_bytes());
    for color in &mode.colors {
        out.extend_from_slice(color);
    }

    let total_len = out.len() as u32;
    out[0..4].copy_from_slice(&total_len.to_le_bytes());
    out
}

pub(super) fn encode_update_leds_slice_payload(colors: &[[u8; 4]]) -> Vec<u8> {
    let count = colors.len().min(u16::MAX as usize);
    let total_len = (4 + 2 + count * 4) as u32;
    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&(count as u16).to_le_bytes());
    for color in &colors[..count] {
        out.extend_from_slice(color);
    }
    out
}

pub(super) fn encode_update_leds_payload(num_leds: usize, color: [u8; 4]) -> Vec<u8> {
    let count = num_leds.min(u16::MAX as usize);
    let total_len = (4 + 2 + count * 4) as u32;
    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&(count as u16).to_le_bytes());
    for _ in 0..count {
        out.extend_from_slice(&color);
    }
    out
}

pub(super) fn encode_update_zone_leds_payload(zone_idx: u32, num_leds: usize, color: [u8; 4]) -> Vec<u8> {
    let count = num_leds.min(u16::MAX as usize);
    let total_len = (4 + 4 + 2 + count * 4) as u32;
    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(&zone_idx.to_le_bytes());
    out.extend_from_slice(&(count as u16).to_le_bytes());
    for _ in 0..count {
        out.extend_from_slice(&color);
    }
    out
}

pub(super) fn encode_resize_zone_payload(zone_idx: u32, new_size: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&(zone_idx as i32).to_le_bytes());
    out[4..8].copy_from_slice(&(new_size as i32).to_le_bytes());
    out
}

