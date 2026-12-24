//! # skipper-driver
//!
//! What the drivers for the different kinds of devices have in common, so the runtime can
//! treat them alike: tags and scan groups, updates, status, and the [`Driver`] interface.
//!
//! A driver keeps its own address type and connection settings in its own crate. Nothing
//! in this crate knows a protocol.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use skipper_core::{Sample, Value};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::{broadcast, watch};

/// A tag: a name and where it lives in the device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagDef<A> {
    pub name: String,
    pub address: A,
}

impl<A> TagDef<A> {
    pub fn new(name: impl Into<String>, address: A) -> Self {
        Self {
            name: name.into(),
            address,
        }
    }
}

/// Tags polled at the same interval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanGroup<A> {
    pub name: String,
    pub interval: Duration,
    pub tags: Vec<TagDef<A>>,
}

impl<A> ScanGroup<A> {
    /// The same group with other addresses. The first address that `f` refuses is the error.
    pub fn try_map<B, E>(&self, mut f: impl FnMut(&A) -> Result<B, E>) -> Result<ScanGroup<B>, E> {
        Ok(ScanGroup {
            name: self.name.clone(),
            interval: self.interval,
            tags: self
                .tags
                .iter()
                .map(|t| Ok(TagDef::new(t.name.clone(), f(&t.address)?)))
                .collect::<Result<_, E>>()?,
        })
    }
}

/// A changed value.
#[derive(Debug, Clone, PartialEq)]
pub struct TagUpdate {
    pub device: Arc<str>,
    pub tag: Arc<str>,
    pub sample: Sample,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LinkState {
    Connecting,
    Connected {
        /// Only for protocols that agree on a size.
        #[serde(skip_serializing_if = "Option::is_none")]
        pdu_size: Option<u16>,
    },
    Disconnected {
        error: String,
        retry_in_ms: u64,
    },
    Stopped,
}

/// Poll timing independent of whether the value changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanStatus {
    pub name: String,
    pub requested_interval_ms: u64,
    pub actual_interval_ms: Option<u64>,
    pub last_completed: Option<DateTime<Utc>>,
    pub last_good: Option<DateTime<Utc>>,
    pub duration_us: u64,
}

/// Live diagnostics, published through a `watch` channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriverStatus {
    pub scan_groups: Vec<ScanStatus>,
    pub state: LinkState,
    pub connects: u64,
    pub cycles: u64,
    /// Group cycles that started later than one interval after their due time.
    pub overruns: u64,
    pub jobs: u64,
    pub item_errors: u64,
    /// Duration of the last cycle per group, in microseconds.
    pub last_cycle_us: Vec<(String, u64)>,
}

impl DriverStatus {
    /// Nothing read yet, for these scan groups (name and interval).
    pub fn new<'a>(
        state: LinkState,
        groups: impl IntoIterator<Item = (&'a str, Duration)>,
    ) -> DriverStatus {
        DriverStatus {
            scan_groups: groups
                .into_iter()
                .map(|(name, interval)| ScanStatus {
                    name: name.to_string(),
                    requested_interval_ms: interval.as_millis().max(10) as u64,
                    actual_interval_ms: None,
                    last_completed: None,
                    last_good: None,
                    duration_us: 0,
                })
                .collect(),
            state,
            connects: 0,
            cycles: 0,
            overruns: 0,
            jobs: 0,
            item_errors: 0,
            last_cycle_us: Vec::new(),
        }
    }
}

/// Why a read or write on request did not work.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum DeviceError {
    #[error("not connected to the device")]
    NotConnected,
    #[error("unknown tag `{0}`")]
    UnknownTag(String),
    /// The value does not fit the address, or the bytes are not a valid value.
    #[error("{0}")]
    Value(String),
    /// The device answered that it does not do this.
    #[error("the device refused: {0}")]
    Refused(String),
    #[error("communication error: {0}")]
    Link(String),
    #[error("driver stopped")]
    Stopped,
}

/// Handle to a running driver for one device. Cheap to clone; the connection belongs to a
/// task of its own.
pub trait Driver: Clone + Send + Sync + 'static {
    type Address: Send + 'static;

    /// Batches of changed values. The first batch after (re)connecting contains every tag.
    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>>;

    fn status(&self) -> watch::Receiver<DriverStatus>;

    /// Read addresses once, outside the scan groups. One result per address.
    fn read(
        &self,
        addresses: Vec<Self::Address>,
    ) -> impl Future<Output = Vec<Result<Value, DeviceError>>> + Send;

    /// Write values to addresses. One result per item.
    fn write(
        &self,
        items: Vec<(Self::Address, Value)>,
    ) -> impl Future<Output = Vec<Result<(), DeviceError>>> + Send;

    /// Write one value to a configured tag.
    fn write_tag(
        &self,
        tag: &str,
        value: Value,
    ) -> impl Future<Output = Result<(), DeviceError>> + Send;

    /// Stop the driver and close the connection.
    fn shutdown(&self) -> impl Future<Output = ()> + Send;
}
