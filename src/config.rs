//! Runtime configuration from environment variables and command-line flags.
//!
//! | Setting   | Flag              | Environment  | Default    |
//! |-----------|-------------------|--------------|------------|
//! | port      | `--port=N`        | `PORT`       | `80`       |
//! | Mongo URI | `--mongo-uri=URI` | `MONGO_URI`  | (unset)    |
//! | Mongo host| `--db=HOST`       | `MONGO_HOST` | `carts-db` |
//! | database  |                   | `MONGO_DB`   | `data`     |
//!
//! `MONGO_URI` (`mongodb://host[:port][/db]`) wins over `MONGO_HOST`.
//! `--db` and `--port` are the property names the Java service accepted.

use crate::mongo::{MongoConfig, MongoError};

pub const DEFAULT_PORT: u16 = 80;
pub const DEFAULT_MONGO_HOST: &str = "carts-db";
pub const DEFAULT_DATABASE: &str = "data";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub port: u16,
    pub mongo: MongoConfig,
    /// `--name=value` arguments that are not ours. Spring Boot silently
    /// accepted arbitrary properties (e.g. `--spring.zipkin.enabled=false`),
    /// so these are logged and ignored rather than rejected.
    pub ignored_args: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("invalid port {0:?}")]
    InvalidPort(String),
    #[error("invalid argument {0:?}")]
    InvalidArgument(String),
    #[error(transparent)]
    Mongo(#[from] MongoError),
}

impl Config {
    /// Builds the configuration from `args` (without the program name) and
    /// an environment lookup function.
    pub fn from_sources<I, F>(args: I, env: F) -> Result<Config, ConfigError>
    where
        I: IntoIterator<Item = String>,
        F: Fn(&str) -> Option<String>,
    {
        let mut port = env("PORT");
        let mut uri = env("MONGO_URI");
        let mut host = env("MONGO_HOST");
        let database = env("MONGO_DB").unwrap_or_else(|| DEFAULT_DATABASE.to_string());

        let mut ignored_args = Vec::new();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let (name, inline) = match arg.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (arg.clone(), None),
            };
            let target = match name.as_str() {
                "--port" => &mut port,
                "--mongo-uri" => &mut uri,
                "--db" => &mut host,
                n if n.starts_with("--") && inline.is_some() => {
                    ignored_args.push(arg);
                    continue;
                }
                _ => return Err(ConfigError::InvalidArgument(arg)),
            };
            let value = match inline {
                Some(v) => v,
                None => args
                    .next()
                    .ok_or_else(|| ConfigError::InvalidArgument(arg.clone()))?,
            };
            *target = Some(value);
            // A host given on the command line overrides a URI from the env.
            if name == "--db" {
                uri = None;
            }
        }

        let port = match port.filter(|p| !p.is_empty()) {
            Some(p) => p.parse::<u16>().map_err(|_| ConfigError::InvalidPort(p))?,
            None => DEFAULT_PORT,
        };
        let mongo = match uri.filter(|u| !u.is_empty()) {
            Some(u) => MongoConfig::from_uri(&u, &database)?,
            None => MongoConfig::from_host(
                host.as_deref()
                    .filter(|h| !h.is_empty())
                    .unwrap_or(DEFAULT_MONGO_HOST),
                &database,
            )?,
        };
        Ok(Config {
            port,
            mongo,
            ignored_args,
        })
    }

    pub fn from_env() -> Result<Config, ConfigError> {
        Config::from_sources(std::env::args().skip(1), |k| std::env::var(k).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(args: &[&str], env: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let env: HashMap<String, String> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_sources(args.iter().map(|s| s.to_string()), |k| env.get(k).cloned())
    }

    #[test]
    fn defaults() {
        let c = cfg(&[], &[]).unwrap();
        assert_eq!(c.port, 80);
        assert_eq!(c.mongo.address(), "carts-db:27017");
        assert_eq!(c.mongo.database, "data");
    }

    #[test]
    fn env_overrides() {
        let c = cfg(
            &[],
            &[
                ("PORT", "8081"),
                ("MONGO_HOST", "db:1234"),
                ("MONGO_DB", "x"),
            ],
        )
        .unwrap();
        assert_eq!(c.port, 8081);
        assert_eq!(c.mongo.address(), "db:1234");
        assert_eq!(c.mongo.database, "x");

        let c = cfg(
            &[],
            &[
                ("MONGO_URI", "mongodb://m:1/carts"),
                ("MONGO_HOST", "ignored"),
            ],
        )
        .unwrap();
        assert_eq!(c.mongo.address(), "m:1");
        assert_eq!(c.mongo.database, "carts");
    }

    #[test]
    fn flags_override_env() {
        let c = cfg(
            &["--port=90", "--db", "other"],
            &[("PORT", "1"), ("MONGO_URI", "mongodb://m/x")],
        )
        .unwrap();
        assert_eq!(c.port, 90);
        assert_eq!(c.mongo.address(), "other:27017");
        let c = cfg(&["--mongo-uri=mongodb://u:2/d"], &[]).unwrap();
        assert_eq!(c.mongo.address(), "u:2");
    }

    #[test]
    fn spring_properties_are_ignored() {
        let c = cfg(&["--spring.zipkin.enabled=false", "--port=81"], &[]).unwrap();
        assert_eq!(c.port, 81);
        assert_eq!(c.ignored_args, ["--spring.zipkin.enabled=false"]);
    }

    #[test]
    fn errors() {
        assert!(matches!(
            cfg(&[], &[("PORT", "x")]),
            Err(ConfigError::InvalidPort(_))
        ));
        assert!(matches!(
            cfg(&["--nope"], &[]),
            Err(ConfigError::InvalidArgument(_))
        ));
        assert!(matches!(
            cfg(&["positional"], &[]),
            Err(ConfigError::InvalidArgument(_))
        ));
        assert!(matches!(
            cfg(&["--port"], &[]),
            Err(ConfigError::InvalidArgument(_))
        ));
        assert!(cfg(&["--port=99999"], &[]).is_err());
        assert!(cfg(&[], &[("MONGO_URI", "bogus")]).is_err());
    }
}
