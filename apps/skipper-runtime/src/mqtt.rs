//! MQTT publishing from the runtime: which tags, under which topic, and starting
//! and stopping the publisher together with the drivers (active node only).

use crate::api::{Live, TagInfo};
use anyhow::Result;
use skipper_model::deploy::Model;
use skipper_model::{ResolvedTag, Resolver};
use skipper_mqtt::{MqttConfig, Publisher, Sources, TagTopic, TopicPlan};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tracing::{error, info};

/// A tag that goes to MQTT (published, or only for its alarms).
#[derive(Debug, Clone, PartialEq)]
pub struct TopicSource {
    pub tag: Arc<str>,
    /// Topic levels below the prefix: the ISA-95 path of the instance plus the attribute.
    pub path: String,
    pub publish: bool,
    pub deadband: Option<f64>,
    pub unit: Option<String>,
}

/// From deployed objects: path = instance hierarchy (`Ontvangst/Tank1/P101`) + attribute.
pub fn from_model(model: &Model, tags: &[ResolvedTag]) -> Result<Vec<TopicSource>> {
    let r = Resolver::new(&model.templates, &model.instances)?;
    Ok(tags
        .iter()
        .filter(|t| t.publish || !t.alarms.is_empty())
        .map(|t| TopicSource {
            tag: Arc::from(t.name.as_str()),
            path: format!("{}/{}", r.path(&t.instance), t.attribute),
            publish: t.publish,
            deadband: t.publish_deadband,
            unit: t.unit.clone(),
        })
        .collect())
}

/// From the TOML quick start: the tag name with `.` as level separator.
pub fn from_tags(tags: &[TagInfo]) -> Vec<TopicSource> {
    tags.iter()
        .filter(|t| t.publish || !t.alarms.is_empty())
        .map(|t| TopicSource {
            tag: Arc::from(t.name.as_str()),
            path: t.name.replace('.', "/"),
            publish: t.publish,
            deadband: None,
            unit: t.unit.clone(),
        })
        .collect()
}

pub struct Mqtt {
    cfg: Option<MqttConfig>,
    node: String,
    live: Arc<Live>,
    /// Value topics published so far, to clear the ones a new deployment drops.
    known: Arc<Mutex<HashSet<String>>>,
}

impl Mqtt {
    pub fn new(cfg: Option<MqttConfig>, node: String, live: Arc<Live>) -> Result<Mqtt> {
        let cfg = match cfg {
            Some(mut c) if c.enabled => {
                if let Some(p) = &c.password {
                    c.password = Some(crate::config::expand_env(p)?);
                }
                if c.qos > 1 {
                    anyhow::bail!("[mqtt] qos must be 0 or 1");
                }
                Some(c)
            }
            _ => None,
        };
        Ok(Mqtt {
            cfg,
            node,
            live,
            known: Arc::default(),
        })
    }

    /// Start publishing (call only on the active node). `None` without `[mqtt]`.
    pub fn start(&self, sources: &[TopicSource]) -> Option<Publisher> {
        let cfg = self.cfg.clone()?;
        let plan: TopicPlan = sources
            .iter()
            .map(|s| {
                (
                    s.tag.clone(),
                    TagTopic {
                        topic: skipper_mqtt::payload::topic(&cfg.prefix, [s.path.as_str()]),
                        publish: s.publish,
                        deadband: s.deadband,
                        unit: s.unit.clone(),
                    },
                )
            })
            .collect();
        let published = plan.values().filter(|t| t.publish).count();
        let (l1, l2, l3) = (self.live.clone(), self.live.clone(), self.live.clone());
        let src = Sources {
            values: self.live.tx.subscribe(),
            alarms: self.live.alarm_tx.subscribe(),
            snapshot: Arc::new(move || {
                l1.values
                    .read()
                    .map(|v| v.iter().map(|(k, s)| (k.clone(), s.clone())).collect())
                    .unwrap_or_default()
            }),
            alarm_list: Arc::new(move || l2.alarm_list_all()),
            alarm_classes: Arc::new(move || l3.alarm_feed.classes().iter().map(|c| c.to).collect()),
        };
        let broker = format!("{}:{}", cfg.host, cfg.port());
        match Publisher::spawn(
            cfg,
            self.node.clone(),
            Arc::new(plan),
            src,
            self.known.clone(),
        ) {
            Ok(p) => {
                info!(%broker, topics = published, "MQTT publisher started");
                if let Ok(mut m) = self.live.mqtt.write() {
                    *m = Some(p.status());
                }
                Some(p)
            }
            Err(e) => {
                error!(error = %e, "MQTT publisher cannot start");
                None
            }
        }
    }

    pub async fn stop(&self, p: &mut Option<Publisher>) {
        if let Some(p) = p.take() {
            p.shutdown().await;
            if let Ok(mut m) = self.live.mqtt.write() {
                *m = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skipper_core::alarm::{AlarmDef, Condition};
    use skipper_core::DataType;
    use skipper_model::{Attribute, EquipmentLevel as L, Instance, Template};

    #[test]
    fn topics_follow_the_equipment_hierarchy() {
        let model = Model {
            templates: vec![
                Template::new("Area", L::Area),
                Template::new("Tank", L::Unit)
                    .attr(
                        Attribute::new("Temp", DataType::Real)
                            .publish(Some(0.2))
                            .unit("°C"),
                    )
                    .attr(Attribute::new("Niveau", DataType::Real).alarm(AlarmDef {
                        name: "HI".into(),
                        condition: Condition::Above { limit: 90.0 },
                        priority: 2,
                        message: String::new(),
                        message_i18n: Default::default(),
                        deadband: 0.0,
                    }))
                    .attr(Attribute::new("Teller", DataType::Int)),
            ],
            instances: vec![
                Instance::new("Ontvangst", "Area"),
                Instance::new("Tank1", "Tank").in_parent("Ontvangst"),
            ],
            devices: Vec::new(),
        };
        let r = Resolver::new(&model.templates, &model.instances).unwrap_or_else(|e| panic!("{e}"));
        let tags = r.all_tags().unwrap_or_else(|e| panic!("{e}"));
        let src = from_model(&model, &tags).unwrap_or_else(|e| panic!("{e}"));
        let get = |n: &str| src.iter().find(|s| s.tag.as_ref() == n);
        let temp = get("Tank1.Temp").unwrap_or_else(|| panic!("Temp missing"));
        assert_eq!(temp.path, "Ontvangst/Tank1/Temp");
        assert!(temp.publish);
        assert_eq!(temp.deadband, Some(0.2));
        // Only for its alarm: present, but not published.
        assert!(get("Tank1.Niveau").is_some_and(|s| !s.publish));
        assert!(get("Tank1.Teller").is_none());
    }
}
