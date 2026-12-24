//! The System Management Controller: temperatures, fans and the whole Mac's power. Its driver isn't
//! documented, so a Mac that answers differently gives no readings.

use super::apple::Entry;

/// A key or type: four letters, the first in the highest byte.
pub type Code = u32;

pub const fn code(name: &[u8; 4]) -> Code { u32::from_be_bytes(*name) }

unsafe extern "C" {
    static mach_task_self_: u32;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connection: *mut u32) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOConnectCallStructMethod(
        connection: u32, selector: u32, input: *const Call, in_size: usize, output: *mut Call, out_size: *mut usize,
    ) -> i32;
}

/// The driver's `SMCParamStruct`, whose size it checks.
#[repr(C)]
#[derive(Default)]
struct Call {
    key: u32,
    version: [u8; 8],
    limits: [u32; 4],
    size: u32,
    kind: u32,
    attributes: [u8; 4],
    result: u8,
    status: u8,
    command: u8,
    index: u32,
    bytes: [u8; 32],
}

const _: () = assert!(size_of::<Call>() == 80);

const READ: u8 = 5;
const KEY_AT: u8 = 8;
const KEY_INFO: u8 = 9;

pub struct Smc(u32);

impl Drop for Smc {
    // SAFETY: the connection is open, and closed once.
    fn drop(&mut self) { let _ = unsafe { IOServiceClose(self.0) }; }
}

impl Smc {
    pub fn open() -> Option<Self> {
        let service = Entry::services(c"AppleSMC").next()?;
        let mut connection = 0;
        // SAFETY: the service is live, and the connection is ours.
        let failed = unsafe { IOServiceOpen(service.port(), mach_task_self_, 0, &mut connection) };
        (failed == 0).then_some(Self(connection))
    }

    fn call(&self, input: &Call) -> Option<Call> {
        let (mut output, mut size) = (Call::default(), size_of::<Call>());
        // SAFETY: both structs are live and of the size given.
        let failed = unsafe { IOConnectCallStructMethod(self.0, 2, input, size_of::<Call>(), &mut output, &mut size) };
        (failed == 0 && output.result == 0).then_some(output)
    }

    /// Every key there is.
    pub fn keys(&self) -> impl Iterator<Item = Code> {
        let key = |index| self.call(&Call { command: KEY_AT, index, ..Call::default() });
        (0..8192).map_while(move |i| key(i).map(|c| c.key).filter(|&k| k != 0))
    }

    /// A sensor's value, or NaN. Apple Silicon answers sensors as floats and counts as bytes.
    pub fn read(&self, key: Code) -> f32 {
        const FLOAT: Code = code(b"flt ");
        const BYTE: Code = code(b"ui8 ");
        let info = self.call(&Call { key, command: KEY_INFO, ..Call::default() });
        let value = info.and_then(|i| Some((i.kind, self.call(&Call { key, command: READ, size: i.size, ..Call::default() })?)));
        match value {
            Some((FLOAT, Call { bytes: [a, b, c, d, ..], .. })) => f32::from_le_bytes([a, b, c, d]),
            Some((BYTE, call)) => call.bytes[0].into(),
            _ => f32::NAN,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sensor {
    PCores = 0,
    ECores = 1,
    Gpu = 2,
    Ssd = 3,
    Battery = 4,
    Wifi = 5,
}

impl Sensor {
    pub const ALL: [Self; 6] = [Self::PCores, Self::ECores, Self::Gpu, Self::Ssd, Self::Battery, Self::Wifi];

    pub const fn name(self) -> &'static str {
        match self {
            Self::PCores => "P cores",
            Self::ECores => "E cores",
            Self::Gpu => "GPU",
            Self::Ssd => "SSD",
            Self::Battery => "Battery",
            Self::Wifi => "Wi-Fi",
        }
    }
}

/// Which part of the Mac a temperature key measures, from Apple Silicon's SMC prefixes.
pub fn sensor_of(key: Code) -> Option<Sensor> {
    match key.to_be_bytes() {
        [b'T', b'p', ..] => Some(Sensor::PCores),
        [b'T', b'e', ..] => Some(Sensor::ECores),
        [b'T', b'g', ..] => Some(Sensor::Gpu),
        [b'T', b'H', ..] => Some(Sensor::Ssd),
        [b'T', b'B', ..] => Some(Sensor::Battery),
        [b'T', b'W', ..] => Some(Sensor::Wifi),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_sort_into_sensor_groups() {
        let cases = [
            (b"Tp05", Some(Sensor::PCores)),
            (b"Te0c", Some(Sensor::ECores)),
            (b"Tg0a", Some(Sensor::Gpu)),
            (b"TH0a", Some(Sensor::Ssd)),
            (b"TB1T", Some(Sensor::Battery)),
            (b"TW0P", Some(Sensor::Wifi)),
            (b"Ts0P", None),
            (b"Fp05", None),
        ];
        for (key, want) in cases {
            assert_eq!(sensor_of(code(key)), want);
        }
    }
}
