//! Questions to one device: read some objects, or everything below one.
//!
//! SNMP goes over UDP, where a message can get lost, so each question is asked up to
//! [`TRIES`] times. That says nothing about the device: only when none of them is answered
//! it counts as gone.

use crate::address::oid_text;
use crate::settings::{SnmpSettings, Version};
use crate::value::Raw;
use snmp2::{AsyncSession, Error, Oid, Pdu, Value};
use std::time::Duration;
use thiserror::Error as ThisError;
use tokio::time::{timeout, timeout_at, Instant};

pub const TRIES: u32 = 3;

/// Objects in one question. Small enough for the message size every device can handle.
const BATCH: usize = 16;
/// Rows asked for at once in a table.
const ROWS: u32 = 16;

const NO_SUCH_NAME: u32 = 2;
const TOO_BIG: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
pub enum SnmpError {
    #[error("connection failed: {0}")]
    Address(String),
    /// Also what happens with a wrong community: a device then stays silent.
    #[error("the device does not answer (timeout)")]
    Silent,
    #[error("connection refused: nothing listens for SNMP at this address")]
    Refused,
    #[error("login refused: the user, a password or the encryption is wrong")]
    Login,
    #[error("the device answers with an error ({0})")]
    Device(u32),
    #[error("malformed answer: {0}")]
    Malformed(String),
    #[error("{0}")]
    Settings(String),
}

impl SnmpError {
    /// The device cannot be read at all, whatever the question.
    pub fn is_link(&self) -> bool {
        !matches!(self, SnmpError::Device(_) | SnmpError::Malformed(_))
    }

    /// For the screen, which has a sentence for each.
    pub fn code(&self) -> &'static str {
        match self {
            SnmpError::Address(_) => "address",
            SnmpError::Silent => "silent",
            SnmpError::Refused => "refused",
            SnmpError::Login => "login",
            SnmpError::Device(_) | SnmpError::Malformed(_) => "device",
            SnmpError::Settings(_) => "settings",
        }
    }
}

enum Ask {
    Get,
    Next,
    Bulk,
}

/// What came back: the objects, or the error of the device and which object it is about.
struct Answer {
    status: u32,
    index: usize,
    objects: Vec<(Vec<u64>, Raw)>,
}

pub struct Session {
    inner: AsyncSession,
    version: Version,
    wait: Duration,
    batch: usize,
}

fn own(v: &Value<'_>) -> Raw {
    match v {
        Value::Integer(v) => Raw::Int(*v),
        Value::Boolean(v) => Raw::Int(i64::from(*v)),
        Value::Counter32(v) => Raw::Counter32(*v),
        Value::Counter64(v) => Raw::Counter64(*v),
        Value::Unsigned32(v) => Raw::Gauge(*v),
        Value::Timeticks(v) => Raw::Ticks(*v),
        Value::OctetString(b) | Value::Opaque(b) => Raw::Text(b.to_vec()),
        Value::ObjectIdentifier(o) => Raw::Oid(o.to_id_string()),
        Value::IpAddress(a) => Raw::Ip(*a),
        _ => Raw::Missing,
    }
}

fn answer(pdu: &Pdu<'_>) -> Result<Answer, SnmpError> {
    let mut objects = Vec::new();
    for (oid, v) in pdu.varbinds.clone() {
        let oid = oid
            .iter()
            .ok_or_else(|| SnmpError::Malformed("an object without a usable number".into()))?
            .collect();
        objects.push((oid, own(&v)));
    }
    Ok(Answer {
        status: pdu.error_status,
        index: pdu.error_index as usize,
        objects,
    })
}

fn oid(parts: &[u64]) -> Result<Oid<'static>, SnmpError> {
    Oid::from(parts).map_err(|_| SnmpError::Settings(format!("unusable: {}", oid_text(parts))))
}

impl Session {
    /// Open a socket and, for version 3, get to know the device. In versions 1 and 2c
    /// nothing is sent yet: only the first question shows whether the device is there.
    pub async fn connect(s: &SnmpSettings) -> Result<Session, SnmpError> {
        s.check().map_err(SnmpError::Settings)?;
        let (host, first) = (s.host(), first_id());
        let community = s.community.as_bytes();
        let open = async {
            match s.version {
                Version::V1 => AsyncSession::new_v1(&host, community, first).await,
                Version::V2c => AsyncSession::new_v2c(&host, community, first).await,
                Version::V3 => AsyncSession::new_v3(&host, first, s.security()).await,
            }
        };
        // Looking up a name can take long.
        let inner = timeout(Duration::from_secs(5), open)
            .await
            .map_err(|_| SnmpError::Address(format!("looking up {host}: timeout")))?
            .map_err(|e| SnmpError::Address(e.to_string()))?;
        let mut session = Session {
            inner,
            version: s.version,
            wait: Duration::from_millis(s.timeout_ms.clamp(100, 30_000)),
            batch: BATCH,
        };
        if s.version == Version::V3 {
            session.greet().await?;
        }
        Ok(session)
    }

    /// Version 3: learn the identity and the clock of the device.
    async fn greet(&mut self) -> Result<(), SnmpError> {
        let mut last = SnmpError::Silent;
        for _ in 0..TRIES {
            match timeout(self.wait, self.inner.init()).await {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(e)) => last = failure(e),
                Err(_) => {}
            }
        }
        Err(last)
    }

    async fn once(&mut self, ask: &Ask, oids: &[&Oid<'_>]) -> Result<Answer, Error> {
        let pdu = match ask {
            Ask::Get => self.inner.get_many(oids).await?,
            Ask::Next => match oids {
                [o] => self.inner.getnext(o).await?,
                _ => return Err(Error::ValueOutOfRange),
            },
            Ask::Bulk => self.inner.getbulk(oids, 0, ROWS).await?,
        };
        answer(&pdu).map_err(|_| Error::AsnParse)
    }

    async fn ask(&mut self, ask: &Ask, oids: &[Vec<u64>]) -> Result<Answer, SnmpError> {
        let oids: Vec<Oid> = oids.iter().map(|o| oid(o)).collect::<Result<_, _>>()?;
        let refs: Vec<&Oid> = oids.iter().collect();
        let mut last = SnmpError::Silent;
        let mut greeted = false;
        for _ in 0..TRIES {
            let until = Instant::now() + self.wait;
            // Within one try: an answer that came too late for the question before is not
            // for this one, and version 3 may first want to set its clock.
            for _ in 0..4 {
                let Ok(r) = timeout_at(until, self.once(ask, &refs)).await else {
                    last = SnmpError::Silent;
                    break;
                };
                match r {
                    Ok(a) => return Ok(a),
                    Err(Error::RequestIdMismatch | Error::AuthUpdated) => {}
                    Err(Error::AuthFailure(_)) if !greeted => {
                        // The device may have started again with a new clock.
                        greeted = true;
                        self.greet().await?;
                    }
                    Err(e) => {
                        last = failure(e);
                        break;
                    }
                }
            }
            if matches!(last, SnmpError::Login) {
                break;
            }
            if matches!(last, SnmpError::Refused) {
                // The answer to this is immediate; give the device a moment.
                tokio::time::sleep_until(until.min(Instant::now() + Duration::from_millis(200)))
                    .await;
            }
        }
        Err(last)
    }

    /// The values of these objects, in the same order.
    pub async fn get(&mut self, oids: &[Vec<u64>]) -> Result<Vec<Raw>, SnmpError> {
        let mut out = vec![Raw::Missing; oids.len()];
        let mut todo: Vec<usize> = (0..oids.len()).collect();
        while !todo.is_empty() {
            let n = todo.len().min(self.batch);
            let part: Vec<Vec<u64>> = todo[..n].iter().map(|&i| oids[i].clone()).collect();
            let a = self.ask(&Ask::Get, &part).await?;
            match a.status {
                0 => {
                    if a.objects.len() != n {
                        return Err(SnmpError::Malformed(format!(
                            "{} values for {n} questions",
                            a.objects.len()
                        )));
                    }
                    for (i, (_, v)) in todo.drain(..n).zip(a.objects) {
                        out[i] = v;
                    }
                }
                TOO_BIG if n > 1 => self.batch = (n / 2).max(1),
                // Version 1 refuses the whole question for one object it does not have.
                NO_SUCH_NAME if (1..=n).contains(&a.index) => {
                    todo.remove(a.index - 1);
                }
                e if n > 1 => {
                    // Find out which object it is by asking for less.
                    let _ = e;
                    self.batch = 1;
                }
                // This one cannot be read; the others may be fine.
                _ => {
                    todo.remove(0);
                }
            }
        }
        Ok(out)
    }

    /// Everything below `root`, at most `limit` objects.
    pub async fn walk(
        &mut self,
        root: &[u64],
        limit: usize,
    ) -> Result<Vec<(Vec<u64>, Raw)>, SnmpError> {
        let mut out: Vec<(Vec<u64>, Raw)> = Vec::new();
        let mut at = root.to_vec();
        let mut ask = match self.version {
            Version::V1 => Ask::Next,
            _ => Ask::Bulk,
        };
        loop {
            let a = self.ask(&ask, std::slice::from_ref(&at)).await?;
            match a.status {
                0 => {}
                // Version 1 has no other way to say that this was the last.
                NO_SUCH_NAME => return Ok(out),
                _ if matches!(ask, Ask::Bulk) => {
                    ask = Ask::Next;
                    continue;
                }
                e => return Err(SnmpError::Device(e)),
            }
            if a.objects.is_empty() {
                return Ok(out);
            }
            for (oid, v) in a.objects {
                // A device that goes back would keep us here for ever.
                if v == Raw::Missing || !oid.starts_with(root) || oid <= at || out.len() >= limit {
                    return Ok(out);
                }
                at.clone_from(&oid);
                out.push((oid, v));
            }
        }
    }
}

/// A number to start with that an earlier connection did not just use.
fn first_id() -> i32 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_micros());
    (t % 1_000_000_000) as i32
}

fn failure(e: Error) -> SnmpError {
    match e {
        // UDP reports a closed port at the next send or receive.
        Error::Receive | Error::Send => SnmpError::Refused,
        Error::AuthFailure(_) | Error::Crypto(_) => SnmpError::Login,
        e => SnmpError::Malformed(e.to_string()),
    }
}
