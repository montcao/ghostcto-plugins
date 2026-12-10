//! The GhostCTO plugin contract: which profiles exist, what each is called,
//! and which delivery role it holds, read from `contract/contract.json` in the
//! installed plugin so the pane follows the profiles without copying them.
//!
//! A plugin without the file (releases before the contract) gets the copy of
//! contract v1 built into the pane. A newer contract than the pane reads also
//! falls back to that copy, with a notice to update the pane.

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::events::Event;
use crate::roster::Category;

/// Highest contract version this pane reads.
pub const CONTRACT: u32 = 1;
/// Highest hook event version this pane reads.
pub const EVENTS: u32 = 1;

const BUILTIN: &str = include_str!("../contract/contract-v1.json");

#[derive(Clone, Debug, Deserialize)]
pub struct Contract {
    pub contract: u32,
    pub events: u32,
    pub plugin: String,
    pub profiles: Vec<Entry>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub category: String,
    #[serde(default)]
    pub role: Option<String>,
    pub skills: Vec<String>,
}

/// The profiles holding each delivery role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roles {
    pub coordinator: String,
    pub security: String,
    pub commit: String,
}

impl Default for Roles {
    fn default() -> Self {
        builtin().roles()
    }
}

pub fn builtin() -> Contract {
    serde_json::from_str(BUILTIN).expect("built-in contract parses")
}

/// The contract in `plugin_dir`, or the built-in one with a notice saying why.
pub fn load(plugin_dir: Option<&Path>) -> (Contract, Option<String>) {
    let Some(text) =
        plugin_dir.and_then(|d| fs::read_to_string(d.join("contract/contract.json")).ok())
    else {
        return (builtin(), None);
    };
    match serde_json::from_str::<Contract>(&text) {
        Ok(c) if c.contract <= CONTRACT && c.events <= EVENTS => (c, None),
        Ok(c) => (
            builtin(),
            Some(format!(
                "GhostCTO profiles use contract {} and events {}; this pane reads {CONTRACT} and {EVENTS}. Update the GhostCTO herdr pane.",
                c.contract, c.events
            )),
        ),
        Err(_) => (
            builtin(),
            Some(
                "The GhostCTO plugin's contract.json is unreadable; using the built-in copy."
                    .into(),
            ),
        ),
    }
}

impl Contract {
    /// The profile a skill name starts: an exact match in the contract, else
    /// a `<plugin>:<id>` or `<plugin>-<id>` name for a profile newer than it.
    pub fn slug_for_skill(&self, skill: &str) -> Option<String> {
        if let Some(entry) = self
            .profiles
            .iter()
            .find(|p| p.skills.iter().any(|s| s == skill))
        {
            return Some(entry.id.clone());
        }
        let id = skill
            .strip_prefix(&format!("{}:", self.plugin))
            .or_else(|| skill.strip_prefix(&format!("{}-", self.plugin)))?;
        let valid = !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        valid.then(|| id.to_string())
    }

    /// Sets the event's profile from its skill name.
    pub fn resolve(&self, event: &mut Event) {
        event.profile = if event.skill.is_empty() {
            None
        } else {
            self.slug_for_skill(&event.skill)
        };
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn category(&self, id: &str) -> Category {
        match self.entry(id).map(|e| e.category.as_str()) {
            Some("Build") => Category::Build,
            Some("Quality") => Category::Quality,
            Some("Communication") => Category::Communication,
            _ => Category::Unlisted,
        }
    }

    /// Display order: the coordinator first, then contract order.
    pub fn rank(&self, id: &str) -> usize {
        if self.holder("coordinator") == Some(id) {
            return 0;
        }
        self.profiles
            .iter()
            .position(|p| p.id == id)
            .map_or(self.profiles.len() + 1, |i| i + 1)
    }

    fn holder(&self, role: &str) -> Option<&str> {
        self.profiles
            .iter()
            .find(|p| p.role.as_deref() == Some(role))
            .map(|p| p.id.as_str())
    }

    /// Each role's profile, from the built-in contract where this one lacks it.
    pub fn roles(&self) -> Roles {
        let builtin = builtin();
        let pick = |role: &str| {
            self.holder(role)
                .or_else(|| builtin.holder(role))
                .expect("the built-in contract holds every role")
                .to_string()
        };
        Roles {
            coordinator: pick("coordinator"),
            security: pick("security-review"),
            commit: pick("commit"),
        }
    }
}

/// Parses an event line and resolves its profile with the built-in contract.
#[cfg(test)]
pub fn event(line: &str) -> Event {
    let mut e = crate::events::parse_line(line).expect("test event parses");
    builtin().resolve(&mut e);
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Kind;

    fn temp_plugin(json: Option<&str>) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ghostcto-contract-{}-{}",
            std::process::id(),
            json.map_or(0, |j| j.len())
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("contract")).unwrap();
        if let Some(j) = json {
            fs::write(dir.join("contract/contract.json"), j).unwrap();
        }
        dir
    }

    #[test]
    fn skill_names_map_through_the_contract() {
        let c = builtin();
        assert_eq!(
            c.slug_for_skill("ghostcto:start").as_deref(),
            Some("bigboss")
        );
        assert_eq!(
            c.slug_for_skill("ghostcto-bigboss").as_deref(),
            Some("bigboss")
        );
        assert_eq!(
            c.slug_for_skill("ghostcto:committer").as_deref(),
            Some("committer")
        );
        assert_eq!(
            c.slug_for_skill("ghostcto:newer-profile").as_deref(),
            Some("newer-profile")
        );
        assert_eq!(c.slug_for_skill("ghostcto:Bad Name"), None);
        assert_eq!(c.slug_for_skill("ghostcto:../x"), None);
        assert_eq!(c.slug_for_skill("superpowers:brainstorm"), None);
    }

    #[test]
    fn roles_come_from_the_contract() {
        let mut c = builtin();
        assert_eq!(
            c.roles(),
            Roles {
                coordinator: "bigboss".into(),
                security: "security".into(),
                commit: "committer".into()
            }
        );
        for p in &mut c.profiles {
            if p.role.as_deref() == Some("security-review") {
                p.role = None;
            }
            if p.id == "lint-fixer" {
                p.role = Some("security-review".into());
            }
        }
        assert_eq!(
            c.roles().security,
            "lint-fixer",
            "a renamed reviewer follows"
        );
        assert_eq!(c.rank("bigboss"), 0);
        assert!(c.rank("developer") < c.rank("web-designer"));
        assert_eq!(c.category("security"), Category::Quality);
        assert_eq!(c.category("unknown"), Category::Unlisted);
    }

    #[test]
    fn loads_the_plugin_contract_or_falls_back() {
        let (c, notice) = load(None);
        assert!(notice.is_none() && c.contract == 1);
        let (c, notice) = load(Some(&temp_plugin(None)));
        assert!(notice.is_none() && c.profiles.len() == builtin().profiles.len());
        let renamed = BUILTIN.replace("\"Security\"", "\"Guardian\"");
        let (c, notice) = load(Some(&temp_plugin(Some(&renamed))));
        assert!(notice.is_none());
        assert_eq!(c.entry("security").unwrap().name, "Guardian");
        let newer = BUILTIN.replacen("\"contract\": 1", "\"contract\": 2", 1);
        let (c, notice) = load(Some(&temp_plugin(Some(&newer))));
        assert!(notice.unwrap().contains("Update the GhostCTO herdr pane"));
        assert_eq!(c.contract, 1, "falls back to the built-in copy");
        let (_, notice) = load(Some(&temp_plugin(Some("{"))));
        assert!(notice.unwrap().contains("unreadable"));
    }

    /// Replays a samples file through the parser and the contract.
    fn replay(text: &str, c: &Contract) {
        let samples: serde_json::Value = serde_json::from_str(text).unwrap();
        assert!(
            samples["events"].as_u64().unwrap() <= EVENTS as u64,
            "newer events"
        );
        let mut seen = 0;
        for case in samples["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            if case["event"].is_null() {
                continue;
            }
            seen += 1;
            let mut e = crate::events::parse_line(&case["event"].to_string())
                .unwrap_or_else(|| panic!("{name}: does not parse"));
            c.resolve(&mut e);
            assert!(e.v <= EVENTS && e.ts > 0 && !e.pane.is_empty(), "{name}");
            match e.kind() {
                Some(Kind::Skill) => assert!(e.profile.is_some(), "{name}: no profile"),
                Some(Kind::Tool) => assert!(!e.tool.is_empty(), "{name}"),
                Some(Kind::Stop) => assert!(!e.transcript.is_empty(), "{name}"),
                None => panic!("{name}: unknown kind"),
            }
        }
        assert!(seen >= 5);
    }

    #[test]
    fn sample_events_from_the_hook_parse_and_resolve() {
        replay(include_str!("../contract/herdr-events-v1.json"), &builtin());
    }

    #[test]
    #[ignore = "needs GHOSTCTO_PROFILES_DIR, a ghostcto-profiles checkout; CI runs it"]
    fn compat_with_a_published_profiles_release() {
        let root = std::env::var("GHOSTCTO_PROFILES_DIR").expect("GHOSTCTO_PROFILES_DIR");
        let plugin = Path::new(&root).join("plugins/ghostcto");
        let (c, notice) = load(Some(&plugin));
        assert!(notice.is_none(), "{notice:?}");
        let mut bundled = Vec::new();
        for entry in fs::read_dir(plugin.join("skills")).expect("plugin skills") {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let id = c
                .slug_for_skill(&format!("{}:{name}", c.plugin))
                .unwrap_or_else(|| panic!("plugin skill {name} has no profile id"));
            assert!(
                c.entry(&id).is_some(),
                "plugin skill {name} is not in the contract"
            );
            bundled.push(id);
        }
        let roles = c.roles();
        for id in [roles.coordinator, roles.security, roles.commit] {
            assert!(bundled.contains(&id), "role holder {id} is not bundled");
        }
        if let Ok(text) = fs::read_to_string(plugin.join("contract/herdr-events-v1.json")) {
            replay(&text, &c);
        }
    }
}
