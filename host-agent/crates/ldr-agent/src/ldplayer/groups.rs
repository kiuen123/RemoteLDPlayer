//! Named groups of instances: the ones made in LDMultiPlayer, and what a user may store.
use std::{collections::HashSet, path::Path};

use serde::{Deserialize, Serialize};

use super::{InstanceId, Profile};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub instances: Vec<String>,
}

/// Reads the groups of LDMultiPlayer, which is installed next to the LDPlayer folders given.
/// None without a file. It is only read: LDMultiPlayer writes back what it has in memory.
pub fn read_ldmulti<'a>(roots: impl IntoIterator<Item = &'a Path>) -> Option<Vec<Group>> {
    // The folder is really spelled like this.
    let file = |root: &Path| Some(root.parent()?.join("ldmutiplayer/data/groupsV2"));
    let bytes = roots.into_iter().filter_map(file).find_map(|path| std::fs::read(path).ok())?;
    Some(parse_ldmulti(&String::from_utf8_lossy(&bytes)))
}

/// A line with an LDPlayer version, then its groups as `name|id|id||left=0|...`. The low 24 bits
/// of an id are the instance index. Both versions have a group "Default", which becomes one.
fn parse_ldmulti(text: &str) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut profile = None;
    for line in text.lines().filter(|line| !line.is_empty()) {
        let Some((members, _)) = line.split_once("||") else {
            profile = match line {
                "leidian9" => Some(Profile::Ld9),
                "leidian14" => Some(Profile::Ld14),
                _ => None,
            };
            continue;
        };
        let Some(profile) = profile else { continue };
        let mut fields = members.split('|');
        let name = fields.next().unwrap_or_default();
        let instances = fields.filter_map(|id| {
            let index = id.parse::<u32>().ok()? & 0xFF_FFFF;
            Some(InstanceId { profile, index: index.try_into().ok()? }.to_string())
        });
        match groups.iter_mut().find(|g| g.name == name) {
            Some(group) => group.instances.extend(instances),
            None => groups.push(Group { name: name.to_owned(), instances: instances.collect() }),
        }
    }
    groups
}

/// Up to 100 groups with different names of 1 to 40 characters, each instance in at most one.
pub fn valid(groups: &[Group]) -> bool {
    let name_ok = |name: &str| {
        name.trim() == name
            && (1..=40).contains(&name.chars().count())
            && !name.chars().any(char::is_control)
    };
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    groups.len() <= 100
        && groups.iter().all(|g| {
            name_ok(&g.name)
                && names.insert(&g.name)
                && g.instances.iter().all(|id| id.parse::<InstanceId>().is_ok() && ids.insert(id))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(name: &str, instances: &[&str]) -> Group {
        Group { name: name.into(), instances: instances.iter().map(|s| (*s).into()).collect() }
    }

    #[test]
    fn reads_the_file_of_ldmultiplayer() {
        let text = "\r\nleidian14\r\nDefault|167772160|167772161||left=0|top=0|expand=1\r\n\
            leidian9\r\nDefault|83886080||left=0|expand=1\r\n\
            Nông trại|83886082|83886092||left=-1920|expand=0\r\nTrống|||left=0\r\n\
            leidian5_64\r\nOld|1||left=0\r\nleidian3";
        assert_eq!(
            parse_ldmulti(text),
            [
                group("Default", &["ld14:0", "ld14:1", "ld9:0"]),
                group("Nông trại", &["ld9:2", "ld9:12"]),
                group("Trống", &[]),
            ]
        );
        assert_eq!(parse_ldmulti("garbage\n|||\n"), []);
    }

    #[test]
    fn refuses_unclear_groups() {
        assert!(valid(&[group("A", &["ld9:1"]), group("B", &["ld9:2"])]));
        assert!(!valid(&[group("A", &["ld9:1"]), group("B", &["ld9:1"])]), "in two groups");
        assert!(!valid(&[group("A", &[]), group("A", &[])]), "same name");
        for name in ["", " A", "A\n", &"x".repeat(41)] {
            assert!(!valid(&[group(name, &[])]), "{name:?}");
        }
        assert!(!valid(&[group("A", &["ld9:01"])]));
    }
}
