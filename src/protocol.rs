//! Serial framing for the Famicom Dumper firmware protocol.
//!
//! Packet layout: `0x46 | command | len_lo | len_hi | payload... | crc8`
//! CRC is Dallas/Maxim 1-wire style (poly 0x8C), including the magic and CRC byte
//! (valid frame CRC over the whole packet is 0).

pub const MAGIC: u8 = 0x46;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Started = 0,
    ChrStarted = 1,
    ErrorInvalid = 2,
    ErrorCrc = 3,
    ErrorOverflow = 4,
    PrgInit = 5,
    ChrInit = 6,
    PrgReadRequest = 7,
    PrgReadResult = 8,
    PrgWriteRequest = 9,
    PrgWriteDone = 10,
    ChrReadRequest = 11,
    ChrReadResult = 12,
    ChrWriteRequest = 13,
    ChrWriteDone = 14,
    MirroringRequest = 17,
    MirroringResult = 18,
    Reset = 19,
    ResetAck = 20,
    FlashEraseSectorRequest = 37,
    FlashWriteRequest = 38,
    PrgCrcReadRequest = 39,
    ChrCrcReadRequest = 40,
    FlashWriteError = 41,
    FlashWriteTimeout = 42,
    FlashEraseError = 43,
    FlashEraseTimeout = 44,
    FdsReadRequest = 45,
    FdsReadResultBlock = 46,
    FdsReadResultEnd = 47,
    FdsTimeout = 48,
    FdsNotConnected = 49,
    FdsBatteryLow = 50,
    FdsDiskNotInserted = 51,
    FdsEndOfHead = 52,
    FdsWriteRequest = 53,
    FdsWriteDone = 54,
    SetFlashBufferSize = 55,
    SetValueDone = 56,
    FdsDiskWriteProtected = 57,
    FdsBlockCrcError = 58,
    CoolboyGpioMode = 59,
    Unrom512EraseRequest = 60,
    Unrom512WriteRequest = 61,
    Debug = 0xFF,
}

impl Command {
    pub fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Started,
            1 => Self::ChrStarted,
            2 => Self::ErrorInvalid,
            3 => Self::ErrorCrc,
            4 => Self::ErrorOverflow,
            5 => Self::PrgInit,
            6 => Self::ChrInit,
            7 => Self::PrgReadRequest,
            8 => Self::PrgReadResult,
            9 => Self::PrgWriteRequest,
            10 => Self::PrgWriteDone,
            11 => Self::ChrReadRequest,
            12 => Self::ChrReadResult,
            13 => Self::ChrWriteRequest,
            14 => Self::ChrWriteDone,
            17 => Self::MirroringRequest,
            18 => Self::MirroringResult,
            19 => Self::Reset,
            20 => Self::ResetAck,
            37 => Self::FlashEraseSectorRequest,
            38 => Self::FlashWriteRequest,
            39 => Self::PrgCrcReadRequest,
            40 => Self::ChrCrcReadRequest,
            41 => Self::FlashWriteError,
            42 => Self::FlashWriteTimeout,
            43 => Self::FlashEraseError,
            44 => Self::FlashEraseTimeout,
            45 => Self::FdsReadRequest,
            46 => Self::FdsReadResultBlock,
            47 => Self::FdsReadResultEnd,
            48 => Self::FdsTimeout,
            49 => Self::FdsNotConnected,
            50 => Self::FdsBatteryLow,
            51 => Self::FdsDiskNotInserted,
            52 => Self::FdsEndOfHead,
            53 => Self::FdsWriteRequest,
            54 => Self::FdsWriteDone,
            55 => Self::SetFlashBufferSize,
            56 => Self::SetValueDone,
            57 => Self::FdsDiskWriteProtected,
            58 => Self::FdsBlockCrcError,
            59 => Self::CoolboyGpioMode,
            60 => Self::Unrom512EraseRequest,
            61 => Self::Unrom512WriteRequest,
            0xFF => Self::Debug,
            _ => return None,
        })
    }
}

/// Dallas/Maxim CRC-8 (poly 0x8C), bit-reflected.
pub fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        let mut inbyte = b;
        for _ in 0..8 {
            let mix = (crc ^ inbyte) & 0x01;
            crc >>= 1;
            if mix != 0 {
                crc ^= 0x8C;
            }
            inbyte >>= 1;
        }
    }
    crc
}

pub fn encode_packet(command: Command, data: &[u8]) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(data.len() + 5);
    buffer.push(MAGIC);
    buffer.push(command as u8);
    buffer.push((data.len() & 0xFF) as u8);
    buffer.push(((data.len() >> 8) & 0xFF) as u8);
    buffer.extend_from_slice(data);
    let crc = crc8(&buffer);
    buffer.push(crc);
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_of_full_packet_is_zero() {
        let pkt = encode_packet(Command::PrgInit, &[]);
        assert_eq!(crc8(&pkt), 0);
    }
}
