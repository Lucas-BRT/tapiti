//! Parallel execution helper backed by rayon when the `parallel` feature is enabled.
//!
//! Without `parallel`, helpers run as plain loops so single-threaded WebAssembly builds need no
//! threads, workers, or special headers. Both modes return results in identical item order.

#[cfg(feature = "parallel")]
pub fn pmap<T: Sync, R: Send>(xs: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    use rayon::prelude::*;
    if xs.len() < 2 {
        return xs.iter().map(f).collect();
    }
    xs.par_iter().map(f).collect()
}

#[cfg(not(feature = "parallel"))]
pub fn pmap<T: Sync, R: Send>(xs: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    xs.iter().map(f).collect()
}

/// `pmap` for cheap items: a split is only worth it from `min` of them.
pub fn pmap_min<T: Sync, R: Send>(
    xs: &[T],
    min: usize,
    f: impl Fn(&T) -> R + Sync + Send,
) -> Vec<R> {
    if xs.len() < min {
        return xs.iter().map(f).collect();
    }
    pmap(xs, f)
}

/// `pmap_min` that flattens what each item returns, in item order.
pub fn pflat_min<T: Sync, R: Send>(
    xs: &[T],
    min: usize,
    f: impl Fn(&T) -> Vec<R> + Sync + Send,
) -> Vec<R> {
    pmap_min(xs, min, f).into_iter().flatten().collect()
}

/// Threads the pool runs (1 when the build has none).
#[cfg_attr(
    not(feature = "parallel"),
    expect(
        clippy::missing_const_for_fn,
        reason = "parallel feature queries rayon::current_num_threads at runtime"
    )
)]
#[must_use]
pub fn threads() -> usize {
    #[cfg(feature = "parallel")]
    {
        rayon::current_num_threads()
    }
    #[cfg(not(feature = "parallel"))]
    {
        1
    }
}
