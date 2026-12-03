use std::collections::BTreeMap;

use doxland_seal::Principal;

const CONFIG_MAX: usize = 16_384;
const UIDS_MAX: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Env {
    Production,
    Qa,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryLock {
    Required,
    BestEffort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub env: Env,
    pub memory_lock: MemoryLock,
    pub principals: BTreeMap<Principal, Vec<u32>>,
    pub operators: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

fn error(line: usize, what: &str) -> ConfigError {
    ConfigError(format!("config line {line}: {what}"))
}

fn string_value(raw: &str, line: usize) -> Result<&str, ConfigError> {
    raw.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|inner| !inner.contains('"') && !inner.contains('\\'))
        .ok_or_else(|| error(line, "expected a quoted string"))
}

fn uid_list(raw: &str, line: usize) -> Result<Vec<u32>, ConfigError> {
    let inner = raw
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(|| error(line, "expected a list of uids"))?;
    let mut out = Vec::new();
    for item in inner.split(',').map(str::trim) {
        if item.is_empty() || !item.bytes().all(|b| b.is_ascii_digit()) || item.len() > 10 {
            return Err(error(line, "uids are decimal numbers"));
        }
        let uid: u32 = item.parse().map_err(|_| error(line, "uid out of range"))?;
        if out.contains(&uid) {
            return Err(error(line, "duplicate uid"));
        }
        out.push(uid);
    }
    if out.len() > UIDS_MAX {
        return Err(error(line, "too many uids"));
    }
    Ok(out)
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, ConfigError> {
        if text.len() > CONFIG_MAX {
            return Err(ConfigError("config file too large".to_owned()));
        }
        let mut env = None;
        let mut memory_lock = None;
        let mut principals = BTreeMap::new();
        let mut operators = None;
        let mut section = "";
        for (index, raw) in text.lines().enumerate() {
            let line = index + 1;
            let content = raw.split('#').next().unwrap_or("").trim();
            if content.is_empty() {
                continue;
            }
            if let Some(name) = content.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
                if name != "principals" || section == "principals" {
                    return Err(error(line, "only one [principals] section is allowed"));
                }
                section = "principals";
                continue;
            }
            let (key, value) = content
                .split_once('=')
                .map(|(k, v)| (k.trim(), v.trim()))
                .ok_or_else(|| error(line, "expected key = value"))?;
            match (section, key) {
                ("", "env") if env.is_none() => {
                    env = Some(match string_value(value, line)? {
                        "production" => Env::Production,
                        "qa" => Env::Qa,
                        _ => return Err(error(line, "env is \"production\" or \"qa\"")),
                    });
                }
                ("", "memory_lock") if memory_lock.is_none() => {
                    memory_lock = Some(match string_value(value, line)? {
                        "required" => MemoryLock::Required,
                        "best_effort" => MemoryLock::BestEffort,
                        _ => {
                            return Err(error(
                                line,
                                "memory_lock is \"required\" or \"best_effort\"",
                            ));
                        }
                    });
                }
                ("principals", "operator") if operators.is_none() => {
                    operators = Some(uid_list(value, line)?);
                }
                ("principals", name) => {
                    let principal =
                        Principal::parse(name).ok_or_else(|| error(line, "unknown principal"))?;
                    if principals.contains_key(&principal) {
                        return Err(error(line, "duplicate principal"));
                    }
                    principals.insert(principal, uid_list(value, line)?);
                }
                _ => return Err(error(line, "unknown or repeated key")),
            }
        }
        let env = env.ok_or_else(|| ConfigError("env is required".to_owned()))?;
        let memory_lock = memory_lock.unwrap_or(MemoryLock::Required);
        if env == Env::Production && memory_lock == MemoryLock::BestEffort {
            return Err(ConfigError(
                "memory_lock = \"best_effort\" is only accepted with env = \"qa\"".to_owned(),
            ));
        }
        let config = Config {
            env,
            memory_lock,
            principals,
            operators: operators.unwrap_or_else(|| vec![0]),
        };
        if env == Env::Production && (config.shared_uids() || config.operator_is_service()) {
            return Err(ConfigError(
                "every uid must belong to exactly one principal, and operators to none".to_owned(),
            ));
        }
        Ok(config)
    }

    fn operator_is_service(&self) -> bool {
        self.operators
            .iter()
            .any(|uid| self.principal_of(*uid).is_some())
    }

    pub fn principal_of(&self, uid: u32) -> Option<Principal> {
        self.principals
            .iter()
            .find(|(_, uids)| uids.contains(&uid))
            .map(|(principal, _)| *principal)
    }

    pub fn is_operator(&self, uid: u32) -> bool {
        self.operators.contains(&uid)
    }

    pub fn shared_uids(&self) -> bool {
        let mut seen = Vec::new();
        for uids in self.principals.values() {
            for uid in uids {
                if seen.contains(uid) {
                    return true;
                }
                seen.push(*uid);
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_config() {
        let config = Config::parse(
            "env = \"production\"\n# comment\n[principals]\ncore = [998]\nweb = [997, 1001]\ntgbot = [996]\npay = [995]\noperator = [0]\n",
        )
        .unwrap();
        assert_eq!(config.env, Env::Production);
        assert_eq!(config.memory_lock, MemoryLock::Required);
        assert_eq!(config.principal_of(997), Some(Principal::Web));
        assert_eq!(config.principal_of(1001), Some(Principal::Web));
        assert_eq!(config.principal_of(5), None);
        assert!(config.is_operator(0));
        assert!(!config.shared_uids());
    }

    #[test]
    fn qa_config() {
        let config = Config::parse("env = \"qa\"\nmemory_lock = \"best_effort\"\n").unwrap();
        assert_eq!(config.env, Env::Qa);
        assert_eq!(config.memory_lock, MemoryLock::BestEffort);
        assert_eq!(config.operators, vec![0]);
    }

    #[test]
    fn strictness() {
        for bad in [
            "",
            "env = production",
            "env = \"staging\"",
            "env = \"qa\"\nenv = \"qa\"",
            "env = \"production\"\nmemory_lock = \"best_effort\"",
            "env = \"qa\"\nextra = 1",
            "env = \"qa\"\n[other]",
            "env = \"qa\"\n[principals]\n[principals]",
            "env = \"qa\"\n[principals]\nscanner = [5]",
            "env = \"qa\"\n[principals]\ncore = [1]\ncore = [2]",
            "env = \"qa\"\n[principals]\ncore = [1, 1]",
            "env = \"qa\"\n[principals]\ncore = [-1]",
            "env = \"qa\"\n[principals]\ncore = [99999999999]",
            "env = \"qa\"\n[principals]\ncore = 5",
            "env = \"qa\\\"\"",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad:?}");
        }
        let shared = Config::parse("env = \"qa\"\n[principals]\ncore = [1]\nweb = [1]\n").unwrap();
        assert!(shared.shared_uids());
    }

    #[test]
    fn production_refuses_ambiguous_uids() {
        for bad in [
            "env = \"production\"\n[principals]\ncore = [998]\nweb = [998]\n",
            "env = \"production\"\n[principals]\ncore = [998]\nweb = [997, 998]\n",
            "env = \"production\"\n[principals]\ncore = [0]\noperator = [0]\n",
            "env = \"production\"\n[principals]\ncore = [0]\n",
            "env = \"production\"\n[principals]\ntgbot = [5]\noperator = [5]\n",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad:?}");
        }
        let ok = Config::parse("env = \"production\"\n[principals]\nweb = [997]\noperator = [0]\n");
        assert!(ok.is_ok());
    }
}
