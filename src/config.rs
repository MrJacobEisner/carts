//! Runtime configuration. Mirrors the Spring properties of the Java service:
//! `--port=N` / `PORT` (default 80 in the container) and `--db=host` / `DB`
//! (default `carts-db`), database `data` on port 27017.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub port: u16,
    pub db_host: String,
    pub db_port: u16,
    pub db_name: String,
    pub service_name: String,
}

impl Config {
    /// Build the configuration from command line arguments (`--key=value`)
    /// and environment variables. Arguments win over environment variables.
    pub fn from_args_env<I, F>(args: I, env: F) -> Result<Config, String>
    where
        I: IntoIterator<Item = String>,
        F: Fn(&str) -> Option<String>,
    {
        let mut port = env("PORT");
        let mut db = env("DB");
        let mut db_port = env("DB_PORT");
        let mut db_name = env("DB_NAME");
        for arg in args {
            if let Some(v) = arg.strip_prefix("--port=") {
                port = Some(v.to_string());
            } else if let Some(v) = arg.strip_prefix("--db=") {
                db = Some(v.to_string());
            } else if let Some(v) = arg.strip_prefix("--db-port=") {
                db_port = Some(v.to_string());
            } else if let Some(v) = arg.strip_prefix("--db-name=") {
                db_name = Some(v.to_string());
            }
        }
        let port = match port.filter(|p| !p.is_empty()) {
            Some(p) => p.parse::<u16>().map_err(|_| format!("invalid port: {p}"))?,
            None => 80,
        };
        let db_port = match db_port.filter(|p| !p.is_empty()) {
            Some(p) => p
                .parse::<u16>()
                .map_err(|_| format!("invalid db port: {p}"))?,
            None => 27017,
        };
        Ok(Config {
            port,
            db_host: db
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| "carts-db".into()),
            db_port,
            db_name: db_name
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| "data".into()),
            service_name: "carts".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults() {
        let c = Config::from_args_env(args(&[]), |_| None).unwrap();
        assert_eq!(c.port, 80);
        assert_eq!(c.db_host, "carts-db");
        assert_eq!(c.db_port, 27017);
        assert_eq!(c.db_name, "data");
    }

    #[test]
    fn args_override_env() {
        let c = Config::from_args_env(args(&["--port=8081", "--db=mongo"]), |k| match k {
            "PORT" => Some("9000".into()),
            "DB" => Some("other".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(c.port, 8081);
        assert_eq!(c.db_host, "mongo");
    }

    #[test]
    fn env_used() {
        let c = Config::from_args_env(args(&[]), |k| (k == "PORT").then(|| "1234".into())).unwrap();
        assert_eq!(c.port, 1234);
    }

    #[test]
    fn bad_port() {
        assert!(Config::from_args_env(args(&["--port=x"]), |_| None).is_err());
    }
}
