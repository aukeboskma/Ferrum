//! S7Comm read/write job encoding and decoding.
//!
//! The connection handshake (COTP connect + PDU negotiation) is done by the
//! `snap7-client` crate. The read/write jobs are encoded here because Skipper
//! needs things that crate's high-level API does not offer:
//!
//! * a per-item result, so one bad address does not fail a whole poll cycle;
//! * real bit writes (transport size BIT with a bit address), so writing a
//!   command bit never overwrites the other 7 bits the PLC may change meanwhile;
//! * the request/response sizes the read planner needs to fill each PDU.

use crate::address::Area;
use bytes::{BufMut, Bytes, BytesMut};
use thiserror::Error;

pub const FUNC_READ_VAR: u8 = 0x04;
pub const FUNC_WRITE_VAR: u8 = 0x05;

/// Maximum items in one read or write job; a Siemens limit.
pub const MAX_ITEMS_PER_PDU: usize = 20;
/// Job header (10) + function + item count.
pub const REQUEST_OVERHEAD: usize = 12;
/// Ack-data header (12) + function + item count.
pub const RESPONSE_OVERHEAD: usize = 14;
/// One address specification in a request.
pub const ADDRESS_ITEM_LEN: usize = 12;
/// Return code + transport size + length in front of each data item.
pub const DATA_ITEM_HEADER: usize = 4;

/// Transport size codes in the address part of a request.
mod ts {
    pub const BIT: u8 = 0x01;
    pub const BYTE: u8 = 0x02;
    pub const COUNTER: u8 = 0x1C;
    pub const TIMER: u8 = 0x1D;
}

/// Transport size codes in the data part.
mod dts {
    pub const BIT: u8 = 0x03;
    pub const BYTE_WORD_DWORD: u8 = 0x04;
    pub const INTEGER: u8 = 0x05;
    pub const REAL: u8 = 0x07;
    pub const OCTET_STRING: u8 = 0x09;
}

/// One contiguous range to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadItem {
    pub area: Area,
    pub db: u16,
    /// Byte offset, or first element for timers/counters.
    pub start: u32,
    /// Bytes, or number of elements for timers/counters.
    pub len: u16,
}

impl ReadItem {
    /// Bytes this item occupies in the response, including its header and pad byte.
    pub fn response_size(&self) -> usize {
        let data = if self.area.is_element_addressed() {
            usize::from(self.len) * 2
        } else {
            usize::from(self.len)
        };
        DATA_ITEM_HEADER + data + data % 2
    }
}

/// What to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteData {
    /// One bit, written with transport size BIT. The PLC changes only that bit.
    Bit { bit: u8, value: bool },
    /// Raw bytes (or 2 bytes per element for timers/counters).
    Bytes(Bytes),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteItem {
    pub area: Area,
    pub db: u16,
    pub start: u32,
    pub data: WriteData,
}

impl WriteItem {
    fn payload_len(&self) -> usize {
        match &self.data {
            WriteData::Bit { .. } => 1,
            WriteData::Bytes(b) => b.len(),
        }
    }

    /// Bytes this item adds to the request (address + data + pad).
    pub fn request_size(&self) -> usize {
        let n = self.payload_len();
        ADDRESS_ITEM_LEN + DATA_ITEM_HEADER + n + n % 2
    }
}

/// Error code returned by the PLC for a single item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ItemError {
    #[error("hardware fault")]
    HardwareFault,
    #[error("access to object not allowed")]
    AccessDenied,
    #[error("address out of range")]
    AddressOutOfRange,
    #[error("data type not supported")]
    DataTypeNotSupported,
    #[error("data type inconsistent")]
    DataTypeInconsistent,
    #[error("object does not exist (e.g. DB not loaded)")]
    ObjectDoesNotExist,
    #[error("PLC item error 0x{0:02X}")]
    Other(u8),
    #[error("response did not contain this item")]
    Missing,
}

impl ItemError {
    pub fn from_code(code: u8) -> Self {
        match code {
            0x01 => ItemError::HardwareFault,
            0x03 => ItemError::AccessDenied,
            0x05 => ItemError::AddressOutOfRange,
            0x06 => ItemError::DataTypeNotSupported,
            0x07 => ItemError::DataTypeInconsistent,
            0x0A => ItemError::ObjectDoesNotExist,
            c => ItemError::Other(c),
        }
    }
}

/// A malformed response. Always fatal for the connection: framing can no longer be trusted.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FrameError {
    #[error("response too short")]
    Short,
    #[error("unexpected function code 0x{0:02X}")]
    Function(u8),
    #[error("item count mismatch: asked {asked}, got {got}")]
    Count { asked: usize, got: usize },
}

fn put_address(buf: &mut BytesMut, transport: u8, len: u16, db: u16, area: Area, addr: u32) {
    buf.put_u8(0x12); // variable specification
    buf.put_u8(0x0A); // length of the rest of this item
    buf.put_u8(0x10); // syntax id: S7ANY
    buf.put_u8(transport);
    buf.put_u16(len);
    buf.put_u16(db);
    buf.put_u8(area.code());
    buf.put_u8(((addr >> 16) & 0xFF) as u8);
    buf.put_u8(((addr >> 8) & 0xFF) as u8);
    buf.put_u8((addr & 0xFF) as u8);
}

fn item_address(area: Area, start: u32) -> (u8, u32) {
    match area {
        Area::Timer => (ts::TIMER, start),
        Area::Counter => (ts::COUNTER, start),
        _ => (ts::BYTE, start << 3),
    }
}

/// Parameter block of a read job.
pub fn encode_read(items: &[ReadItem]) -> Bytes {
    let mut buf = BytesMut::with_capacity(2 + items.len() * ADDRESS_ITEM_LEN);
    buf.put_u8(FUNC_READ_VAR);
    buf.put_u8(items.len() as u8);
    for it in items {
        let (transport, addr) = item_address(it.area, it.start);
        put_address(&mut buf, transport, it.len, it.db, it.area, addr);
    }
    buf.freeze()
}

/// Parameter and data block of a write job.
pub fn encode_write(items: &[WriteItem]) -> (Bytes, Bytes) {
    let mut param = BytesMut::with_capacity(2 + items.len() * ADDRESS_ITEM_LEN);
    let mut data = BytesMut::new();
    param.put_u8(FUNC_WRITE_VAR);
    param.put_u8(items.len() as u8);
    for (i, it) in items.iter().enumerate() {
        let last = i + 1 == items.len();
        match &it.data {
            WriteData::Bit { bit, value } => {
                put_address(
                    &mut param,
                    ts::BIT,
                    1,
                    it.db,
                    it.area,
                    (it.start << 3) | u32::from(bit & 7),
                );
                data.put_u8(0x00);
                data.put_u8(dts::BIT);
                data.put_u16(1); // length in bits
                data.put_u8(u8::from(*value));
                if !last {
                    data.put_u8(0x00);
                }
            }
            WriteData::Bytes(b) => {
                let (transport, addr) = item_address(it.area, it.start);
                let (len, dts_code, data_len) = if it.area.is_element_addressed() {
                    ((b.len() / 2) as u16, dts::OCTET_STRING, b.len() as u16)
                } else {
                    (b.len() as u16, dts::BYTE_WORD_DWORD, (b.len() * 8) as u16)
                };
                put_address(&mut param, transport, len, it.db, it.area, addr);
                data.put_u8(0x00);
                data.put_u8(dts_code);
                data.put_u16(data_len);
                data.put_slice(b);
                if b.len() % 2 == 1 && !last {
                    data.put_u8(0x00);
                }
            }
        }
    }
    (param.freeze(), data.freeze())
}

fn check_param(param: &[u8], func: u8, asked: usize) -> Result<(), FrameError> {
    if param.len() < 2 {
        return Err(FrameError::Short);
    }
    if param[0] != func {
        return Err(FrameError::Function(param[0]));
    }
    if usize::from(param[1]) != asked {
        return Err(FrameError::Count {
            asked,
            got: usize::from(param[1]),
        });
    }
    Ok(())
}

/// Decode the parameter and data blocks of a read response into one result per item.
pub fn decode_read(
    param: &[u8],
    data: &[u8],
    asked: usize,
) -> Result<Vec<Result<Bytes, ItemError>>, FrameError> {
    check_param(param, FUNC_READ_VAR, asked)?;
    let mut out = Vec::with_capacity(asked);
    let mut pos = 0usize;
    for i in 0..asked {
        if pos + DATA_ITEM_HEADER > data.len() {
            return Err(FrameError::Short);
        }
        let rc = data[pos];
        let transport = data[pos + 1];
        let raw_len = usize::from(u16::from_be_bytes([data[pos + 2], data[pos + 3]]));
        pos += DATA_ITEM_HEADER;
        if rc != 0xFF {
            out.push(Err(ItemError::from_code(rc)));
            continue;
        }
        let len = match transport {
            dts::BIT => raw_len.div_ceil(8),
            dts::BYTE_WORD_DWORD | dts::INTEGER => raw_len / 8,
            dts::REAL | dts::OCTET_STRING => raw_len,
            _ => raw_len,
        };
        if pos + len > data.len() {
            return Err(FrameError::Short);
        }
        out.push(Ok(Bytes::copy_from_slice(&data[pos..pos + len])));
        pos += len;
        if len % 2 == 1 && i + 1 < asked {
            pos += 1;
        }
    }
    Ok(out)
}

/// Decode a write response into one result per item.
pub fn decode_write(
    param: &[u8],
    data: &[u8],
    asked: usize,
) -> Result<Vec<Result<(), ItemError>>, FrameError> {
    check_param(param, FUNC_WRITE_VAR, asked)?;
    if data.len() < asked {
        return Err(FrameError::Short);
    }
    Ok(data[..asked]
        .iter()
        .map(|&rc| {
            if rc == 0xFF {
                Ok(())
            } else {
                Err(ItemError::from_code(rc))
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_request_matches_snap7() {
        // DB1.DBB0, 4 bytes — the same bytes snap7 (C) sends for Cli_DBRead(1, 0, 4).
        let p = encode_read(&[ReadItem {
            area: Area::DataBlock,
            db: 1,
            start: 0,
            len: 4,
        }]);
        assert_eq!(
            &p[..],
            &[0x04, 0x01, 0x12, 0x0A, 0x10, 0x02, 0x00, 0x04, 0x00, 0x01, 0x84, 0x00, 0x00, 0x00]
        );
        // M10, 2 bytes: bit address 80 = 0x50
        let p = encode_read(&[ReadItem {
            area: Area::Marker,
            db: 0,
            start: 10,
            len: 2,
        }]);
        assert_eq!(&p[11..14], &[0x00, 0x00, 0x50]);
    }

    #[test]
    fn bit_write_addresses_the_bit() {
        // DB5.DBX12.3 := TRUE
        let (p, d) = encode_write(&[WriteItem {
            area: Area::DataBlock,
            db: 5,
            start: 12,
            data: WriteData::Bit {
                bit: 3,
                value: true,
            },
        }]);
        // transport BIT, len 1, DB 5, area 0x84, address 12*8+3 = 99 = 0x63
        assert_eq!(
            &p[..],
            &[0x05, 0x01, 0x12, 0x0A, 0x10, 0x01, 0x00, 0x01, 0x00, 0x05, 0x84, 0x00, 0x00, 0x63]
        );
        assert_eq!(&d[..], &[0x00, 0x03, 0x00, 0x01, 0x01]);
    }

    #[test]
    fn byte_write_pads_between_items() {
        let items = [
            WriteItem {
                area: Area::Marker,
                db: 0,
                start: 0,
                data: WriteData::Bytes(Bytes::from_static(&[0xAA])),
            },
            WriteItem {
                area: Area::Marker,
                db: 0,
                start: 4,
                data: WriteData::Bytes(Bytes::from_static(&[1, 2])),
            },
        ];
        let (_, d) = encode_write(&items);
        assert_eq!(
            &d[..],
            &[0x00, 0x04, 0x00, 0x08, 0xAA, 0x00, 0x00, 0x04, 0x00, 0x10, 1, 2]
        );
        assert_eq!(items[0].request_size(), 12 + 4 + 2);
    }

    #[test]
    fn read_response_with_item_error_and_padding() {
        let param = [0x04, 0x03];
        let data = [
            0xFF, 0x04, 0x00, 0x08, 0x11, 0x00, // 1 byte + pad
            0x0A, 0x00, 0x00, 0x00, // DB does not exist
            0xFF, 0x04, 0x00, 0x10, 0x22, 0x33, // 2 bytes
        ];
        let r = decode_read(&param, &data, 3).unwrap_or_default();
        assert_eq!(r[0].as_deref(), Ok(&[0x11][..]));
        assert_eq!(r[1], Err(ItemError::ObjectDoesNotExist));
        assert_eq!(r[2].as_deref(), Ok(&[0x22, 0x33][..]));
    }

    #[test]
    fn read_response_octet_string_length_is_bytes() {
        let r = decode_read(&[0x04, 0x01], &[0xFF, 0x09, 0x00, 0x02, 0x12, 0x34], 1)
            .unwrap_or_default();
        assert_eq!(r[0].as_deref(), Ok(&[0x12, 0x34][..]));
    }

    #[test]
    fn malformed_responses_are_frame_errors() {
        assert_eq!(
            decode_read(&[0x05, 0x01], &[], 1),
            Err(FrameError::Function(0x05))
        );
        assert_eq!(
            decode_read(&[0x04, 0x02], &[], 1),
            Err(FrameError::Count { asked: 1, got: 2 })
        );
        assert_eq!(
            decode_read(&[0x04, 0x01], &[0xFF, 0x04, 0x00, 0x20, 1], 1),
            Err(FrameError::Short)
        );
    }

    #[test]
    fn write_response() {
        let r = decode_write(&[0x05, 0x02], &[0xFF, 0x05], 2).unwrap_or_default();
        assert_eq!(r, vec![Ok(()), Err(ItemError::AddressOutOfRange)]);
    }

    #[test]
    fn response_sizes() {
        assert_eq!(
            ReadItem {
                area: Area::DataBlock,
                db: 1,
                start: 0,
                len: 3
            }
            .response_size(),
            8
        );
        assert_eq!(
            ReadItem {
                area: Area::Timer,
                db: 0,
                start: 0,
                len: 1
            }
            .response_size(),
            6
        );
    }
}
