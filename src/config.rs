use clap::Parser;

/// Carts service configuration.
///
/// Accepts Spring-style CLI flags (`--port=80`, `--db=carts-db`) and env vars
/// so existing Docker Compose / JAVA_OPTS launchers keep working. Unused
/// `JAVA_OPTS` and zipkin-related vars are ignored.
#[derive(Debug, Clone, Parser)]
#[command(name = "carts", about = "Sock Shop carts service")]
pub struct Config {
    /// HTTP listen port (default 8081 locally; Docker entrypoint uses --port=80)
    #[arg(long, env = "port", default_value = "8081")]
    pub port: u16,

    /// MongoDB hostname (default carts-db, matching Compose service name)
    #[arg(long, env = "db", default_value = "carts-db")]
    pub db: String,

    /// Optional full MongoDB URI. When unset, built as mongodb://{db}:27017/data
    #[arg(long, env = "MONGODB_URI")]
    pub mongodb_uri: Option<String>,
}

impl Config {
    pub fn from_args_and_env() -> Self {
        // Tolerate leftover Spring Boot / Java flags that Compose may still pass.
        let filtered: Vec<String> = std::env::args()
            .filter(|a| {
                !a.starts_with("--spring.")
                    && !a.starts_with("--zipkin")
                    && !a.starts_with("--endpoints.")
                    && a != "JAVA_OPTS"
            })
            .collect();
        Config::parse_from(filtered)
    }

    pub fn mongo_uri(&self) -> String {
        self.mongodb_uri
            .clone()
            .unwrap_or_else(|| format!("mongodb://{}:27017/data", self.db))
    }

    pub fn bind_addr(&self) -> String {
        format!("0.0.0.0:{}", self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_mongo_uri_uses_db_host() {
        let cfg = Config {
            port: 8081,
            db: "carts-db".into(),
            mongodb_uri: None,
        };
        assert_eq!(cfg.mongo_uri(), "mongodb://carts-db:27017/data");
    }

    #[test]
    fn explicit_uri_wins() {
        let cfg = Config {
            port: 80,
            db: "ignored".into(),
            mongodb_uri: Some("mongodb://localhost:27017/data".into()),
        };
        assert_eq!(cfg.mongo_uri(), "mongodb://localhost:27017/data");
    }
}
