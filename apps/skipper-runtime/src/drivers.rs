//! One handle for the drivers of all kinds of devices.
//!
//! [`spawn`] is the only place where a driver starts. In a simulation environment it always
//! starts one for a simulated PLC, whatever kind of device is configured, so no other kind
//! can reach a real device from there (see [`crate::simplc`]).

use crate::api::TagInfo;
use crate::simplc::Simulator;
use skipper_core::Value;
use skipper_dali::DaliDriver;
use skipper_driver::{DeviceError, Driver, DriverStatus, ScanGroup, TagUpdate};
use skipper_modbus::ModbusDriver;
use skipper_model::runtime::{DeviceConfig, Link};
use skipper_model::TagAddress;
use skipper_s7::{DriverConfig, S7Driver};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::{broadcast, watch};
use tracing::error;

type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// [`Driver`] with the addresses of the model, and usable behind a pointer.
trait AnyDriver: Send + Sync {
    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>>;
    fn status(&self) -> watch::Receiver<DriverStatus>;
    fn read(&self, a: Vec<TagAddress>) -> Answer<'_, Vec<Result<Value, DeviceError>>>;
    fn write(&self, items: Vec<(TagAddress, Value)>) -> Answer<'_, Vec<Result<(), DeviceError>>>;
    fn write_tag<'a>(&'a self, tag: &'a str, v: Value) -> Answer<'a, Result<(), DeviceError>>;
    fn shutdown(&self) -> Answer<'_, ()>;
}

struct Adapter<D, F> {
    driver: D,
    /// The driver's own address, `None` when it has none for this one.
    address: F,
}

impl<D, F> Adapter<D, F>
where
    D: Driver,
    F: Fn(&TagAddress) -> Option<D::Address>,
{
    fn own(&self, a: &TagAddress) -> Result<D::Address, DeviceError> {
        (self.address)(a)
            .ok_or_else(|| DeviceError::Value(format!("`{a}` is not an address in this device")))
    }
}

/// Put the answers to the items that were sent back between the ones that were not.
fn merge<T>(
    refused: Vec<Option<DeviceError>>,
    answers: Vec<Result<T, DeviceError>>,
) -> Vec<Result<T, DeviceError>> {
    let mut answers = answers.into_iter();
    refused
        .into_iter()
        .map(|r| match r {
            Some(e) => Err(e),
            None => answers.next().unwrap_or(Err(DeviceError::Stopped)),
        })
        .collect()
}

impl<D, F> AnyDriver for Adapter<D, F>
where
    D: Driver,
    F: Fn(&TagAddress) -> Option<D::Address> + Send + Sync,
{
    fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.driver.subscribe()
    }

    fn status(&self) -> watch::Receiver<DriverStatus> {
        self.driver.status()
    }

    fn read(&self, addresses: Vec<TagAddress>) -> Answer<'_, Vec<Result<Value, DeviceError>>> {
        Box::pin(async move {
            let mut send = Vec::new();
            let mut refused = Vec::new();
            for a in &addresses {
                match self.own(a) {
                    Ok(a) => {
                        send.push(a);
                        refused.push(None);
                    }
                    Err(e) => refused.push(Some(e)),
                }
            }
            merge(refused, self.driver.read(send).await)
        })
    }

    fn write(&self, items: Vec<(TagAddress, Value)>) -> Answer<'_, Vec<Result<(), DeviceError>>> {
        Box::pin(async move {
            let mut send = Vec::new();
            let mut refused = Vec::new();
            for (a, v) in items {
                match self.own(&a) {
                    Ok(a) => {
                        send.push((a, v));
                        refused.push(None);
                    }
                    Err(e) => refused.push(Some(e)),
                }
            }
            merge(refused, self.driver.write(send).await)
        })
    }

    fn write_tag<'a>(&'a self, tag: &'a str, v: Value) -> Answer<'a, Result<(), DeviceError>> {
        Box::pin(self.driver.write_tag(tag, v))
    }

    fn shutdown(&self) -> Answer<'_, ()> {
        Box::pin(self.driver.shutdown())
    }
}

/// A running driver of any kind. Cheap to clone.
#[derive(Clone)]
pub struct Handle(Arc<dyn AnyDriver>);

impl Handle {
    pub fn new<D: Driver>(
        driver: D,
        address: impl Fn(&TagAddress) -> Option<D::Address> + Send + Sync + 'static,
    ) -> Handle {
        Handle(Arc::new(Adapter { driver, address }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Vec<TagUpdate>>> {
        self.0.subscribe()
    }

    pub fn status(&self) -> watch::Receiver<DriverStatus> {
        self.0.status()
    }

    pub async fn read(&self, addresses: Vec<TagAddress>) -> Vec<Result<Value, DeviceError>> {
        self.0.read(addresses).await
    }

    pub async fn write(&self, items: Vec<(TagAddress, Value)>) -> Vec<Result<(), DeviceError>> {
        self.0.write(items).await
    }

    pub async fn write_tag(&self, tag: &str, value: Value) -> Result<(), DeviceError> {
        self.0.write_tag(tag, value).await
    }

    pub async fn shutdown(&self) {
        self.0.shutdown().await
    }
}

impl From<S7Driver> for Handle {
    fn from(d: S7Driver) -> Handle {
        Handle::new(d, |a| a.s7().cloned())
    }
}

/// The scan groups with the driver's own addresses.
fn groups<A>(
    cfg: &DeviceConfig,
    address: impl Fn(&TagAddress) -> Option<A>,
) -> Result<Vec<ScanGroup<A>>, String> {
    cfg.groups
        .iter()
        .map(|g| g.try_map(|a| address(a).ok_or_else(|| format!("`{a}` does not fit this device"))))
        .collect()
}

fn connect(cfg: &DeviceConfig) -> Result<Handle, String> {
    Ok(match &cfg.link {
        Link::Mqtt(s) => {
            crate::mqtt_receive::spawn(&cfg.name, s, groups(cfg, crate::mqtt_receive::source)?)
        }
        Link::Dali(link) => {
            let mut c = skipper_dali::DriverConfig::new(cfg.name.clone(), link.clone());
            c.groups = groups(cfg, |a| a.dali().cloned())?;
            Handle::new(DaliDriver::spawn(c), |a| a.dali().cloned())
        }
        Link::Modbus(link) => {
            let mut c = skipper_modbus::DriverConfig::new(cfg.name.clone(), link.clone());
            c.groups = groups(cfg, |a| a.modbus().cloned())?;
            Handle::new(ModbusDriver::spawn(c), |a| a.modbus().cloned())
        }
        Link::Snmp(s) => crate::snmp::spawn(&cfg.name, s, groups(cfg, |a| a.snmp().cloned())?),
        Link::S7 { link, max_gap } => {
            let mut c = DriverConfig::new(cfg.name.clone(), link.clone());
            c.max_gap = *max_gap;
            c.groups = groups(cfg, |a| a.s7().cloned())?;
            S7Driver::spawn(c).into()
        }
        Link::OpcUa(s) => {
            crate::opcua::spawn(&cfg.name, s, groups(cfg, crate::opcua::own_address)?)
        }
        Link::Fetch(s) => crate::fetch::spawn(&cfg.name, s, groups(cfg, |a| a.fetch().cloned())?),
    })
}

/// Start the driver of a device. `None` when it cannot start; the reason is in the log.
pub async fn spawn(
    cfg: &DeviceConfig,
    tags: &[TagInfo],
    simulator: Option<&Simulator>,
) -> Option<Handle> {
    if let Some(s) = simulator {
        let (cfg, places) = s.redirect(cfg, tags).await?;
        return Some(Handle::new(S7Driver::spawn(cfg), move |a| places.get(a)));
    }
    connect(cfg)
        .map_err(|e| error!(device = %cfg.name, error = %e, "driver not started"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_driver::TagDef;
    use std::time::Duration;

    /// A Modbus device in a simulation environment: nothing goes to its real address, and
    /// what is written is read back, by tag and by address.
    #[tokio::test]
    async fn other_kinds_are_simulated_too() {
        let real = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let at = real.local_addr().unwrap_or_else(|e| panic!("{e}"));
        let a = |s: &str| TagAddress::parse(s, None).unwrap_or_else(|e| panic!("{e}"));
        let cfg = DeviceConfig {
            name: "METER1".into(),
            link: Link::Modbus(skipper_modbus::LinkConfig::new(at.to_string())),
            groups: vec![ScanGroup {
                name: "default".into(),
                interval: Duration::from_millis(20),
                tags: vec![
                    TagDef::new("M.SP", a("HR0(INT*0.1)")),
                    TagDef::new("M.On", a("CO7")),
                    TagDef::new("M.Bit", a("HR9.3")),
                ],
            }],
        };
        let sim = Simulator::default();
        let Some(d) = spawn(&cfg, &[], Some(&sim)).await else {
            panic!("no simulated device")
        };
        let mut rx = d.subscribe();
        let first = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
        assert!(matches!(first, Ok(Ok(b)) if b.len() == 3));
        assert_eq!(d.write_tag("M.SP", Value::Real(12.5)).await, Ok(()));
        let on = vec![(a("CO7"), Value::Bool(true))];
        assert_eq!(d.write(on).await, [Ok(())]);
        let read = d
            .read(vec![a("HR0(INT*0.1)"), a("HR55"), a("CO7"), a("HR9.3")])
            .await;
        assert_eq!(read[0], Ok(Value::Real(12.5)));
        assert!(read[1].is_err(), "not a tag of this device");
        assert_eq!(read[2..], [Ok(Value::Bool(true)), Ok(Value::Bool(false))]);
        let none = tokio::time::timeout(Duration::from_millis(100), real.accept()).await;
        assert!(none.is_err(), "the real device must not see a connection");
        d.shutdown().await;
    }
}
