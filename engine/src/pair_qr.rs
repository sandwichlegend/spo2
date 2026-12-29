//! A pairing code as a QR code that an iPhone's camera opens in SpO2. The apps compile this file too.

use qrcodegen::{QrCode, QrCodeEcc};

/// The light squares a camera needs around a QR code.
pub const MARGIN: i32 = 4;

/// Holds the code as a link: `spo2-pair://` in place of `spo2-pair/`.
pub fn qr(code: &str) -> Option<QrCode> { QrCode::encode_text(&code.replacen('/', "://", 1), QrCodeEcc::Low).ok() }
