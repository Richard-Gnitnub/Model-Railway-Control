use serde::Serialize;

use crate::{passing_loop::PointPosition, shunting::Direction};

const MAX_FRAME_BODY: usize = 256;
const MAX_DCC_ADDRESS: u16 = 10_239;
const MAX_DEVICE_ID: u16 = 32_767;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    QueryStatus,
    QuerySensors,
    QuerySupervisedStatus,
    SetSpeed {
        address: u16,
        step: u8,
        direction: Direction,
    },
    SetTurnout {
        id: u16,
        position: PointPosition,
    },
    EmergencyStop,
}

/// Responses and unsolicited broadcasts from the command station.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StationEvent {
    StatusHeader {
        body: String,
    },
    SlotCount {
        count: u16,
    },
    Sensor {
        id: u16,
        active: bool,
    },
    TurnoutReported {
        id: u16,
        position: PointPosition,
    },
    CabReported {
        address: u16,
        speed_byte: u8,
        direction: Direction,
    },
    PowerReported {
        on: bool,
        track: Option<char>,
    },
    StationOk,
    StationError,
    Other {
        body: String,
    },
}

pub(super) fn encode(command: Command) -> Result<String, String> {
    match command {
        Command::QueryStatus => Ok("<s>".into()),
        Command::QuerySensors => Ok("<Q>".into()),
        Command::QuerySupervisedStatus => Ok("<s><#>".into()),
        Command::SetSpeed {
            address,
            step,
            direction,
        } => {
            if !(1..=MAX_DCC_ADDRESS).contains(&address) || step > 126 {
                return Err(
                    "DCC-EX cab requires an address in 1..=10239 and a step in 0..=126".into(),
                );
            }
            let direction = u8::from(direction == Direction::Forward);
            Ok(format!("<t {address} {step} {direction}>"))
        }
        Command::SetTurnout { id, position } => {
            if id > MAX_DEVICE_ID {
                return Err("DCC-EX turnout ID must be in 0..=32767".into());
            }
            let position = u8::from(position == PointPosition::Reverse);
            Ok(format!("<T {id} {position}>"))
        }
        Command::EmergencyStop => Ok("<!>".into()),
    }
}

#[derive(Default)]
pub(super) struct Decoder {
    body: Option<String>,
}

impl Decoder {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<Vec<StationEvent>, String> {
        let mut events = Vec::new();
        for &byte in bytes {
            let Some(body) = self.body.as_mut() else {
                if byte == b'<' {
                    self.body = Some(String::new());
                }
                continue;
            };

            match byte {
                b'<' => return Err("nested DCC-EX frame".into()),
                b'>' => {
                    let body = self.body.take().expect("frame is open");
                    events.push(parse_event(body)?);
                }
                b' '..=b'~' if body.len() < MAX_FRAME_BODY => body.push(char::from(byte)),
                b' '..=b'~' => return Err("oversized DCC-EX frame".into()),
                _ => return Err("non-printable byte in DCC-EX frame".into()),
            }
        }
        Ok(events)
    }

    pub(super) fn is_partial(&self) -> bool {
        self.body.is_some()
    }
}

fn parse_event(body: String) -> Result<StationEvent, String> {
    // A native opcode immediately follows '<'. Unknown opcodes are retained for diagnostics.
    if body.starts_with(' ') || body.is_empty() {
        return Ok(StationEvent::Other { body });
    }
    if body.starts_with("iDCC-EX V-") {
        return Ok(StationEvent::StatusHeader { body });
    }
    let words: Vec<_> = body.split_ascii_whitespace().collect();
    match words.as_slice() {
        ["#", count] => Ok(StationEvent::SlotCount {
            count: unsigned_decimal(count).ok_or("invalid DCC-EX slot count")?,
        }),
        ["Q", _, _, _] => Ok(StationEvent::Other { body }),
        [kind @ ("Q" | "q"), id] => Ok(StationEvent::Sensor {
            id: device_id(id, "sensor")?,
            active: *kind == "Q",
        }),
        ["H", id, state] => Ok(StationEvent::TurnoutReported {
            id: device_id(id, "turnout")?,
            position: match *state {
                "0" => PointPosition::Normal,
                "1" => PointPosition::Reverse,
                _ => return Err("invalid DCC-EX turnout report position".into()),
            },
        }),
        ["H", _, "DCC" | "LCN" | "SERVO" | "VPIN", _, ..] => Ok(StationEvent::Other { body }),
        ["l", address, "-1", "128", "0"]
            if unsigned_decimal::<u16>(address)
                .is_some_and(|address| address <= MAX_DCC_ADDRESS) =>
        {
            Ok(StationEvent::Other { body })
        }
        ["l", address, register, speed_byte, functions] => {
            let address = unsigned_decimal::<u16>(address)
                .filter(|address| (1..=MAX_DCC_ADDRESS).contains(address))
                .ok_or("invalid DCC-EX cab report address")?;
            let speed_byte =
                unsigned_decimal::<u8>(speed_byte).ok_or("invalid DCC-EX cab report speed byte")?;
            let signed_functions = functions.starts_with('-') && functions.parse::<i32>().is_ok();
            if unsigned_decimal::<u8>(register).is_none()
                || (unsigned_decimal::<u32>(functions).is_none() && !signed_functions)
            {
                return Err("invalid DCC-EX cab report metadata".into());
            }
            let direction = if speed_byte & 0x80 == 0 {
                Direction::Reverse
            } else {
                Direction::Forward
            };
            Ok(StationEvent::CabReported {
                address,
                speed_byte,
                direction,
            })
        }
        [power @ ("p0" | "p1")] => Ok(StationEvent::PowerReported {
            on: *power == "p1",
            track: None,
        }),
        ["p0" | "p1", "MAIN" | "PROG" | "JOIN"] => Ok(StationEvent::Other { body }),
        [power @ ("p0" | "p1"), track] => match track.as_bytes() {
            [letter @ b'A'..=b'H'] => Ok(StationEvent::PowerReported {
                on: *power == "p1",
                track: Some(char::from(*letter)),
            }),
            _ => Err("invalid DCC-EX power report track".into()),
        },
        ["O"] => Ok(StationEvent::StationOk),
        ["X"] => Ok(StationEvent::StationError),
        ["#" | "Q" | "q" | "H" | "l" | "p0" | "p1" | "O" | "X", ..] => {
            Err("invalid DCC-EX report shape".into())
        }
        _ => Ok(StationEvent::Other { body }),
    }
}

fn unsigned_decimal<T: std::str::FromStr>(value: &str) -> Option<T> {
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}

fn device_id(value: &str, device: &str) -> Result<u16, String> {
    unsigned_decimal::<u16>(value)
        .filter(|id| *id <= MAX_DEVICE_ID)
        .ok_or_else(|| format!("invalid DCC-EX {device} ID"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supervised_status_has_native_boundaries_and_retains_firmware_details() {
        assert_eq!(encode(Command::QuerySupervisedStatus).unwrap(), "<s><#>");
        let banner = "iDCC-EX V-5.6.6 / ESP32 / EXCSB1 G-example";
        let reply = format!("<{banner}><p1 A><Q 9><# 0>");
        let mut decoder = Decoder::default();
        assert_eq!(
            decoder.push(reply.as_bytes()).unwrap(),
            [
                StationEvent::StatusHeader {
                    body: banner.into()
                },
                StationEvent::PowerReported {
                    on: true,
                    track: Some('A')
                },
                StationEvent::Sensor {
                    id: 9,
                    active: true
                },
                StationEvent::SlotCount { count: 0 },
            ]
        );
        assert!(decoder.push(b"<# -1>").is_err());
    }

    #[test]
    fn decodes_fragments_and_separates_reports_from_definitions() {
        let mut decoder = Decoder::default();
        assert!(decoder.push(b"other protocol\r\n<Q 1").unwrap().is_empty());
        assert!(decoder.is_partial());
        assert_eq!(
            decoder
                .push(b"2><Q 12 4 1><p1 MAIN><p0 A><l 0 -1 128 0><l 3 -1 128 0><l 3 0 131 0>")
                .unwrap(),
            [
                StationEvent::Sensor {
                    id: 12,
                    active: true,
                },
                StationEvent::Other {
                    body: "Q 12 4 1".into(),
                },
                StationEvent::Other {
                    body: "p1 MAIN".into(),
                },
                StationEvent::PowerReported {
                    on: false,
                    track: Some('A'),
                },
                StationEvent::Other {
                    body: "l 0 -1 128 0".into(),
                },
                StationEvent::Other {
                    body: "l 3 -1 128 0".into(),
                },
                StationEvent::CabReported {
                    address: 3,
                    speed_byte: 131,
                    direction: Direction::Forward,
                },
            ]
        );
        assert!(!decoder.is_partial());
    }

    #[test]
    fn rejects_invalid_and_oversized_frames() {
        for invalid in [
            &b"<Q <q 4>"[..],
            b"<Q -1>",
            b"<Q 32768>",
            b"<q +12>",
            b"<Q 12\n>",
            b"<H 12 2>",
            b"<l 10240 0 128 0>",
            b"<p0 M>",
        ] {
            assert!(Decoder::default().push(invalid).is_err(), "{invalid:?}");
        }

        let mut decoder = Decoder::default();
        decoder.push(b"<").unwrap();
        decoder.push(&[b'a'; MAX_FRAME_BODY]).unwrap();
        assert!(decoder.push(b"a").is_err());
    }

    #[test]
    fn encodes_only_supported_command_fields() {
        assert_eq!(encode(Command::QueryStatus).unwrap(), "<s>");
        assert_eq!(encode(Command::QuerySensors).unwrap(), "<Q>");
        assert_eq!(encode(Command::EmergencyStop).unwrap(), "<!>");
        assert_eq!(
            encode(Command::SetSpeed {
                address: MAX_DCC_ADDRESS,
                step: 126,
                direction: Direction::Reverse,
            })
            .unwrap(),
            "<t 10239 126 0>"
        );
        for (address, step) in [(0, 1), (10_240, 1), (17, 127)] {
            assert!(
                encode(Command::SetSpeed {
                    address,
                    step,
                    direction: Direction::Forward,
                })
                .is_err()
            );
        }
        assert!(
            encode(Command::SetTurnout {
                id: 32_768,
                position: PointPosition::Normal,
            })
            .is_err()
        );
        assert_eq!(
            encode(Command::SetTurnout {
                id: 21,
                position: PointPosition::Reverse,
            })
            .unwrap(),
            "<T 21 1>"
        );
    }
}
