//! Logging and Prometheus metrics.

use std::sync::OnceLock;

use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use tracing_subscriber::EnvFilter;

use crate::{App, VERSION, config::Config};

pub fn init_logging(config: &Config) {
    let filter = EnvFilter::try_new(&config.log_level).unwrap_or_else(|_| "info".into());
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    if config.log_json {
        builder.json().init();
    } else {
        builder.init();
    }
}

/// The process-wide recorder.
pub fn recorder() -> &'static PrometheusHandle {
    static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
    HANDLE.get_or_init(|| {
        let handle = PrometheusBuilder::new()
            .set_buckets(&[
                0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
            ])
            .expect("histogram buckets are not empty")
            .install_recorder()
            .expect("the metrics recorder is installed once");
        metrics::gauge!("igg_build_info", "version" => VERSION).set(1.0);
        handle
    })
}

pub fn render(app: &App) -> String {
    let handle = recorder();
    metrics::gauge!("igg_db_connections", "state" => "open").set(app.db.size());
    metrics::gauge!("igg_db_connections", "state" => "idle").set(app.db.num_idle() as f64);
    metrics::gauge!("igg_configured")
        .set(f64::from(u8::from(app.tunables.snapshot().is_configured())));
    handle.run_upkeep();
    handle.render()
}
