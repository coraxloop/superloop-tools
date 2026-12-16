// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Torrust project contributors

//! Generic bounded publication for an observation control record.

use serde::Serialize;
use std::io;

/// Maximum encoded observation control line, including its newline.
pub const MAX_OBSERVATION_LINE: usize = 1_048_576;

/// Encode a complete bounded observation line before writing any byte.
///
/// # Errors
/// Returns encoding, size or writer errors without repairing a partial write.
pub fn write_observation_line<W: io::Write, T: Serialize>(
    writer: &mut W,
    envelope: &T,
) -> io::Result<()> {
    let json = serde_json::to_string(envelope)?;
    if json.len().saturating_add(1) > MAX_OBSERVATION_LINE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "observation line exceeds bound",
        ));
    }
    super::write_prepared_json_line(writer, &json)
}

/// Publish a complete bounded observation line through the locked stderr writer.
///
/// # Errors
/// Returns encoding, size or stderr write errors.
pub fn emit_observation_line<T: Serialize>(envelope: &T) -> io::Result<()> {
    let mut writer = super::LockedStderrWriter::new();
    write_observation_line(&mut writer, envelope)
}
