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

#[derive(Debug, PartialEq)]
pub enum Sensor {
    Cpu,
    Gpu,
}

/// Which die a temperature key measures. `Tp` and `Te` are performance and efficiency core sensors
/// and `Tg` the GPU's, from the M1 on.
pub fn sensor_of(key: Code) -> Option<Sensor> {
    match key.to_be_bytes() {
        [b'T', b'p' | b'e', ..] => Some(Sensor::Cpu),
        [b'T', b'g', ..] => Some(Sensor::Gpu),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_sort_into_cpu_and_gpu_sensors() {
        assert_eq!([b"Tp05", b"Te0c"].map(|k| sensor_of(code(k))), [Some(Sensor::Cpu), Some(Sensor::Cpu)]);
        assert_eq!(sensor_of(code(b"Tg0a")), Some(Sensor::Gpu));
        assert_eq!([b"TW0P", b"Fp05"].map(|k| sensor_of(code(k))), [None, None]);
    }
}
