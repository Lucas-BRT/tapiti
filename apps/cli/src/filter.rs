//! Metric filter expressions for `tapiti-cli batch --filter`.

use tapiti_core::metrics::Metrics;
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum FilterError {
    #[error("invalid filter clause '{0}' (expected metric>=value, e.g. routes>=2,hops>=8)")]
    InvalidClause(String),
    #[error(
        "unknown metric '{0}' (supported: rooms, leaves, junctions, edges, beta, delta, hops, routes, bridges, diameter, valid)"
    )]
    UnknownMetric(String),
    #[error("invalid numeric threshold '{0}'")]
    InvalidNumber(String),
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Ge,
    Le,
    Gt,
    Lt,
    Eq,
}

#[derive(Clone, Debug)]
struct Clause {
    metric: String,
    op: Op,
    value: f64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MetricFilter {
    clauses: Vec<Clause>,
}

impl MetricFilter {
    pub(crate) fn parse(spec: &str) -> Result<Self, FilterError> {
        let mut clauses = Vec::new();
        for raw in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (metric, op, rhs) = split_clause(raw)?;
            if !matches!(
                metric,
                "rooms"
                    | "leaves"
                    | "junctions"
                    | "edges"
                    | "beta"
                    | "delta"
                    | "hops"
                    | "routes"
                    | "bridges"
                    | "diameter"
                    | "valid"
            ) {
                return Err(FilterError::UnknownMetric(metric.to_owned()));
            }
            let value = match rhs {
                "true" => 1.0,
                "false" => 0.0,
                other => other
                    .parse::<f64>()
                    .map_err(|_| FilterError::InvalidNumber(other.to_owned()))?,
            };
            clauses.push(Clause {
                metric: metric.to_owned(),
                op,
                value,
            });
        }
        Ok(Self { clauses })
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "graph counts are small integers exact in f64"
    )]
    pub(crate) fn matches(&self, m: &Metrics, valid: bool) -> bool {
        self.clauses.iter().all(|c| {
            let actual = match c.metric.as_str() {
                "rooms" => (m.rooms + m.leaf_chambers) as f64,
                "leaves" => m.leaf_chambers as f64,
                "junctions" => m.junctions as f64,
                "edges" => m.edges as f64,
                "beta" => f64::from(m.beta),
                "delta" => m.delta,
                "hops" => m.hops_to_exit.unwrap_or(0.0),
                "routes" => m.routes_to_exit.unwrap_or(0) as f64,
                "bridges" => m.bridges as f64,
                "diameter" => m.diameter,
                "valid" => f64::from(u8::from(valid)),
                _ => return false,
            };
            match c.op {
                Op::Ge => actual >= c.value,
                Op::Le => actual <= c.value,
                Op::Gt => actual > c.value,
                Op::Lt => actual < c.value,
                Op::Eq => (actual - c.value).abs() < 1e-9,
            }
        })
    }
}

fn split_clause(raw: &str) -> Result<(&str, Op, &str), FilterError> {
    for (sep, op) in [
        (">=", Op::Ge),
        ("<=", Op::Le),
        ("==", Op::Eq),
        ("=", Op::Eq),
        (">", Op::Gt),
        ("<", Op::Lt),
    ] {
        if let Some((lhs, rhs)) = raw.split_once(sep) {
            let lhs = lhs.trim();
            let rhs = rhs.trim();
            if !lhs.is_empty() && !rhs.is_empty() {
                return Ok((lhs, op, rhs));
            }
        }
    }
    Err(FilterError::InvalidClause(raw.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tapiti_core::metrics::metrics_of;
    use tapiti_core::params::{Size, params_of_size};
    use tapiti_core::stage::stage;

    #[test]
    fn parses_and_evaluates_metric_filters() {
        let s = stage(1, &params_of_size(Size::Medium), 8);
        let m = metrics_of(&s.d);
        let f = MetricFilter::parse("rooms>=5,valid=true").expect("valid filter");
        assert!(f.matches(&m, s.violations.is_empty()));
        let impossible = MetricFilter::parse("rooms>=99999").expect("valid filter");
        assert!(!impossible.matches(&m, true));
        assert!(MetricFilter::parse("bogus>=1").is_err());
    }
}
