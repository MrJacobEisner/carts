//! Runtime configuration, accepting the same knobs as the Spring Boot service:
//! `--port=80`, `--db=carts-db` (or env `PORT`/`port`, `DB`/`db`) and
//! `--spring.data.mongodb.uri=mongodb://host:27017/data` (or env `MONGO_URI`).

pub const DEFAULT_PORT: u16 = 8081;
pub const DEFAULT_DB_HOST: &str = "carts-db";
pub const DEFAULT_DATABASE: &str = "data";
pub const DEFAULT_MONGO_PORT: u16 = 27017;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub port: u16,
    /// `host:port` of MongoDB.
    pub mongo_address: String,
    pub database: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            mongo_address: with_default_port(DEFAULT_DB_HOST),
            database: DEFAULT_DATABASE.into(),
        }
    }
}

fn with_default_port(host: &str) -> String {
    let host = host.trim();
    if host.starts_with('[') {
        if host.contains("]:") {
            host.to_string()
        } else {
            format!("{host}:{DEFAULT_MONGO_PORT}")
        }
    } else if host.contains(':') {
        host.to_string()
    } else {
        format!("{host}:{DEFAULT_MONGO_PORT}")
    }
}

/// Parses `mongodb://host[:port][,host2...]/[db][?options]` into (address, database).
/// Error messages never echo the URI, which may contain credentials.
pub fn parse_mongo_uri(uri: &str) -> Result<(String, Option<String>), String> {
    let rest = uri
        .strip_prefix("mongodb://")
        .ok_or("unsupported mongo uri: expected a mongodb:// URI")?;
    let (hosts, path) = rest.split_once('/').unwrap_or((rest, ""));
    if hosts.contains('@') {
        // The Sock Shop carts-db runs without access control and the bundled client does not
        // implement SCRAM; refuse to start rather than silently dropping the credentials.
        return Err(
            "mongo uri contains credentials, but MongoDB authentication is not supported".into(),
        );
    }
    let first = hosts.split(',').next().unwrap_or("").trim();
    if first.is_empty() {
        return Err("mongo uri has no host".into());
    }
    let db = path.split('?').next().unwrap_or("").trim();
    Ok((
        with_default_port(first),
        (!db.is_empty()).then(|| db.to_string()),
    ))
}

impl Config {
    pub fn load<I, F>(args: I, env: F) -> Result<Self, String>
    where
        I: IntoIterator<Item = String>,
        F: Fn(&str) -> Option<String>,
    {
        let mut cfg = Config::default();
        let env_any = |names: &[&str]| names.iter().find_map(|n| env(n).filter(|v| !v.is_empty()));

        let mut port = env_any(&["port", "PORT", "SERVER_PORT"]);
        let mut db = env_any(&["db", "DB"]);
        let mut uri = env_any(&["MONGO_URI", "SPRING_DATA_MONGODB_URI"]);

        for arg in args {
            let Some(arg) = arg.strip_prefix("--") else {
                continue;
            };
            let Some((key, value)) = arg.split_once('=') else {
                continue;
            };
            match key {
                "port" | "server.port" => port = Some(value.to_string()),
                "db" => db = Some(value.to_string()),
                "spring.data.mongodb.uri" => uri = Some(value.to_string()),
                _ => {}
            }
        }

        if let Some(port) = port {
            cfg.port = port
                .trim()
                .parse()
                .map_err(|_| format!("invalid port '{port}'"))?;
        }
        if let Some(uri) = uri {
            let (address, database) = parse_mongo_uri(&uri)?;
            cfg.mongo_address = address;
            if let Some(database) = database {
                cfg.database = database;
            }
        } else if let Some(db) = db {
            cfg.mongo_address = with_default_port(&db);
        }
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn load(args: &[&str], env: &[(&str, &str)]) -> Result<Config, String> {
        let env: HashMap<String, String> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::load(args.iter().map(|s| s.to_string()), |k| env.get(k).cloned())
    }

    #[test]
    fn defaults() {
        let cfg = load(&[], &[]).unwrap();
        assert_eq!(cfg.port, 8081);
        assert_eq!(cfg.mongo_address, "carts-db:27017");
        assert_eq!(cfg.database, "data");
    }

    #[test]
    fn args_override_env() {
        let cfg = load(
            &["--port=80", "--db=mongo:27018"],
            &[("PORT", "9000"), ("db", "x")],
        )
        .unwrap();
        assert_eq!(cfg.port, 80);
        assert_eq!(cfg.mongo_address, "mongo:27018");
        let cfg = load(&[], &[("port", "9000"), ("DB", "other")]).unwrap();
        assert_eq!(
            (cfg.port, cfg.mongo_address.as_str()),
            (9000, "other:27017")
        );
    }

    #[test]
    fn mongo_uri() {
        let cfg = load(
            &["--spring.data.mongodb.uri=mongodb://u:p@h1:1234,h2/carts?w=1"],
            &[],
        )
        .unwrap();
        assert_eq!(cfg.mongo_address, "h1:1234");
        assert_eq!(cfg.database, "carts");
        assert_eq!(
            parse_mongo_uri("mongodb://h").unwrap(),
            ("h:27017".into(), None)
        );
        assert!(parse_mongo_uri("http://h").is_err());
        let err = parse_mongo_uri("mongodb://admin:s3cret@h/data").unwrap_err();
        assert!(err.contains("authentication is not supported"), "{err}");
        assert!(!err.contains("s3cret"), "{err}");
        assert!(load(&["--port=abc"], &[]).is_err());
    }
}
