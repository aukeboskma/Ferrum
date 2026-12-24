//! What is in the router: the groups and scenes with the names they got at commissioning.

use crate::address::Target;
use crate::link::{Link, LinkConfig, LinkError};
use crate::message::{command, Topic};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Scene {
    pub block: u8,
    pub scene: u8,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub group: u16,
    pub name: String,
    /// Only scenes with a name.
    pub scenes: Vec<Scene>,
}

/// Something the router may refuse or not answer without making the rest useless.
fn optional(r: Result<String, LinkError>) -> Result<String, LinkError> {
    match r {
        Err(e) if !e.is_fatal() => Ok(String::new()),
        r => r,
    }
}

/// Ask for all groups and scenes, over a connection of its own.
pub async fn browse(cfg: &LinkConfig) -> Result<Vec<Group>, LinkError> {
    let mut link = Link::connect(cfg).await?;
    let ids = link.ask(&Topic::new(command::GROUPS)).await?;
    let mut groups = Vec::new();
    for id in ids.split(',').filter_map(|g| g.trim().parse().ok()) {
        let topic = Topic::of(command::GROUP_NAME, Target::Group(id));
        groups.push(Group {
            group: id,
            name: optional(link.ask(&topic).await)?.trim().to_string(),
            scenes: Vec::new(),
        });
    }
    let names = optional(link.ask(&Topic::new(command::SCENE_NAMES)).await)?;
    for (group, scene) in scenes(&names) {
        if let Some(g) = groups.iter_mut().find(|g| g.group == group) {
            g.scenes.push(scene);
        }
    }
    groups.sort_by_key(|g| g.group);
    Ok(groups)
}

/// `@1.1.1:Morning@1.1.2:Afternoon`: group, block and scene, and the name.
fn scenes(text: &str) -> Vec<(u16, Scene)> {
    let mut out: Vec<(u16, Scene)> = Vec::new();
    for part in text.split('@').skip(1) {
        let parsed = part.split_once(':').and_then(|(place, name)| {
            let mut n = place.split('.').map(str::parse::<u16>);
            let mut next = || n.next()?.ok();
            let (group, block, scene) = (next()?, next()?, next()?);
            let scene = Scene {
                block: block.try_into().ok()?,
                scene: scene.try_into().ok()?,
                name: name.to_string(),
            };
            n.next().is_none().then_some((group, scene))
        });
        match (parsed, out.last_mut()) {
            (Some(s), _) => out.push(s),
            // An @ in the name itself.
            (None, Some((_, s))) => s.name += &format!("@{part}"),
            (None, None) => {}
        }
    }
    for (_, s) in &mut out {
        s.name = s.name.trim().trim_end_matches(',').to_string();
    }
    out.retain(|(_, s)| !s.name.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_names() {
        let s = scenes("@1.1.1:Morning@1.2.16:Clean @ night@30.1.2:");
        let found: Vec<_> = s
            .iter()
            .map(|(g, s)| (*g, s.block, s.scene, s.name.as_str()))
            .collect();
        assert_eq!(found, [(1, 1, 1, "Morning"), (1, 2, 16, "Clean @ night")]);
    }
}
