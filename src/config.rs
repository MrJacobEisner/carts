//! Runtime configuration from environment variables.

use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub port: u16,
    pub mongo_host: String,
    pub mongo_port: u16,
    pub mongo_database: String,
    pub mongo_max_connections: usize,
    pub mongo_timeout: Duration,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// `port` and `db` are accepted as fallbacks because the Java service read them
    /// (`server.port=${port}`, `mongodb://${db}:27017/data`).
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let get = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| lookup(k).filter(|v| !v.trim().is_empty()))
        };
        fn parse<T: std::str::FromStr>(
            name: &str,
            value: Option<String>,
            default: T,
        ) -> Result<T, String> {
            match value {
                Some(v) => v
                    .trim()
                    .parse()
                    .map_err(|_| format!("invalid value for {name}: {v:?}")),
                None => Ok(default),
            }
        }
        Ok(Config {
            port: parse("PORT", get(&["PORT", "port"]), 80)?,
            mongo_host: get(&["MONGO_HOST", "db"]).unwrap_or_else(|| "carts-db".into()),
            mongo_port: parse("MONGO_PORT", get(&["MONGO_PORT"]), 27017)?,
            mongo_database: get(&["MONGO_DATABASE"]).unwrap_or_else(|| "data".into()),
            mongo_max_connections: parse(
                "MONGO_MAX_CONNECTIONS",
                get(&["MONGO_MAX_CONNECTIONS"]),
                64,
            )?,
            mongo_timeout: Duration::from_millis(parse(
                "MONGO_TIMEOUT_MS",
                get(&["MONGO_TIMEOUT_MS"]),
                10_000,
            )?),
        })
    }

    pub fn mongo_addr(&self) -> String {
        format!("{}:{}", self.mongo_host, self.mongo_port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config(vars: &[(&str, &str)]) -> Result<Config, String> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(|k| vars.get(k).cloned())
    }

    #[test]
    fn defaults_match_java_deployment() {
        let c = config(&[]).unwrap();
        assert_eq!(
            (c.port, c.mongo_addr(), c.mongo_database.as_str()),
            (80, "carts-db:27017".into(), "data")
        );
    }

    #[test]
    fn overrides_and_legacy_names() {
        let c = config(&[
            ("PORT", "8081"),
            ("db", "legacy-db"),
            ("MONGO_PORT", "1234"),
        ])
        .unwrap();
        assert_eq!((c.port, c.mongo_addr()), (8081, "legacy-db:1234".into()));
        let c = config(&[("MONGO_HOST", "new"), ("db", "legacy")]).unwrap();
        assert_eq!(c.mongo_host, "new");
        assert!(config(&[("PORT", "eighty")]).is_err());
    }
}
