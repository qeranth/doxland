use std::fmt::Write as _;

use doxland_seal::keyring::{EntryState, ID_LEN};
use doxland_seal::proto::{Cursor, Malformed, Writer};
use doxland_seal::{Principal, PurposeKeyId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub principal: u8,
    pub domain: u8,
    pub rows: u64,
    pub age: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generation {
    pub generation: u32,
    pub state: u8,
    pub since: u64,
    pub reports: Vec<Report>,
    pub zero_runs: Vec<(u8, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurposeVersion {
    pub key: u8,
    pub version: u32,
    pub state: u8,
    pub since: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub unsealed: bool,
    pub arena: u8,
    pub memory_locked: bool,
    pub keyring_id: [u8; ID_LEN],
    pub revision: u64,
    pub methods: u8,
    pub unsealed_for: u64,
    pub failures: u32,
    pub backoff: u64,
    pub shares_have: u8,
    pub shares_need: u8,
    pub generations: Vec<Generation>,
    pub purposes: Vec<PurposeVersion>,
    pub connections: Vec<(u8, u16)>,
    pub now: u64,
}

const LIST_MAX: usize = 4_096;

fn count<T>(items: &[T]) -> u16 {
    u16::try_from(items.len()).unwrap_or(u16::MAX)
}

impl Status {
    pub fn write(&self, w: &mut Writer<'_>) {
        w.u8(u8::from(self.unsealed));
        w.u8(self.arena);
        w.u8(u8::from(self.memory_locked));
        w.bytes(&self.keyring_id);
        w.u64(self.revision);
        w.u8(self.methods);
        w.u64(self.unsealed_for);
        w.u32(self.failures);
        w.u64(self.backoff);
        w.u8(self.shares_have);
        w.u8(self.shares_need);
        w.u16(count(&self.generations));
        for generation in &self.generations {
            w.u32(generation.generation);
            w.u8(generation.state);
            w.u64(generation.since);
            w.u8(u8::try_from(generation.reports.len()).unwrap_or(u8::MAX));
            for report in &generation.reports {
                w.u8(report.principal);
                w.u8(report.domain);
                w.u64(report.rows);
                w.u64(report.age);
            }
            w.u8(u8::try_from(generation.zero_runs.len()).unwrap_or(u8::MAX));
            for (principal, since) in &generation.zero_runs {
                w.u8(*principal);
                w.u64(*since);
            }
        }
        w.u16(count(&self.purposes));
        for purpose in &self.purposes {
            w.u8(purpose.key);
            w.u32(purpose.version);
            w.u8(purpose.state);
            w.u64(purpose.since);
        }
        w.u8(u8::try_from(self.connections.len()).unwrap_or(u8::MAX));
        for (principal, connections) in &self.connections {
            w.u8(*principal);
            w.u16(*connections);
        }
        w.u64(self.now);
    }

    pub fn parse(fields: &[u8]) -> Result<Status, Malformed> {
        let mut c = Cursor::new(fields);
        let unsealed = c.u8()? == 1;
        let arena = c.u8()?;
        let memory_locked = c.u8()? == 1;
        let keyring_id = *c.array::<ID_LEN>()?;
        let revision = c.u64()?;
        let methods = c.u8()?;
        let unsealed_for = c.u64()?;
        let failures = c.u32()?;
        let backoff = c.u64()?;
        let shares_have = c.u8()?;
        let shares_need = c.u8()?;
        let generation_count = usize::from(c.u16()?);
        if generation_count > LIST_MAX {
            return Err(Malformed);
        }
        let mut generations = Vec::with_capacity(generation_count);
        for _ in 0..generation_count {
            let generation = c.u32()?;
            let state = c.u8()?;
            let since = c.u64()?;
            let reports_count = c.u8()?;
            let mut reports = Vec::with_capacity(usize::from(reports_count));
            for _ in 0..reports_count {
                reports.push(Report {
                    principal: c.u8()?,
                    domain: c.u8()?,
                    rows: c.u64()?,
                    age: c.u64()?,
                });
            }
            let runs_count = c.u8()?;
            let mut zero_runs = Vec::with_capacity(usize::from(runs_count));
            for _ in 0..runs_count {
                zero_runs.push((c.u8()?, c.u64()?));
            }
            generations.push(Generation {
                generation,
                state,
                since,
                reports,
                zero_runs,
            });
        }
        let purpose_count = usize::from(c.u16()?);
        if purpose_count > LIST_MAX {
            return Err(Malformed);
        }
        let mut purposes = Vec::with_capacity(purpose_count);
        for _ in 0..purpose_count {
            purposes.push(PurposeVersion {
                key: c.u8()?,
                version: c.u32()?,
                state: c.u8()?,
                since: c.u64()?,
            });
        }
        let connection_count = c.u8()?;
        let mut connections = Vec::with_capacity(usize::from(connection_count));
        for _ in 0..connection_count {
            connections.push((c.u8()?, c.u16()?));
        }
        let now = c.u64()?;
        c.finish()?;
        Ok(Status {
            unsealed,
            arena,
            memory_locked,
            keyring_id,
            revision,
            methods,
            unsealed_for,
            failures,
            backoff,
            shares_have,
            shares_need,
            generations,
            purposes,
            connections,
            now,
        })
    }

    fn state_name(state: u8) -> &'static str {
        match EntryState::from_byte(state) {
            Some(EntryState::Active) => "active",
            Some(EntryState::Retiring) => "retiring",
            Some(EntryState::Retired) => "retired",
            None => "unknown",
        }
    }

    fn principal_name(id: u8) -> &'static str {
        Principal::from_id(id).map_or("operator", Principal::name)
    }

    fn arena_name(&self) -> &'static str {
        match self.arena {
            1 => "secretmem",
            2 => "anonymous",
            _ => "unknown",
        }
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        let hex = crate::log::hex(&self.keyring_id);
        let _ = write!(
            out,
            "state: {}\nkeyring: {hex}\nrevision: {}\nmethods:{}{}\narena: {}\nmemory: {}\n",
            if self.unsealed { "unsealed" } else { "sealed" },
            self.revision,
            if self.methods & 1 != 0 {
                " passphrase"
            } else {
                ""
            },
            if self.methods & 2 != 0 { " shares" } else { "" },
            self.arena_name(),
            if self.memory_locked {
                "locked"
            } else {
                "unlocked"
            },
        );
        if self.unsealed {
            let _ = writeln!(out, "unsealed for: {} s", self.unsealed_for);
        }
        if self.failures > 0 || self.backoff > 0 {
            let _ = writeln!(
                out,
                "failed unseals: {} (next attempt in {} s)",
                self.failures, self.backoff
            );
        }
        if self.shares_need > 0 {
            let _ = writeln!(
                out,
                "shares: {} of {} submitted",
                self.shares_have, self.shares_need
            );
        }
        for generation in &self.generations {
            let _ = writeln!(
                out,
                "kek {}: {} since {}",
                generation.generation,
                Self::state_name(generation.state),
                generation.since
            );
            for report in &generation.reports {
                let _ = writeln!(
                    out,
                    "  {} domain 0x{:02x}: {} rows ({} s ago)",
                    Self::principal_name(report.principal),
                    report.domain,
                    report.rows,
                    report.age
                );
            }
            for (principal, since) in &generation.zero_runs {
                let _ = writeln!(
                    out,
                    "  {} zero since {since} ({} s)",
                    Self::principal_name(*principal),
                    self.now.saturating_sub(*since)
                );
            }
        }
        for purpose in &self.purposes {
            let name = PurposeKeyId::from_id(purpose.key).map_or("unknown", PurposeKeyId::name);
            let _ = writeln!(
                out,
                "purpose {name} v{}: {} since {}",
                purpose.version,
                Self::state_name(purpose.state),
                purpose.since
            );
        }
        for (principal, connections) in &self.connections {
            let _ = writeln!(
                out,
                "connections {}: {connections}",
                Self::principal_name(*principal)
            );
        }
        out
    }

    pub fn json(&self) -> String {
        let generations: Vec<String> = self
            .generations
            .iter()
            .map(|g| {
                let reports: Vec<String> = g
                    .reports
                    .iter()
                    .map(|r| {
                        format!(
                            "{{\"principal\":\"{}\",\"domain\":{},\"rows\":{},\"age\":{}}}",
                            Self::principal_name(r.principal),
                            r.domain,
                            r.rows,
                            r.age
                        )
                    })
                    .collect();
                let runs: Vec<String> = g
                    .zero_runs
                    .iter()
                    .map(|(principal, since)| {
                        format!(
                            "{{\"principal\":\"{}\",\"since\":{since}}}",
                            Self::principal_name(*principal)
                        )
                    })
                    .collect();
                format!(
                    "{{\"generation\":{},\"state\":\"{}\",\"since\":{},\"reports\":[{}],\"zero_runs\":[{}]}}",
                    g.generation,
                    Self::state_name(g.state),
                    g.since,
                    reports.join(","),
                    runs.join(",")
                )
            })
            .collect();
        let purposes: Vec<String> = self
            .purposes
            .iter()
            .map(|p| {
                format!(
                    "{{\"purpose\":\"{}\",\"version\":{},\"state\":\"{}\",\"since\":{}}}",
                    PurposeKeyId::from_id(p.key).map_or("unknown", PurposeKeyId::name),
                    p.version,
                    Self::state_name(p.state),
                    p.since
                )
            })
            .collect();
        let connections: Vec<String> = self
            .connections
            .iter()
            .map(|(p, n)| format!("\"{}\":{n}", Self::principal_name(*p)))
            .collect();
        let hex = crate::log::hex(&self.keyring_id);
        format!(
            "{{\"state\":\"{}\",\"keyring_id\":\"{hex}\",\"revision\":{},\"methods\":{},\"arena\":\"{}\",\"memory_locked\":{},\"unsealed_for\":{},\"failures\":{},\"backoff\":{},\"shares\":{{\"have\":{},\"need\":{}}},\"generations\":[{}],\"purposes\":[{}],\"connections\":{{{}}},\"now\":{}}}\n",
            if self.unsealed { "unsealed" } else { "sealed" },
            self.revision,
            self.methods,
            self.arena_name(),
            self.memory_locked,
            self.unsealed_for,
            self.failures,
            self.backoff,
            self.shares_have,
            self.shares_need,
            generations.join(","),
            purposes.join(","),
            connections.join(","),
            self.now
        )
    }

    pub fn textfile(&self) -> String {
        let mut out = String::new();
        out.push_str("# HELP doxland_keyd_up 1 when keyd answered the status request.\n# TYPE doxland_keyd_up gauge\ndoxland_keyd_up 1\n");
        let _ = write!(
            out,
            "# HELP doxland_keyd_unsealed 1 while keyd is unsealed.\n# TYPE doxland_keyd_unsealed gauge\ndoxland_keyd_unsealed {}\n",
            u8::from(self.unsealed)
        );
        let _ = write!(
            out,
            "# HELP doxland_keyd_keyring_revision Revision of the keyring file.\n# TYPE doxland_keyd_keyring_revision gauge\ndoxland_keyd_keyring_revision {}\n",
            self.revision
        );
        let _ = write!(
            out,
            "# HELP doxland_keyd_arena Kind of memory that holds the keys.\n# TYPE doxland_keyd_arena gauge\ndoxland_keyd_arena{{kind=\"{}\"}} 1\n",
            self.arena_name()
        );
        let _ = write!(
            out,
            "# HELP doxland_keyd_memory_locked 1 when keyd runs with mlockall.\n# TYPE doxland_keyd_memory_locked gauge\ndoxland_keyd_memory_locked {}\n",
            u8::from(self.memory_locked)
        );
        let _ = write!(
            out,
            "# HELP doxland_keyd_unseal_failures Failed unseal attempts since the last success.\n# TYPE doxland_keyd_unseal_failures gauge\ndoxland_keyd_unseal_failures {}\n",
            self.failures
        );
        let active_age = self
            .generations
            .iter()
            .find(|g| g.state == EntryState::Active.byte())
            .map(|g| self.now.saturating_sub(g.since));
        if let Some(age) = active_age {
            let _ = write!(
                out,
                "# HELP doxland_keyd_kek_age_seconds Age of the active key-encryption key.\n# TYPE doxland_keyd_kek_age_seconds gauge\ndoxland_keyd_kek_age_seconds {age}\n"
            );
        }
        out.push_str("# HELP doxland_keyd_generations Key-encryption key generations by state.\n# TYPE doxland_keyd_generations gauge\n");
        for state in [
            EntryState::Active,
            EntryState::Retiring,
            EntryState::Retired,
        ] {
            let n = self
                .generations
                .iter()
                .filter(|g| g.state == state.byte())
                .count();
            let _ = writeln!(
                out,
                "doxland_keyd_generations{{state=\"{}\"}} {n}",
                Self::state_name(state.byte())
            );
        }
        let oldest_retiring = self
            .generations
            .iter()
            .filter(|g| g.state == EntryState::Retiring.byte())
            .min_by_key(|g| g.generation);
        if let Some(generation) = oldest_retiring {
            out.push_str("# HELP doxland_keyd_zero_run_seconds How long each principal has reported zero rows for the oldest retiring generation (persisted across restarts).\n# TYPE doxland_keyd_zero_run_seconds gauge\n");
            for (principal, since) in &generation.zero_runs {
                let _ = writeln!(
                    out,
                    "doxland_keyd_zero_run_seconds{{principal=\"{}\"}} {}",
                    Self::principal_name(*principal),
                    self.now.saturating_sub(*since)
                );
            }
        }
        out.push_str("# HELP doxland_keyd_connections Open connections by principal.\n# TYPE doxland_keyd_connections gauge\n");
        for (principal, connections) in &self.connections {
            let _ = writeln!(
                out,
                "doxland_keyd_connections{{principal=\"{}\"}} {connections}",
                Self::principal_name(*principal)
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doxland_seal::proto::{LENGTH_LEN, Status as Code, parse_response};

    #[test]
    fn round_trip_and_renderings() {
        let status = Status {
            unsealed: true,
            arena: 1,
            memory_locked: true,
            keyring_id: [7; ID_LEN],
            revision: 4,
            methods: 3,
            unsealed_for: 10,
            failures: 0,
            backoff: 0,
            shares_have: 0,
            shares_need: 0,
            generations: vec![
                Generation {
                    generation: 2,
                    state: 1,
                    since: 100,
                    reports: vec![Report {
                        principal: 1,
                        domain: 1,
                        rows: 5,
                        age: 3,
                    }],
                    zero_runs: Vec::new(),
                },
                Generation {
                    generation: 1,
                    state: 2,
                    since: 90,
                    reports: Vec::new(),
                    zero_runs: vec![(1, 140), (2, 150)],
                },
            ],
            purposes: vec![PurposeVersion {
                key: 1,
                version: 1,
                state: 1,
                since: 100,
            }],
            connections: vec![(1, 2)],
            now: 200,
        };
        let mut buf = vec![0u8; 1024];
        let mut writer = Writer::response(&mut buf, Code::Ok, 9);
        status.write(&mut writer);
        let len = writer.finish().unwrap();
        let (_, _, fields) = parse_response(&buf[LENGTH_LEN..len]).unwrap();
        assert_eq!(Status::parse(fields).unwrap(), status);
        assert!(status.text().contains("purpose core.ids v1: active"));
        assert!(status.json().contains("\"state\":\"unsealed\""));
        assert!(
            status
                .textfile()
                .contains("doxland_keyd_kek_age_seconds 100")
        );
        assert!(Status::parse(&fields[..fields.len() - 1]).is_err());
        assert!(status.text().contains("core zero since 140 (60 s)"));
        assert!(
            status
                .json()
                .contains("\"zero_runs\":[{\"principal\":\"core\",\"since\":140}")
        );
        let textfile = status.textfile();
        assert!(textfile.contains("doxland_keyd_zero_run_seconds{principal=\"core\"} 60"));
        assert!(textfile.contains("doxland_keyd_zero_run_seconds{principal=\"web\"} 50"));
    }
}
