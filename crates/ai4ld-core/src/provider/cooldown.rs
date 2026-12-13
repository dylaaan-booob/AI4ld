use super::{Failure, Reply};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tokio::time::Instant;

pub(super) struct Cooldowns {
    path: PathBuf,
    until: HashMap<String, SystemTime>,
    origin: (Instant, SystemTime),
}

impl Cooldowns {
    pub fn load(app: &Path) -> Result<Self, Failure> {
        let path = app.join("provider-cooldowns.json");
        let until = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| Failure::LocalResource)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => HashMap::new(),
            Err(_) => return Err(Failure::LocalResource),
        };
        Ok(Self {
            path,
            until,
            origin: (Instant::now(), SystemTime::now()),
        })
    }

    fn now(&self) -> SystemTime {
        self.origin.1 + self.origin.0.elapsed()
    }

    pub fn remaining(&self, name: &str) -> Option<Duration> {
        self.until
            .get(name)?
            .duration_since(self.now())
            .ok()
            .filter(|d| !d.is_zero())
    }

    pub fn observe(&mut self, name: &str, reply: &Reply, daily: bool) -> Result<(), Failure> {
        let raw = reply
            .headers
            .get("retry-after")
            .or_else(|| {
                daily
                    .then(|| reply.headers.get("x-ratelimit-reset"))
                    .flatten()
            })
            .and_then(|value| value.to_str().ok());
        let now = self.now();
        let mut until = raw.and_then(|raw| {
            raw.parse::<u64>()
                .ok()
                .and_then(|seconds| now.checked_add(Duration::from_secs(seconds)))
                .or_else(|| httpdate::parse_http_date(raw).ok())
        });
        // https://hhs.github.io/meshrdf/acceptable-use-policy
        // Allow at least the SPARQL recovery period on the shared MeSH host.
        if name == "mesh" && reply.response.status == 429 {
            until = until.max(now.checked_add(Duration::from_secs(30)));
        }
        let Some(until) = until.filter(|t| *t > now) else {
            return Ok(());
        };
        self.until.retain(|_, t| *t > now);
        if self
            .until
            .get(name)
            .is_some_and(|current| *current >= until)
        {
            return Ok(());
        }
        self.until.insert(name.to_owned(), until);
        // The on-demand runtime is the only writer. Never hold a Library transaction.
        fs::create_dir_all(self.path.parent().unwrap()).map_err(|_| Failure::LocalResource)?;
        crate::storage::publish(
            &self.path,
            &serde_json::to_vec(&self.until).map_err(|_| Failure::LocalResource)?,
        )
        .map_err(|_| Failure::LocalResource)
    }
}
