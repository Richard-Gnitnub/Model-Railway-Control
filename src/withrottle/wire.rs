use std::fmt;

// WiThrottle 2.0: https://www.jmri.org/help/en/package/jmri/jmrit/withrottle/Protocol.shtml
const DIVIDER: &str = "<;>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Address {
    pub kind: char,
    pub number: u16,
}

impl Address {
    pub(super) fn parse(value: &str) -> Result<Self, &'static str> {
        let (kind, number) = value
            .split_at_checked(1)
            .ok_or("Invalid locomotive address")?;
        let number = decimal(number).ok_or("Invalid locomotive address")?;
        match (kind, number) {
            ("S", 1..=127) => Ok(Self { kind: 'S', number }),
            ("L", 1..=10239) => Ok(Self { kind: 'L', number }),
            _ => Err("Invalid locomotive address"),
        }
    }
}

impl fmt::Display for Address {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}{}", self.kind, self.number)
    }
}

pub(super) enum Message<'a> {
    Identify,
    Heartbeat,
    Quit,
    Roster,
    PowerStatus,
    Throttle {
        slot: char,
        address: Option<Address>,
        command: Result<ThrottleCommand<'a>, (&'static str, &'static str)>,
    },
}

pub(super) enum ThrottleCommand<'a> {
    Acquire(AcquireTarget<'a>),
    Release,
    Speed(u8),
    Direction(bool),
    EmergencyStop,
    QuerySpeed,
    QueryDirection,
    SpeedMode,
}

pub(super) enum AcquireTarget<'a> {
    Address(Address),
    Name(&'a str),
}

pub(super) fn parse(line: &str) -> Result<Message<'_>, &'static str> {
    if line.chars().any(char::is_control) {
        return Err("Invalid control character");
    }
    match line {
        "Q" => Ok(Message::Quit),
        "*" | "*+" => Ok(Message::Heartbeat),
        "*-" => Err("Heartbeat monitoring is required"),
        "RL" | "R" => Ok(Message::Roster),
        "PPA" => Ok(Message::PowerStatus),
        _ if line.starts_with("HU") || line.starts_with('N') => Ok(Message::Identify),
        _ if line.starts_with('M') => parse_throttle(line),
        _ => Err("Unsupported WiThrottle command"),
    }
}

fn parse_throttle(line: &str) -> Result<Message<'_>, &'static str> {
    let (header, value) = line.split_once(DIVIDER).ok_or("Missing <;> delimiter")?;
    let (prefix, address) = header
        .split_at_checked(3)
        .ok_or("Invalid throttle header")?;
    let [b'M', slot, action] = prefix.as_bytes() else {
        return Err("Invalid throttle header");
    };
    let slot = match slot {
        b'0'..=b'9' => char::from(*slot),
        b'T' => '0',
        b'S' => '1',
        b'G' => '2',
        _ => return Err("Invalid throttle slot"),
    };
    let address = if address == "*" {
        None
    } else {
        Some(Address::parse(address)?)
    };
    Ok(Message::Throttle {
        slot,
        address,
        command: parse_command(*action, address, value),
    })
}

// A rejected value must not discard the validated slot and address.
fn parse_command(
    action: u8,
    address: Option<Address>,
    value: &str,
) -> Result<ThrottleCommand<'_>, (&'static str, &'static str)> {
    let command = match action {
        b'+' => {
            let key = address.ok_or(("acquire", "Select a locomotive address first"))?;
            if let Some(name) = value.strip_prefix('E') {
                if name.is_empty() {
                    return Err(("acquire", "Missing roster name"));
                }
                ThrottleCommand::Acquire(AcquireTarget::Name(name))
            } else {
                let target = Address::parse(value).map_err(|reason| ("acquire", reason))?;
                if target != key {
                    return Err(("acquire", "Selection does not match address"));
                }
                ThrottleCommand::Acquire(AcquireTarget::Address(target))
            }
        }
        b'-' if matches!(value, "" | "r" | "d") => ThrottleCommand::Release,
        b'A' => match value {
            "r" | "d" | "Q" => ThrottleCommand::Release,
            // Stock Engine Driver 2.44.237 sends V-1 for a throttle emergency stop.
            "X" | "V-1" => ThrottleCommand::EmergencyStop,
            "I" => ThrottleCommand::Speed(0),
            "qV" => ThrottleCommand::QuerySpeed,
            "qR" => ThrottleCommand::QueryDirection,
            "R0" => ThrottleCommand::Direction(false),
            "R1" => ThrottleCommand::Direction(true),
            "s1" => ThrottleCommand::SpeedMode,
            _ if value.starts_with('V') => {
                let speed = decimal(&value[1..]).ok_or(("speed", "Invalid speed step"))?;
                if speed > 126 {
                    return Err(("speed", "Speed step outside 0 to 126"));
                }
                ThrottleCommand::Speed(speed as u8)
            }
            _ => {
                let tag = if value.starts_with('R') {
                    "direction"
                } else {
                    "unknown"
                };
                return Err((tag, "Unsupported throttle action"));
            }
        },
        b'-' => return Err(("release", "Unsupported throttle command")),
        _ => return Err(("unknown", "Unsupported throttle command")),
    };
    Ok(command)
}

fn decimal(value: &str) -> Option<u16> {
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}
