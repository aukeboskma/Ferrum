//! One TCP connection to one PLC (ISO-on-TCP, port 102).

use crate::proto::{self, FrameError, ItemError, ReadItem, WriteItem};
use bytes::{BufMut, Bytes, BytesMut};
use std::net::SocketAddr;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const PDU_JOB: u8 = 0x01;
const PDU_ACK_DATA: u8 = 0x03;
const COTP_DT: u8 = 0xF0;

/// Connection parameters for one PLC.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LinkConfig {
    pub addr: SocketAddr,
    /// Rack of the CPU (normally 0).
    pub rack: u8,
    /// Slot of the CPU: 2 for an S7-300, often 3 for an S7-400, 0 or 1 for S7-1200/1500.
    /// When connecting through a CP, still use the CPU slot.
    pub slot: u8,
    /// PDU size to ask for. The PLC answers with what it supports (240 for many S7-300, 480/960 for others).
    pub pdu_size: u16,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

impl LinkConfig {
    pub fn new(addr: SocketAddr, rack: u8, slot: u8) -> Self {
        Self {
            addr,
            rack,
            slot,
            pdu_size: 960,
            connect_timeout: Duration::from_secs(3),
            request_timeout: Duration::from_secs(2),
        }
    }
}

#[derive(Debug, Error)]
pub enum LinkError {
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("timeout after {0:?}")]
    Timeout(Duration),
    #[error("malformed response: {0}")]
    Frame(#[from] FrameError),
    #[error("unexpected response (pdu type 0x{pdu_type:02X}, ref {got}, expected {expected})")]
    Unexpected {
        pdu_type: u8,
        got: u16,
        expected: u16,
    },
    /// The PLC rejected the whole job (header error class/code).
    #[error("PLC rejected request: class 0x{class:02X} code 0x{code:02X}")]
    Rejected { class: u8, code: u8 },
    #[error("request does not fit the negotiated PDU of {0} bytes")]
    TooLarge(u16),
}

impl LinkError {
    /// Whether the connection must be dropped and rebuilt after this error.
    /// A rejected request leaves the connection in a good state.
    pub fn is_fatal(&self) -> bool {
        !matches!(self, LinkError::Rejected { .. } | LinkError::TooLarge(_))
    }
}

/// An open S7 connection. Not shared: one task owns it and issues one job at a time,
/// which is what an S7-300/400 handles best.
pub struct S7Link {
    stream: TcpStream,
    pdu_size: u16,
    pdu_ref: u16,
    request_timeout: Duration,
}

impl S7Link {
    pub async fn connect(cfg: &LinkConfig) -> Result<Self, LinkError> {
        let stream = tokio::time::timeout(cfg.connect_timeout, TcpStream::connect(cfg.addr))
            .await
            .map_err(|_| LinkError::Timeout(cfg.connect_timeout))??;
        stream.set_nodelay(true)?;
        let mut stream = stream;
        let params = snap7_client::ConnectParams {
            rack: cfg.rack,
            slot: cfg.slot,
            pdu_size: cfg.pdu_size,
            connect_timeout: cfg.connect_timeout,
            request_timeout: cfg.request_timeout,
        };
        let conn = tokio::time::timeout(
            cfg.connect_timeout,
            snap7_client::connection::connect(&mut stream, &params),
        )
        .await
        .map_err(|_| LinkError::Timeout(cfg.connect_timeout))?
        .map_err(|e| LinkError::Connect(e.to_string()))?;
        if conn.pdu_size < 64 {
            return Err(LinkError::Connect(format!(
                "PLC negotiated an unusable PDU size of {}",
                conn.pdu_size
            )));
        }
        Ok(Self {
            stream,
            pdu_size: conn.pdu_size,
            pdu_ref: 1,
            request_timeout: cfg.request_timeout,
        })
    }

    /// PDU size agreed with the PLC.
    pub fn pdu_size(&self) -> u16 {
        self.pdu_size
    }

    /// Read items in one job. The caller (the read planner) keeps the job within the PDU size.
    pub async fn read(
        &mut self,
        items: &[ReadItem],
    ) -> Result<Vec<Result<Bytes, ItemError>>, LinkError> {
        let resp: usize =
            proto::RESPONSE_OVERHEAD + items.iter().map(ReadItem::response_size).sum::<usize>();
        let req = proto::REQUEST_OVERHEAD + items.len() * proto::ADDRESS_ITEM_LEN;
        if items.len() > proto::MAX_ITEMS_PER_PDU
            || resp > usize::from(self.pdu_size)
            || req > usize::from(self.pdu_size)
        {
            return Err(LinkError::TooLarge(self.pdu_size));
        }
        let param = proto::encode_read(items);
        let (p, d) = self.exchange(&param, &[]).await?;
        Ok(proto::decode_read(&p, &d, items.len())?)
    }

    /// Write items in one job.
    pub async fn write(
        &mut self,
        items: &[WriteItem],
    ) -> Result<Vec<Result<(), ItemError>>, LinkError> {
        let req =
            proto::REQUEST_OVERHEAD + items.iter().map(WriteItem::request_size).sum::<usize>();
        if items.len() > proto::MAX_ITEMS_PER_PDU || req > usize::from(self.pdu_size) {
            return Err(LinkError::TooLarge(self.pdu_size));
        }
        let (param, data) = proto::encode_write(items);
        let (p, d) = self.exchange(&param, &data).await?;
        Ok(proto::decode_write(&p, &d, items.len())?)
    }

    /// Send one job and wait for its ack-data. Returns (parameter, data) of the response.
    async fn exchange(&mut self, param: &[u8], data: &[u8]) -> Result<(Bytes, Bytes), LinkError> {
        self.pdu_ref = self.pdu_ref.wrapping_add(1).max(1);
        let pdu_ref = self.pdu_ref;

        let mut s7 = BytesMut::with_capacity(10 + param.len() + data.len());
        s7.put_u8(0x32);
        s7.put_u8(PDU_JOB);
        s7.put_u16(0);
        s7.put_u16(pdu_ref);
        s7.put_u16(param.len() as u16);
        s7.put_u16(data.len() as u16);
        s7.put_slice(param);
        s7.put_slice(data);

        let total = 4 + 3 + s7.len();
        let mut frame = BytesMut::with_capacity(total);
        frame.put_u8(0x03); // TPKT version
        frame.put_u8(0x00);
        frame.put_u16(total as u16);
        frame.put_u8(0x02); // COTP length indicator
        frame.put_u8(COTP_DT);
        frame.put_u8(0x80); // EOT, TPDU 0
        frame.put_slice(&s7);

        let timeout = self.request_timeout;
        let fut = async {
            self.stream.write_all(&frame).await?;
            self.recv_s7().await
        };
        let resp = tokio::time::timeout(timeout, fut)
            .await
            .map_err(|_| LinkError::Timeout(timeout))??;
        parse_ack(&resp, pdu_ref)
    }

    /// Receive one S7 PDU, joining COTP fragments.
    async fn recv_s7(&mut self) -> Result<Bytes, LinkError> {
        let mut pdu = BytesMut::new();
        loop {
            let mut hdr = [0u8; 4];
            self.stream.read_exact(&mut hdr).await?;
            if hdr[0] != 0x03 {
                return Err(FrameError::Short.into());
            }
            let len = usize::from(u16::from_be_bytes([hdr[2], hdr[3]]));
            if len < 7 {
                return Err(FrameError::Short.into());
            }
            let mut body = vec![0u8; len - 4];
            self.stream.read_exact(&mut body).await?;
            let li = usize::from(body[0]);
            if body.len() < li + 1 || body[1] != COTP_DT {
                return Err(FrameError::Short.into());
            }
            let eot = body[2] & 0x80 != 0;
            pdu.extend_from_slice(&body[li + 1..]);
            if eot {
                return Ok(pdu.freeze());
            }
        }
    }
}

fn parse_ack(resp: &[u8], expected: u16) -> Result<(Bytes, Bytes), LinkError> {
    if resp.len() < 10 || resp[0] != 0x32 {
        return Err(FrameError::Short.into());
    }
    let pdu_type = resp[1];
    let got = u16::from_be_bytes([resp[4], resp[5]]);
    let plen = usize::from(u16::from_be_bytes([resp[6], resp[7]]));
    let dlen = usize::from(u16::from_be_bytes([resp[8], resp[9]]));
    // Ack (0x02) carries only an error; ack-data (0x03) carries the response.
    if pdu_type != PDU_ACK_DATA && pdu_type != 0x02 {
        return Err(LinkError::Unexpected {
            pdu_type,
            got,
            expected,
        });
    }
    if resp.len() < 12 {
        return Err(FrameError::Short.into());
    }
    let (class, code) = (resp[10], resp[11]);
    if class != 0 || code != 0 {
        return Err(LinkError::Rejected { class, code });
    }
    if got != expected || pdu_type != PDU_ACK_DATA {
        return Err(LinkError::Unexpected {
            pdu_type,
            got,
            expected,
        });
    }
    if resp.len() < 12 + plen + dlen {
        return Err(FrameError::Short.into());
    }
    let p = Bytes::copy_from_slice(&resp[12..12 + plen]);
    let d = Bytes::copy_from_slice(&resp[12 + plen..12 + plen + dlen]);
    Ok((p, d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ack_parsing() {
        let ok = [0x32, 0x03, 0, 0, 0, 7, 0, 2, 0, 1, 0, 0, 0x05, 0x01, 0xFF];
        let (p, d) = parse_ack(&ok, 7).unwrap_or_default();
        assert_eq!((&p[..], &d[..]), (&[0x05, 0x01][..], &[0xFF][..]));

        let rejected = [0x32, 0x03, 0, 0, 0, 7, 0, 0, 0, 0, 0x85, 0x00];
        assert!(matches!(
            parse_ack(&rejected, 7),
            Err(LinkError::Rejected {
                class: 0x85,
                code: 0
            })
        ));
        assert!(matches!(
            parse_ack(&ok, 8),
            Err(LinkError::Unexpected { .. })
        ));
    }
}
