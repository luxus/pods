//! The uplink markers: the two packets by which the pods say whether the uplink runs.

use crate::addr::BdAddr;
use crate::error::HEADER_LEN;
use crate::packet::opcode_of;

/// The state marker: 13 bytes, of which only the last is read.
pub const STATE_OPCODE: u16 = 0x000e;
/// The session marker: 10 bytes, all of them fixed but the last.
pub const SESSION_OPCODE: u16 = 0x0055;
pub const AUDIO_SOURCE_CALL: u8 = 0x01;
const STATE_STOPPED: u8 = 0x02;
const STATE_RUNNING: u8 = 0x22;
const SESSION_STOPPED: [u8; 4] = [0x01, 0x01, 0x00, 0x19];
const SESSION_RUNNING: [u8; 4] = [0x01, 0x01, 0x00, 0x32];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UplinkState {
    Stopped,
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSource {
    pub peer: BdAddr,
    pub kind: u8,
}

impl AudioSource {
    #[must_use]
    pub const fn is_call(self) -> bool {
        self.kind == AUDIO_SOURCE_CALL
    }

    #[must_use]
    pub fn is_zero(self) -> bool {
        self.peer == BdAddr::from([0; 6])
    }
}

/// Sample input: `04 00 04 00 0e 00`, six wire-order peer octets, then `kind` (`0x01` when another host is on a call).
#[must_use]
pub fn audio_source(sdu: &[u8]) -> Option<AudioSource> {
    if opcode_of(sdu) != Some(STATE_OPCODE) {
        return None;
    }
    let body = sdu.get(HEADER_LEN..)?;
    let (&kind, wire) = body.split_last()?;
    let mut octets: [u8; 6] = wire.try_into().ok()?;
    octets.reverse();
    Some(AudioSource {
        peer: BdAddr::from(octets),
        kind,
    })
}

/// Sample input: `04 00 04 00 0e 00`, six bytes that are never read, then `22`, running; or `04 00 04 00 55 00 01 01 00 19`, stopped.
#[must_use]
pub fn parse(sdu: &[u8]) -> Option<UplinkState> {
    let opcode = opcode_of(sdu)?;
    let body = sdu.get(HEADER_LEN..)?;
    match (opcode, body) {
        (STATE_OPCODE, [_, _, _, _, _, _, STATE_STOPPED]) => Some(UplinkState::Stopped),
        (STATE_OPCODE, [_, _, _, _, _, _, STATE_RUNNING]) => Some(UplinkState::Running),
        (SESSION_OPCODE, body) if body == SESSION_STOPPED => Some(UplinkState::Stopped),
        (SESSION_OPCODE, body) if body == SESSION_RUNNING => Some(UplinkState::Running),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
