//! `RTBuddy` sensor transport (`0x0017`), descriptor parsing, heart rate reports and motion reports.

use std::collections::HashSet;

use crate::error::{HEADER_LEN, ParseError, Parser, strip_header};

/// Opcode of `BUDDY_COMMAND` on the AAP control channel.
pub const OPCODE: u16 = 0x0017;
/// `RTBuddyDescriptor::SENSOR_DATA_WX`, little endian after the header.
pub const SENSOR_DATA_WX_DESCRIPTOR: u32 = 0x0010_0000;
const HEADER: [u8; HEADER_LEN] = [0x04, 0x00, 0x04, 0x00, 0x17, 0x00];
/// Header (6) + descriptor (4) + length (2).
const FRAME_MIN_LEN: usize = 12;
const DESCRIPTOR_LEN: usize = 4;
const PAYLOAD_LEN_BYTES: usize = 2;
/// Bounds one `RTBuddy` protobuf record so a bogus length never allocates gigabytes.
const MAX_RECORD_LEN: usize = 16_384;

pub const SERVICE_ACTIVITY: u8 = 14;
pub const SERVICE_CMA: u8 = 15;
pub const SERVICE_DEVMOTION6: u8 = 16;
pub const SERVICE_HEARTRATE: u8 = 19;
pub const SERVICE_HEARTRATE_V2: u8 = 20;
pub const SERVICE_CMA_COMMAND: u8 = 79;
pub const SERVICE_HEARTRATE_COMMAND: u8 = 84;

pub const LEGACY_HEART_RATE_SERVICES: [u8; 3] = [
    SERVICE_HEARTRATE,
    SERVICE_HEARTRATE_V2,
    SERVICE_HEARTRATE_COMMAND,
];
pub const LEGACY_MOTION_SERVICES: [u8; 4] = [
    SERVICE_ACTIVITY,
    SERVICE_CMA,
    SERVICE_DEVMOTION6,
    SERVICE_CMA_COMMAND,
];

pub const HEART_RATE_LOG_TYPE: u32 = 2;
pub const REPORT_INTERVAL_ID: u8 = 1;
pub const SETTING_INTERVAL: u32 = 2;
pub const HEART_RATE_INTERVAL_US: u32 = 1_000_000;
pub const HEAD_TRACKING_INTERVAL_US: u32 = 100_000;

/// Connect and open `RTBuddy` services 0 and 4 before enabling `HRM_STATE`.
pub const OPEN_SERVICES: [(&[u8], u64); 4] = [
    (
        &[
            0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00,
        ],
        180,
    ),
    (&[0x04, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00], 220),
    (
        &[
            0x00, 0x00, 0x04, 0x00, 0x01, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00,
        ],
        180,
    ),
    (&[0x04, 0x00, 0x04, 0x00, 0x01, 0x00, 0x00], 220),
];

const APPLE_VENDOR_ID: u64 = 1452;
const OSSERIALIZE_MAGIC: [u8; 4] = [0xd3, 0x00, 0x00, 0x00];
const OSSERIALIZE_DICT_KIND: u32 = 1;
const OSSERIALIZE_MAX_ITEMS: usize = 96;
const OSSERIALIZE_MAX_KEY_LEN: usize = 128;
const MOTION_MAX_REPORT_SIZE: u64 = 191;
const HEART_MAX_REPORT_SIZE: u64 = 601;

const MOTION_HID_DESCRIPTOR: &[u8] = &[
    0x06, 0x0c, 0xff, 0x09, 0x11, 0xa1, 0x01, 0x06, 0x00, 0xff, 0x09, 0x23, 0xa1, 0x00, 0x85, 0x01,
    0x06, 0x15, 0xff, 0x09, 0x04, 0x95, 0x01, 0x75, 0x40, 0x81, 0x02, 0x06, 0x0c, 0xff, 0x09, 0x0d,
    0x76, 0xb0, 0x05, 0x81, 0x02, 0x85, 0x02, 0x09, 0x0e, 0x81, 0x02, 0xc0, 0x85, 0x01, 0x05, 0x20,
    0x0a, 0x0e, 0x03, 0x75, 0x20, 0xb1, 0x02, 0x85, 0x02, 0x0a, 0x1b, 0x03, 0xb1, 0x02, 0x06, 0x15,
    0xff, 0x0a, 0x01, 0x00, 0x85, 0x03, 0xb1, 0x02, 0x85, 0x04, 0x05, 0x20, 0x0a, 0x1a, 0x03, 0xb1,
    0x02, 0x85, 0xff, 0x06, 0x15, 0xff, 0x0a, 0x20, 0x00, 0x75, 0x08, 0x95, 0xe0, 0xb1, 0x02, 0xc0,
];

const HEART_HID_DESCRIPTOR: &[u8] = &[
    0x05, 0x20, 0x09, 0x16, 0xa1, 0x01, 0x85, 0x01, 0x0a, 0x0e, 0x03, 0x14, 0x27, 0xff, 0xff, 0xff,
    0x7f, 0x75, 0x20, 0x95, 0x01, 0xb1, 0x02, 0x0a, 0xb8, 0x04, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95,
    0x01, 0x81, 0x02, 0x06, 0x15, 0xff, 0x0a, 0x20, 0x01, 0x95, 0x01, 0x75, 0x08, 0x81, 0x02, 0x26,
    0xff, 0x7f, 0x06, 0x15, 0xff, 0x0a, 0x21, 0x01, 0x95, 0x01, 0x75, 0x10, 0x81, 0x02, 0x75, 0x08,
    0x95, 0x01, 0x15, 0x01, 0x25, 0x02, 0x1a, 0x04, 0x01, 0x2a, 0x05, 0x01, 0x81, 0x00, 0x06, 0x00,
    0xff, 0x09, 0x23, 0xa1, 0x00, 0x15, 0x00, 0x24, 0x06, 0x15, 0xff, 0x09, 0x04, 0x95, 0x08, 0x75,
    0x08, 0x81, 0x02, 0x06, 0x0a, 0xff, 0x09, 0x12, 0x95, 0x04, 0x75, 0x08, 0x81, 0x02, 0x85, 0x02,
    0x06, 0x0a, 0xff, 0x09, 0x13, 0x96, 0x58, 0x02, 0x75, 0x08, 0x81, 0x02, 0xc0, 0xc0,
];

const HEART_SAMPLE_LEN: usize = 18;
const HEART_BPM_MIN: u8 = 30;
const HEART_BPM_MAX: u8 = 220;
const HEART_CONFIDENCE_MIN: u8 = 0x80;
const HEART_TAILS: [[u8; 3]; 6] = [
    [0x10, 0x00, 0x00],
    [0x10, 0x00, 0x80],
    [0x20, 0x00, 0x00],
    [0x20, 0x80, 0x00],
    [0x20, 0x02, 0x80],
    [0x20, 0x82, 0x80],
];

const MOTION_SERVICE_HEADER_LEN: usize = 9;
const MOTION_LEGACY_VERSION: u8 = 3;
const MOTION_LEGACY_REPORT_LEN: usize = 49;
const MOTION_COMPACT_REPORT_LEN: usize = 47;
const MOTION_DROP_FLAG: u16 = 0x0080;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorKind {
    HeartRate,
    Motion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnnouncedService {
    pub service: u8,
    pub kind: SensorKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SensorCommand {
    pub service: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SensorPacket {
    pub seq: u32,
    pub log_type: u32,
    pub descriptors: Vec<AnnouncedService>,
    pub commands: Vec<SensorCommand>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeartRateSample {
    pub bpm: u8,
    pub confidence: u8,
}

impl HeartRateSample {
    /// Sample input: 18-byte payload `[.., bpm, confidence, .., 0x20, 0x00, 0x00]` with bpm in 30..=220 and confidence >= 0x80.
    #[must_use]
    pub fn parse(payload: &[u8]) -> Option<Self> {
        if payload.len() != HEART_SAMPLE_LEN {
            return None;
        }
        let bpm = *payload.get(1)?;
        let confidence = *payload.get(2)?;
        if !(HEART_BPM_MIN..=HEART_BPM_MAX).contains(&bpm) || confidence < HEART_CONFIDENCE_MIN {
            return None;
        }
        let tail = payload.get(15..18)?;
        if !HEART_TAILS.iter().any(|allowed| allowed == tail) {
            return None;
        }
        Some(Self { bpm, confidence })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Orientation {
    pub pitch: i16,
    pub yaw: i16,
    pub roll: i16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionSample {
    pub quaternion: [i16; 3],
    pub sequence: u16,
}

impl MotionSample {
    /// Sample input: 9-byte service header followed by a 47-byte v4+ (or 49-byte v3) motion report without the drop flag.
    #[must_use]
    pub fn parse(payload: &[u8]) -> Option<Self> {
        let report = payload.get(MOTION_SERVICE_HEADER_LEN..)?;
        let version = *report.first()?;
        let valid_len = (version == MOTION_LEGACY_VERSION
            && report.len() == MOTION_LEGACY_REPORT_LEN)
            || (version >= 4 && report.len() == MOTION_COMPACT_REPORT_LEN);
        if !valid_len {
            return None;
        }
        let flags_bytes = report.get(1..3)?;
        let flags = u16::from_le_bytes([*flags_bytes.first()?, *flags_bytes.get(1)?]);
        if (flags & MOTION_DROP_FLAG) != 0 {
            return None;
        }
        let qx = read_i16_le(report, 11)?;
        let qy = read_i16_le(report, 13)?;
        let qz = read_i16_le(report, 15)?;
        let seq_bytes = report.get(45..47)?;
        let sequence = u16::from_le_bytes([*seq_bytes.first()?, *seq_bytes.get(1)?]);
        Some(Self {
            quaternion: [qx, qy, qz],
            sequence,
        })
    }

    /// Computes relative head-aligned integer degrees against `reference`, or captures `self` as reference if none is set; skips identity `[0, 0, 0]`.
    #[must_use]
    pub fn relative_orientation(
        &self,
        reference: Option<[i16; 3]>,
    ) -> Option<([i16; 3], Orientation)> {
        if self.quaternion == [0, 0, 0] {
            return None;
        }
        let ref_raw = reference.unwrap_or(self.quaternion);
        let sample_q = unpack_quaternion(self.quaternion);
        let ref_q = unpack_quaternion(ref_raw);
        let rel = multiply_quaternions([-ref_q[0], -ref_q[1], -ref_q[2], ref_q[3]], sample_q);
        // Sensor axes are tilted inside the bud; rotate into head-aligned X (pitch), Y (roll), Z (yaw).
        let hx = -rel[2];
        let hy = -(rel[0] * 0.78 + rel[1] * 0.62);
        let hz = -rel[0] * 0.62 + rel[1] * 0.78;
        let hw = rel[3];
        let norm = (hx * hx + hy * hy + hz * hz + hw * hw).sqrt();
        if norm <= f64::EPSILON {
            return None;
        }
        let (qx, qy, qz, qw) = (hx / norm, hy / norm, hz / norm, hw / norm);
        let pitch_rad = (2.0 * (qw * qx + qy * qz)).atan2(1.0 - 2.0 * (qx * qx + qy * qy));
        let yaw_rad = (2.0 * (qw * qz + qx * qy)).atan2(1.0 - 2.0 * (qy * qy + qz * qz));
        let roll_sin = (2.0 * (qw * qy - qz * qx)).clamp(-1.0, 1.0);
        let roll_rad = roll_sin.asin();
        Some((
            ref_raw,
            Orientation {
                pitch: round_degrees(pitch_rad.to_degrees()),
                yaw: round_degrees(yaw_rad.to_degrees()),
                roll: round_degrees(roll_rad.to_degrees()),
            },
        ))
    }
}

fn read_i16_le(bytes: &[u8], offset: usize) -> Option<i16> {
    let pair = bytes.get(offset..offset.checked_add(2)?)?;
    Some(i16::from_le_bytes([*pair.first()?, *pair.get(1)?]))
}

fn unpack_quaternion(raw: [i16; 3]) -> [f64; 4] {
    let qx = f64::from(raw[0]) / 32767.0;
    let qy = f64::from(raw[1]) / 32767.0;
    let qz = f64::from(raw[2]) / 32767.0;
    let qw = (1.0 - qx * qx - qy * qy - qz * qz).max(0.0).sqrt();
    let norm = (qx * qx + qy * qy + qz * qz + qw * qw).sqrt();
    if norm <= f64::EPSILON {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        [qx / norm, qy / norm, qz / norm, qw / norm]
    }
}

fn multiply_quaternions(q1: [f64; 4], q2: [f64; 4]) -> [f64; 4] {
    let [x1, y1, z1, w1] = q1;
    let [x2, y2, z2, w2] = q2;
    [
        w1 * x2 + x1 * w2 + y1 * z2 - z1 * y2,
        w1 * y2 - x1 * z2 + y1 * w2 + z1 * x2,
        w1 * z2 + x1 * y2 - y1 * x2 + z1 * w2,
        w1 * w2 - x1 * x2 - y1 * y2 - z1 * z2,
    ]
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "clamped degree value in -180..=180 fits in i16"
)]
fn round_degrees(degrees: f64) -> i16 {
    if !degrees.is_finite() {
        return 0;
    }
    degrees.round().clamp(-180.0, 180.0) as i16
}

/// Sample input: `04 00 04 00 17 00 00 00 10 00 04 00 08 01 10 03`, accessory header, `0x0017`, `SENSOR_DATA_WX`, length 4, protobuf.
pub fn parse(sdu: &[u8]) -> Result<Option<SensorPacket>, ParseError> {
    let body = strip_header(Parser::Sensor, sdu, HEADER, FRAME_MIN_LEN)?;
    let Some((descriptor_bytes, rest)) = body.split_first_chunk::<DESCRIPTOR_LEN>() else {
        return Err(ParseError::TooShort {
            parser: Parser::Sensor,
            need: FRAME_MIN_LEN,
            got: sdu.len(),
        });
    };
    let descriptor = u32::from_le_bytes(*descriptor_bytes);
    let Some((len_bytes, payload)) = rest.split_first_chunk::<PAYLOAD_LEN_BYTES>() else {
        return Err(ParseError::TooShort {
            parser: Parser::Sensor,
            need: FRAME_MIN_LEN,
            got: sdu.len(),
        });
    };
    let declared_len = usize::from(u16::from_le_bytes(*len_bytes));
    if declared_len > MAX_RECORD_LEN {
        return Ok(None);
    }
    let Some(proto) = payload.get(..declared_len) else {
        return Err(ParseError::TooShort {
            parser: Parser::Sensor,
            need: FRAME_MIN_LEN.saturating_add(declared_len),
            got: sdu.len(),
        });
    };
    if descriptor != SENSOR_DATA_WX_DESCRIPTOR {
        return Ok(None);
    }
    Ok(decode_sensor_data_wx(proto))
}

/// Sample output for `seq = 1`: `04 00 04 00 17 00 00 00 10 00 04 00 08 01 22 00`.
#[must_use]
pub fn encode_request_all_descriptors(seq: u32) -> Vec<u8> {
    let mut proto = Vec::new();
    write_varint_field(&mut proto, 1, u64::from(seq));
    // Field 4 (`request_all_descriptors`), wire type 2 (length-delimited), empty message.
    write_len_delimited(&mut proto, 4, &[]);
    encode_sensor_data_wx(&proto)
}

/// Sample output for `(seq=1, service=19, report=1, interval_us=1_000_000, log_type=Some(2))`: `0x0017` frame carrying `SensorServiceSetting`.
#[must_use]
pub fn encode_service_setting(
    seq: u32,
    service: u8,
    report: u8,
    interval_us: u32,
    log_type: Option<u32>,
) -> Vec<u8> {
    let mut setting = Vec::new();
    write_varint_field(&mut setting, 1, u64::from(service));
    write_varint_field(&mut setting, 2, u64::from(SETTING_INTERVAL));
    let [b0, b1, b2, b3] = interval_us.to_le_bytes();
    write_len_delimited(&mut setting, 3, &[report, b0, b1, b2, b3]);

    let mut proto = Vec::new();
    write_varint_field(&mut proto, 1, u64::from(seq));
    if let Some(log_type) = log_type {
        write_varint_field(&mut proto, 2, u64::from(log_type));
    }
    write_len_delimited(&mut proto, 8, &setting);
    encode_sensor_data_wx(&proto)
}

/// Wraps a `SensorDataWX` protobuf body into an AAP `0x0017` frame.
#[must_use]
pub fn encode_sensor_data_wx(protobuf: &[u8]) -> Vec<u8> {
    let len = u16::try_from(protobuf.len()).unwrap_or(u16::MAX);
    let body = protobuf.get(..usize::from(len)).unwrap_or(protobuf);
    let mut out = Vec::with_capacity(FRAME_MIN_LEN.saturating_add(body.len()));
    out.extend_from_slice(&HEADER);
    out.extend_from_slice(&SENSOR_DATA_WX_DESCRIPTOR.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(body);
    out
}

fn decode_sensor_data_wx(mut bytes: &[u8]) -> Option<SensorPacket> {
    let mut seq = 0_u32;
    let mut log_type = 0_u32;
    let mut descriptors = Vec::new();
    let mut commands = Vec::new();

    while !bytes.is_empty() {
        let tag = read_varint(&mut bytes)?;
        let field = tag >> 3;
        let wire = tag & 0x07;
        match (field, wire) {
            (1, 0) => seq = u32::try_from(read_varint(&mut bytes)?).unwrap_or(0),
            (2, 0) => log_type = u32::try_from(read_varint(&mut bytes)?).unwrap_or(0),
            (5, 2) => {
                let len = usize::try_from(read_varint(&mut bytes)?).ok()?;
                let (entry, rest) = bytes.split_at_checked(len)?;
                bytes = rest;
                if let Some(announced) = decode_sensor_descriptor(entry) {
                    descriptors.push(announced);
                }
            }
            (7, 2) => {
                let len = usize::try_from(read_varint(&mut bytes)?).ok()?;
                let (entry, rest) = bytes.split_at_checked(len)?;
                bytes = rest;
                if let Some(parsed) = decode_sensor_command(entry) {
                    commands.push(parsed);
                }
            }
            (_, _) => skip_field(&mut bytes, wire)?,
        }
    }

    Some(SensorPacket {
        seq,
        log_type,
        descriptors,
        commands,
    })
}

fn decode_sensor_descriptor(mut bytes: &[u8]) -> Option<AnnouncedService> {
    let mut service: Option<u8> = None;
    let mut kind: Option<SensorKind> = None;

    while !bytes.is_empty() {
        let tag = read_varint(&mut bytes)?;
        let field = tag >> 3;
        let wire = tag & 0x07;
        match (field, wire) {
            (1, 0) => {
                let value = read_varint(&mut bytes)?;
                if (1..=127).contains(&value) {
                    service = u8::try_from(value).ok();
                }
            }
            (2, 2) => {
                let len = usize::try_from(read_varint(&mut bytes)?).ok()?;
                let (entry, rest) = bytes.split_at_checked(len)?;
                bytes = rest;
                kind = parse_osserialize_descriptor(entry);
            }
            (_, _) => skip_field(&mut bytes, wire)?,
        }
    }

    Some(AnnouncedService {
        service: service?,
        kind: kind?,
    })
}

fn decode_sensor_command(mut bytes: &[u8]) -> Option<SensorCommand> {
    let mut service: Option<u8> = None;
    let mut payload = Vec::new();

    while !bytes.is_empty() {
        let tag = read_varint(&mut bytes)?;
        let field = tag >> 3;
        let wire = tag & 0x07;
        match (field, wire) {
            (1, 0) => {
                let value = read_varint(&mut bytes)?;
                if (1..=127).contains(&value) {
                    service = u8::try_from(value).ok();
                }
            }
            (3, 2) => {
                let len = usize::try_from(read_varint(&mut bytes)?).ok()?;
                let (entry, rest) = bytes.split_at_checked(len)?;
                bytes = rest;
                payload = entry.to_vec();
            }
            (_, _) => skip_field(&mut bytes, wire)?,
        }
    }

    Some(SensorCommand {
        service: service?,
        payload,
    })
}

/// Parses an Apple `OSSerialize` HID dictionary announcement (`d3 00 00 00 ... VendorID=1452, MaxReportSize, ReportDescriptor`) for `devmotion6` or `HeartRate`.
#[must_use]
pub fn parse_osserialize_descriptor(bytes: &[u8]) -> Option<SensorKind> {
    if bytes.len() > MAX_RECORD_LEN {
        return None;
    }
    let (magic, mut rest) = bytes.split_first_chunk::<4>()?;
    if *magic != OSSERIALIZE_MAGIC {
        return None;
    }
    let header = take_u32(&mut rest)?;
    let top_kind = (header >> 24) & 0x7f;
    let count = usize::try_from(header & 0x00ff_ffff).ok()?;
    if top_kind != OSSERIALIZE_DICT_KIND || count > OSSERIALIZE_MAX_ITEMS {
        return None;
    }
    let mut seen_keys = HashSet::with_capacity(count);
    let mut vendor_id: Option<u64> = None;
    let mut max_report_size: Option<u64> = None;
    let mut service_name: Option<String> = None;
    let mut service_name_count: usize = 0;
    let mut report_descriptor: Option<&[u8]> = None;

    for _ in 0..count {
        let (key_kind, key_bytes) = take_osserialize_item(&mut rest)?;
        if !(8..=9).contains(&key_kind) || key_bytes.len() > OSSERIALIZE_MAX_KEY_LEN {
            return None;
        }
        let key = ascii_trimmed(key_bytes)?;
        if !seen_keys.insert(key) {
            return None;
        }
        let (value_kind, value_bytes) = take_osserialize_item(&mut rest)?;
        match key {
            "VendorID" if value_kind == 4 && value_bytes.len() == 8 => {
                vendor_id = read_u64_le(value_bytes);
            }
            "MaxReportSize" if value_kind == 4 && value_bytes.len() == 8 => {
                max_report_size = read_u64_le(value_bytes);
            }
            "AccessoryService" | "HeartRateService" if (8..=9).contains(&value_kind) => {
                service_name_count = service_name_count.saturating_add(1);
                service_name = ascii_trimmed(value_bytes).map(str::to_owned);
            }
            "ReportDescriptor" if value_kind == 10 => {
                report_descriptor = Some(value_bytes);
            }
            _ => {}
        }
    }

    if !rest.is_empty() || vendor_id != Some(APPLE_VENDOR_ID) || service_name_count != 1 {
        return None;
    }
    match (service_name.as_deref(), max_report_size, report_descriptor) {
        (Some("devmotion6"), Some(MOTION_MAX_REPORT_SIZE), Some(MOTION_HID_DESCRIPTOR)) => {
            Some(SensorKind::Motion)
        }
        (Some("HeartRate"), Some(HEART_MAX_REPORT_SIZE), Some(HEART_HID_DESCRIPTOR)) => {
            Some(SensorKind::HeartRate)
        }
        _ => None,
    }
}

fn take_osserialize_item<'a>(rest: &mut &'a [u8]) -> Option<(u32, &'a [u8])> {
    let header = take_u32(rest)?;
    let kind = (header >> 24) & 0x7f;
    let count = usize::try_from(header & 0x00ff_ffff).ok()?;
    let length = match kind {
        4 if count <= 64 => 8,
        8..=10 => count,
        11 if count <= 1 => 0,
        _ => return None,
    };
    let value = take_aligned(rest, length)?;
    Some((kind, value))
}

fn take_u32(rest: &mut &[u8]) -> Option<u32> {
    let (word, after) = rest.split_first_chunk::<4>()?;
    *rest = after;
    Some(u32::from_le_bytes(*word))
}

fn take_aligned<'a>(rest: &mut &'a [u8], size: usize) -> Option<&'a [u8]> {
    let padded = size.checked_add(3)? & !3;
    let (chunk, after) = rest.split_at_checked(padded)?;
    *rest = after;
    chunk.get(..size)
}

fn ascii_trimmed(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    Some(text.trim_end_matches('\0'))
}

fn read_u64_le(bytes: &[u8]) -> Option<u64> {
    let chunk: [u8; 8] = bytes.try_into().ok()?;
    Some(u64::from_le_bytes(chunk))
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let low = u8::try_from(value & 0x7f).unwrap_or(0);
        value >>= 7;
        if value == 0 {
            out.push(low);
            return;
        }
        out.push(low | 0x80);
    }
}

fn write_varint_field(out: &mut Vec<u8>, field: u64, value: u64) {
    write_varint(out, field << 3);
    write_varint(out, value);
}

fn write_len_delimited(out: &mut Vec<u8>, field: u64, payload: &[u8]) {
    write_varint(out, (field << 3) | 2);
    write_varint(out, u64::try_from(payload.len()).unwrap_or(u64::MAX));
    out.extend_from_slice(payload);
}

fn read_varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut result = 0_u64;
    let mut shift = 0_u32;
    for _ in 0..10 {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        let low = u64::from(byte & 0x7f);
        result |= low.checked_shl(shift)?;
        if (byte & 0x80) == 0 {
            return Some(result);
        }
        shift = shift.saturating_add(7);
    }
    None
}

fn skip_field(bytes: &mut &[u8], wire: u64) -> Option<()> {
    match wire {
        0 => {
            let _ = read_varint(bytes)?;
            Some(())
        }
        1 => {
            let (_, rest) = bytes.split_at_checked(8)?;
            *bytes = rest;
            Some(())
        }
        2 => {
            let len = usize::try_from(read_varint(bytes)?).ok()?;
            let (_, rest) = bytes.split_at_checked(len)?;
            *bytes = rest;
            Some(())
        }
        5 => {
            let (_, rest) = bytes.split_at_checked(4)?;
            *bytes = rest;
            Some(())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_word(buf: &mut Vec<u8>, word: u32) {
        buf.extend_from_slice(&word.to_le_bytes());
    }

    fn push_item(buf: &mut Vec<u8>, kind: u32, count: u32, payload: &[u8]) {
        push_word(buf, (kind << 24) | (count & 0x00ff_ffff));
        buf.extend_from_slice(payload);
        let rem = payload.len() % 4;
        let pad = if rem == 0 {
            0
        } else {
            4_usize.saturating_sub(rem)
        };
        buf.extend(std::iter::repeat_n(0_u8, pad));
    }

    fn build_descriptor(
        service_key: &str,
        service_name: &str,
        max_report_size: u64,
        hid: &[u8],
    ) -> Vec<u8> {
        let mut out = OSSERIALIZE_MAGIC.to_vec();
        push_word(&mut out, (1 << 24) | 4);
        push_item(
            &mut out,
            8,
            u32::try_from(b"VendorID\0".len()).unwrap(),
            b"VendorID\0",
        );
        push_item(&mut out, 4, 64, &APPLE_VENDOR_ID.to_le_bytes());
        let key_z = format!("{service_key}\0");
        let name_z = format!("{service_name}\0");
        push_item(
            &mut out,
            8,
            u32::try_from(key_z.len()).unwrap(),
            key_z.as_bytes(),
        );
        push_item(
            &mut out,
            9,
            u32::try_from(name_z.len()).unwrap(),
            name_z.as_bytes(),
        );
        push_item(
            &mut out,
            8,
            u32::try_from(b"MaxReportSize\0".len()).unwrap(),
            b"MaxReportSize\0",
        );
        push_item(&mut out, 4, 64, &max_report_size.to_le_bytes());
        push_item(
            &mut out,
            8,
            u32::try_from(b"ReportDescriptor\0".len()).unwrap(),
            b"ReportDescriptor\0",
        );
        push_item(&mut out, 10, u32::try_from(hid.len()).unwrap(), hid);
        out
    }

    fn build_command_packet(seq: u32, log_type: u32, service: u8, payload: &[u8]) -> Vec<u8> {
        let mut cmd = Vec::new();
        write_varint_field(&mut cmd, 1, u64::from(service));
        write_len_delimited(&mut cmd, 3, payload);
        let mut proto = Vec::new();
        write_varint_field(&mut proto, 1, u64::from(seq));
        write_varint_field(&mut proto, 2, u64::from(log_type));
        write_len_delimited(&mut proto, 7, &cmd);
        encode_sensor_data_wx(&proto)
    }

    fn build_descriptor_packet(seq: u32, log_type: u32, entries: &[(u8, &[u8])]) -> Vec<u8> {
        let mut proto = Vec::new();
        write_varint_field(&mut proto, 1, u64::from(seq));
        write_varint_field(&mut proto, 2, u64::from(log_type));
        for &(service, desc) in entries {
            let mut item = Vec::new();
            write_varint_field(&mut item, 1, u64::from(service));
            write_len_delimited(&mut item, 2, desc);
            write_len_delimited(&mut proto, 5, &item);
        }
        encode_sensor_data_wx(&proto)
    }

    #[test]
    fn encodes_and_decodes_request_and_setting_packets() {
        let req = encode_request_all_descriptors(1);
        assert!(req.starts_with(&HEADER));
        let parsed = parse(&req).unwrap().unwrap();
        assert_eq!(parsed.seq, 1);

        let set = encode_service_setting(
            42,
            SERVICE_HEARTRATE,
            REPORT_INTERVAL_ID,
            HEART_RATE_INTERVAL_US,
            Some(HEART_RATE_LOG_TYPE),
        );
        let parsed = parse(&set).unwrap().unwrap();
        assert_eq!(parsed.seq, 42);
        assert_eq!(parsed.log_type, HEART_RATE_LOG_TYPE);
    }

    #[test]
    fn parses_descriptor_announcements_and_rejects_truncations() {
        let heart = build_descriptor(
            "HeartRateService",
            "HeartRate",
            HEART_MAX_REPORT_SIZE,
            HEART_HID_DESCRIPTOR,
        );
        let motion = build_descriptor(
            "AccessoryService",
            "devmotion6",
            MOTION_MAX_REPORT_SIZE,
            MOTION_HID_DESCRIPTOR,
        );
        assert_eq!(
            parse_osserialize_descriptor(&heart),
            Some(SensorKind::HeartRate)
        );
        assert_eq!(
            parse_osserialize_descriptor(&motion),
            Some(SensorKind::Motion)
        );

        for len in 0..heart.len() {
            assert_eq!(
                parse_osserialize_descriptor(&heart[..len]),
                None,
                "len={len}"
            );
        }

        let pkt = build_descriptor_packet(1, 3, &[(21, &motion), (31, &heart)]);
        let parsed = parse(&pkt).unwrap().unwrap();
        assert_eq!(
            parsed.descriptors,
            vec![
                AnnouncedService {
                    service: 21,
                    kind: SensorKind::Motion
                },
                AnnouncedService {
                    service: 31,
                    kind: SensorKind::HeartRate
                },
            ]
        );
    }

    #[test]
    fn parses_heart_rate_samples_and_rejects_bad_tails_or_bounds() {
        for tail in HEART_TAILS {
            let mut payload = [0_u8; 18];
            payload[1] = 72;
            payload[2] = 0xc0;
            payload[15..18].copy_from_slice(&tail);
            assert_eq!(
                HeartRateSample::parse(&payload),
                Some(HeartRateSample {
                    bpm: 72,
                    confidence: 0xc0
                })
            );

            let pkt = build_command_packet(3, 3, SERVICE_HEARTRATE, &payload);
            let parsed = parse(&pkt).unwrap().unwrap();
            assert_eq!(parsed.commands[0].service, SERVICE_HEARTRATE);
        }

        let mut low_bpm = [0_u8; 18];
        low_bpm[1] = 29;
        low_bpm[2] = 0xff;
        low_bpm[15] = 0x20;
        assert_eq!(HeartRateSample::parse(&low_bpm), None);

        let mut low_conf = [0_u8; 18];
        low_conf[1] = 75;
        low_conf[2] = 0x7f;
        low_conf[15] = 0x20;
        assert_eq!(HeartRateSample::parse(&low_conf), None);

        let mut bad_tail = [0_u8; 18];
        bad_tail[1] = 75;
        bad_tail[2] = 0x90;
        bad_tail[15] = 0x30;
        assert_eq!(HeartRateSample::parse(&bad_tail), None);
        assert_eq!(HeartRateSample::parse(&bad_tail[..17]), None);
    }

    #[test]
    fn parses_motion_samples_and_computes_relative_orientation() {
        let mut payload = vec![0_u8; 9 + 47];
        payload[9] = 4;
        payload[9 + 11..9 + 13].copy_from_slice(&4000_i16.to_le_bytes());
        payload[9 + 13..9 + 15].copy_from_slice(&(-2000_i16).to_le_bytes());
        payload[9 + 15..9 + 17].copy_from_slice(&1000_i16.to_le_bytes());
        payload[9 + 45..9 + 47].copy_from_slice(&7_u16.to_le_bytes());

        let first = MotionSample::parse(&payload).unwrap();
        assert_eq!(first.sequence, 7);
        let (reference, zero) = first.relative_orientation(None).unwrap();
        assert_eq!(
            zero,
            Orientation {
                pitch: 0,
                yaw: 0,
                roll: 0
            }
        );

        let mut moved_payload = payload.clone();
        moved_payload[9 + 15..9 + 17].copy_from_slice(&(-6000_i16).to_le_bytes());
        let moved = MotionSample::parse(&moved_payload).unwrap();
        let (_, angles) = moved.relative_orientation(Some(reference)).unwrap();
        assert_ne!(
            angles,
            Orientation {
                pitch: 0,
                yaw: 0,
                roll: 0
            }
        );

        // Dropped frame is ignored.
        payload[9 + 1] = 0x80;
        assert_eq!(MotionSample::parse(&payload), None);
    }

    fn decode_hex(text: &str) -> Vec<u8> {
        text.as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn parses_real_airpods_pro_3_descriptors_hr_and_motion() {
        let devmotion6_desc = decode_hex(
            "d30000000d0000810800000956656e646f72494440000004ac05000000000000020000094252020040000004\
             01000000000000000a0000094c6f636174696f6e494402004000000402000000000000001000000941636365\
             73736f7279536572766963650a0000096465766d6f74696f6e3602000d0000094d61785265706f727453697a\
             6501000040000004bf000000000000000a00000950726f745570646174650200400000040100000000000000\
             0c00000953657269616c4e756d62657212000009303030303030303030303030303030303030020004000009\
             4346472314000009423738382f4d5052522f4250354d314c2f2a2f2a0f00000950726f746563746564416363\
             657373030100000b130000095072696d61727956656e646f7255736167657303400000040d000cff00000000\
             0e0000095265706f7274506f6f6c53697a650200400000040200000000000000110000094832485472616e73\
             666f726d6174696f6e0100000800000acc50d614c552af32100000095265706f727444657363726970746f72\
             6000008a060cff0911a1010600ff0923a10085010615ff0904950175408102060cff090d76b0058102850209\
             0e8102c0850105200a0e037520b10285020a1b03b1020615ff0a01008503b102850405200a1a03b10285ff06\
             15ff0a2000750895e0b102c0",
        );
        let hr_desc = decode_hex(
            "d3000000070000810d0000094d61785265706f727453697a650100004000000459020000000000000a000009\
             4c6f636174696f6e494402004000000402000000000000001000000948656172745261746553657276696365\
             090000094865617274526174650100000800000956656e646f72494440000004ac050000000000001b000009\
             48494453657276696365416363657373456e7469746c656d656e74031e000009636f6d2e6170706c652e6869\
             642e6865617274726174652d61636365737302001a000009484944446576696365416363657373456e746974\
             6c656d656e7402001e000009636f6d2e6170706c652e6869642e6865617274726174652d61636365737302\
             00100000095265706f727444657363726970746f727e00008a05200916a10185010a0e031427ffffff7f7520\
             9501b1020ab80426ff007508950181020615ff0a200195017508810226ff7f0615ff0a2101950175108102\
             75089501150125021a04012a050181000600ff0923a1001500240615ff0904950875088102060aff09129504\
             750881028502060aff091396580275088102c0c00200",
        );
        assert_eq!(
            parse_osserialize_descriptor(&devmotion6_desc),
            Some(SensorKind::Motion)
        );
        assert_eq!(
            parse_osserialize_descriptor(&hr_desc),
            Some(SensorKind::HeartRate)
        );

        let hr_warmup = decode_hex("01a91400000178aa08dfaf04000001108281");
        let hr_locked = decode_hex("0145b0040002f0653a9f8504000000100000");
        assert_eq!(HeartRateSample::parse(&hr_warmup), None);
        assert_eq!(
            HeartRateSample::parse(&hr_locked),
            Some(HeartRateSample {
                bpm: 69,
                confidence: 0xb0,
            })
        );

        let m_zero = decode_hex(
            "0160a6d850a3040000030042b1af2d1000000000000000000000000000000000621003260d090000000000000000000000003980a738d0070000",
        );
        let m_moved = decode_hex(
            "0170d6cd5ca30400000300435bbf30100000000081f8c2962d00fafffbff0500508403260d09f9ff000004003ffc41007001580b8238f8070000",
        );
        let s_zero = MotionSample::parse(&m_zero).unwrap();
        assert_eq!(s_zero.relative_orientation(None), None);
        let s_moved = MotionSample::parse(&m_moved).unwrap();
        let (reference, zero) = s_moved.relative_orientation(None).unwrap();
        assert_eq!(
            zero,
            Orientation {
                pitch: 0,
                yaw: 0,
                roll: 0,
            }
        );
        let s_shifted = MotionSample {
            quaternion: [
                reference[0].saturating_add(4000),
                reference[1],
                reference[2],
            ],
            sequence: s_moved.sequence.saturating_add(1),
        };
        let (_, angles) = s_shifted.relative_orientation(Some(reference)).unwrap();
        assert_ne!(
            angles,
            Orientation {
                pitch: 0,
                yaw: 0,
                roll: 0,
            }
        );
    }

    #[test]
    fn parses_multiple_sensor_commands_in_one_packet() {
        let hr_payload = decode_hex("0164c3060002300dce4ca606000000100000");
        let motion_payload = decode_hex(
            "019876dc53a60600000304831b04850c00000000435bbf30100000000081f8c2962d00fafffbff0500508403260d09f9ff000004003ffc41007001",
        );

        let mut cmd_hr = Vec::new();
        write_varint_field(&mut cmd_hr, 1, u64::from(SERVICE_HEARTRATE_V2));
        write_len_delimited(&mut cmd_hr, 3, &hr_payload);

        let mut cmd_motion = Vec::new();
        write_varint_field(&mut cmd_motion, 1, u64::from(SERVICE_DEVMOTION6));
        write_len_delimited(&mut cmd_motion, 3, &motion_payload);

        let mut proto = Vec::new();
        write_varint_field(&mut proto, 1, 99);
        write_varint_field(&mut proto, 2, 1);
        write_len_delimited(&mut proto, 7, &cmd_hr);
        write_len_delimited(&mut proto, 7, &cmd_motion);

        let pkt = encode_sensor_data_wx(&proto);
        let parsed = parse(&pkt).unwrap().unwrap();
        assert_eq!(parsed.commands.len(), 2);
        assert_eq!(parsed.commands[0].service, SERVICE_HEARTRATE_V2);
        assert_eq!(parsed.commands[1].service, SERVICE_DEVMOTION6);
        assert_eq!(
            HeartRateSample::parse(&parsed.commands[0].payload),
            Some(HeartRateSample {
                bpm: 100,
                confidence: 0xc3,
            })
        );
    }
}
