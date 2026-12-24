//! One Modbus TCP connection: one request at a time, matched by transaction number.

use crate::address::Area;
use crate::codec::WordOrder;
use bytes::{Buf, BufMut, BytesMut};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

pub const DEFAULT_PORT: u16 = 502;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkConfig {
    /// IP address or host name, optionally with `:port`. Looked up at every connect.
    pub address: String,
    /// Unit (slave) for addresses that do not name one.
    pub unit: u8,
    pub order: WordOrder,
    /// Most registers in one read, 1 to 125.
    pub max_registers: u16,
    /// Read along at most this many registers that nobody asked for, to save a request.
    pub max_gap: u16,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    /// Rest between an answer and the next request, for slow serial gateways.
    pub pause: Duration,
}

impl LinkConfig {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            unit: 1,
            order: WordOrder::default(),
            max_registers: crate::address::MAX_READ,
            max_gap: 0,
            connect_timeout: Duration::from_secs(3),
            request_timeout: Duration::from_secs(1),
            pause: Duration::ZERO,
        }
    }

    pub fn host(&self) -> String {
        // An IPv6 address without a port has several colons.
        let a = self.address.trim();
        match a.matches(':').count() {
            0 => format!("{a}:{DEFAULT_PORT}"),
            1 => a.to_string(),
            _ if a.starts_with('[') && a.contains("]:") => a.to_string(),
            _ => format!("[{}]:{DEFAULT_PORT}", a.trim_matches(['[', ']'])),
        }
    }
}

/// Exception code from the device or the gateway.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exception(pub u8);

impl Exception {
    pub const ILLEGAL_FUNCTION: Exception = Exception(1);

    /// The request itself is wrong; asking again gives the same answer.
    pub fn is_permanent(self) -> bool {
        matches!(self.0, 1..=3)
    }

    /// The gateway answered, the device behind it did not.
    pub fn is_gateway(self) -> bool {
        matches!(self.0, 0x0A | 0x0B)
    }
}

impl fmt::Display for Exception {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.0 {
            1 => "it does not know this function",
            2 => "this address does not exist",
            3 => "this value or number of registers is not allowed",
            4 => "it failed to do this",
            5 => "accepted, but not done yet",
            6 => "it is busy",
            0x0A => "the gateway has no path to this unit",
            0x0B => "the unit behind the gateway does not answer",
            _ => "unknown reason",
        };
        write!(f, "{what} (exception {})", self.0)
    }
}

#[derive(Debug, Error)]
pub enum LinkError {
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("no answer from unit {unit} within {after:?}")]
    Timeout { unit: u8, after: Duration },
    #[error("malformed answer: {0}")]
    Frame(&'static str),
    #[error("{0}")]
    Exception(Exception),
}

impl LinkError {
    /// Whether the connection must be dropped and rebuilt after this error. After a
    /// timeout it need not be: a late answer is recognised by its number and skipped.
    pub fn is_fatal(&self) -> bool {
        !matches!(self, LinkError::Exception(_) | LinkError::Timeout { .. })
    }
}

pub struct Link {
    stream: TcpStream,
    buf: BytesMut,
    transaction: u16,
    request_timeout: Duration,
    pause: Duration,
    last: Instant,
}

impl Link {
    pub async fn connect(cfg: &LinkConfig) -> Result<Link, LinkError> {
        let host = cfg.host();
        let stream = tokio::time::timeout(cfg.connect_timeout, TcpStream::connect(&host))
            .await
            .map_err(|_| LinkError::Connect(format!("no answer from {host}")))?
            .map_err(|e| LinkError::Connect(format!("{host}: {e}")))?;
        stream.set_nodelay(true)?;
        Ok(Link {
            stream,
            buf: BytesMut::with_capacity(512),
            transaction: 0,
            request_timeout: cfg.request_timeout,
            pause: cfg.pause,
            last: Instant::now(),
        })
    }

    /// The device hung up, for instance because nothing was asked for a while.
    pub fn is_closed(&mut self) -> bool {
        loop {
            match self.stream.try_read_buf(&mut self.buf) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(e) => return e.kind() != std::io::ErrorKind::WouldBlock,
            }
        }
    }

    /// Send a request (function code and data) and return the data of the answer.
    async fn request(&mut self, unit: u8, pdu: &[u8]) -> Result<Vec<u8>, LinkError> {
        if !self.pause.is_zero() {
            tokio::time::sleep_until(self.last + self.pause).await;
        }
        self.transaction = self.transaction.wrapping_add(1);
        let mut frame = BytesMut::with_capacity(7 + pdu.len());
        frame.put_u16(self.transaction);
        frame.put_u16(0);
        frame.put_u16(pdu.len() as u16 + 1);
        frame.put_u8(unit);
        frame.put_slice(pdu);
        let after = self.request_timeout;
        // A request that is only half sent leaves the connection useless.
        tokio::time::timeout(after, self.stream.write_all(&frame))
            .await
            .map_err(|_| LinkError::Frame("the device does not take the request"))??;
        // Safe to abandon halfway: what has come in stays in `buf`.
        let answer = tokio::time::timeout(after, self.answer()).await;
        self.last = Instant::now();
        let answer = answer.map_err(|_| LinkError::Timeout { unit, after })??;
        match answer.split_first() {
            Some((f, data)) if *f == pdu[0] => Ok(data.to_vec()),
            Some((f, [code, ..])) if *f == pdu[0] | 0x80 => {
                Err(LinkError::Exception(Exception(*code)))
            }
            _ => Err(LinkError::Frame("it is for another function")),
        }
    }

    /// The answer to the current transaction; older ones are skipped.
    async fn answer(&mut self) -> Result<Vec<u8>, LinkError> {
        loop {
            if self.buf.len() >= 6 {
                let len = usize::from(u16::from_be_bytes([self.buf[4], self.buf[5]]));
                if self.buf[2..4] != [0, 0] || !(3..=254).contains(&len) {
                    return Err(LinkError::Frame("this is not Modbus TCP"));
                }
                if self.buf.len() >= 6 + len {
                    let mut f = self.buf.split_to(6 + len);
                    let transaction = f.get_u16();
                    f.advance(5);
                    if transaction == self.transaction {
                        return Ok(f.to_vec());
                    }
                    continue;
                }
            }
            if self.stream.read_buf(&mut self.buf).await? == 0 {
                return Err(LinkError::Io(std::io::ErrorKind::UnexpectedEof.into()));
            }
        }
    }

    /// Read registers, or bits as 0 and 1.
    pub async fn read(
        &mut self,
        unit: u8,
        area: Area,
        offset: u16,
        count: u16,
    ) -> Result<Vec<u16>, LinkError> {
        let function = match area {
            Area::Coil => 1,
            Area::DiscreteInput => 2,
            Area::HoldingRegister => 3,
            Area::InputRegister => 4,
        };
        let data = self.request(unit, &pdu(function, offset, count)).await?;
        let n = usize::from(count);
        let want = if area.is_bits() { n.div_ceil(8) } else { n * 2 };
        let data = match data.split_first() {
            Some((len, d)) if usize::from(*len) == want && d.len() == want => d,
            _ => return Err(LinkError::Frame("the length is not what was asked for")),
        };
        Ok(if area.is_bits() {
            (0..n)
                .map(|i| u16::from(data[i / 8] >> (i % 8) & 1))
                .collect()
        } else {
            data.as_chunks()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect()
        })
    }

    pub async fn write_coil(&mut self, unit: u8, offset: u16, on: bool) -> Result<(), LinkError> {
        let value = if on { 0xFF00 } else { 0 };
        match self.request(unit, &pdu(5, offset, value)).await {
            Err(LinkError::Exception(Exception::ILLEGAL_FUNCTION)) => {
                let mut p = pdu(15, offset, 1);
                p.extend([1, u8::from(on)]);
                self.request(unit, &p).await.map(|_| ())
            }
            r => r.map(|_| ()),
        }
    }

    /// Write registers. Several go in one request, so the device never sees half a number.
    pub async fn write_registers(
        &mut self,
        unit: u8,
        offset: u16,
        regs: &[u16],
    ) -> Result<(), LinkError> {
        if let [one] = regs {
            match self.request(unit, &pdu(6, offset, *one)).await {
                // Some devices only know the function for several registers.
                Err(LinkError::Exception(Exception::ILLEGAL_FUNCTION)) => {}
                r => return r.map(|_| ()),
            }
        }
        let mut p = pdu(16, offset, regs.len() as u16);
        p.push(regs.len() as u8 * 2);
        p.extend(regs.iter().flat_map(|r| r.to_be_bytes()));
        self.request(unit, &p).await.map(|_| ())
    }

    /// Change one bit of a holding register. A device that cannot do that itself gets the
    /// register back with the bit changed; another change in between would be lost.
    pub async fn write_bit(
        &mut self,
        unit: u8,
        offset: u16,
        bit: u8,
        on: bool,
    ) -> Result<(), LinkError> {
        let mask = 1u16 << bit;
        let mut p = pdu(22, offset, !mask);
        p.extend(if on { mask } else { 0 }.to_be_bytes());
        match self.request(unit, &p).await {
            Err(LinkError::Exception(Exception::ILLEGAL_FUNCTION)) => {}
            r => return r.map(|_| ()),
        }
        let old = self.read(unit, Area::HoldingRegister, offset, 1).await?[0];
        let new = if on { old | mask } else { old & !mask };
        self.write_registers(unit, offset, &[new]).await
    }
}

fn pdu(function: u8, a: u16, b: u16) -> Vec<u8> {
    let mut p = vec![function];
    p.extend(a.to_be_bytes());
    p.extend(b.to_be_bytes());
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_port() {
        let h = |a: &str| LinkConfig::new(a).host();
        assert_eq!(h("192.0.2.1"), "192.0.2.1:502");
        assert_eq!(h("meter-1:1502"), "meter-1:1502");
        assert_eq!(h("2001:db8::1"), "[2001:db8::1]:502");
        assert_eq!(h("[2001:db8::1]:1502"), "[2001:db8::1]:1502");
    }
}
