use crate::cancel::Cancel;
use crate::generate::{Floor, GenerationEvent, generate_cancellable, generate_with_progress};
use crate::params::Params;
use crate::validate::validate;

#[derive(Debug)]
pub struct Stage {
    pub d: Floor,
    pub violations: Vec<String>,
    pub draws: u32,
}

/// Generates and validates a stage for `seed` and Λ, retrying up to `attempts` times on validator violations.
///
/// The generator keeps every constraint it can by construction; the few it cannot promise on every draw
/// (such as exit distance on a small floor, V5) are checked by the validator and retried from derived seeds.
///
/// # Panics
///
/// Never panics: `stage_inner` always produces at least one stage when no cancellation token is supplied.
#[must_use]
#[expect(clippy::expect_used, reason = "uncancellable stage always yields Some")]
pub fn stage(seed: u32, p: &Params, attempts: u32) -> Stage {
    stage_inner(seed, p, attempts, None, None).expect("only a cancelled stage gives up")
}

/// Generate and validate a stage while forwarding geometry events from each draw.
///
/// # Panics
///
/// Never panics: `stage_inner` always produces at least one stage when no cancellation token is supplied.
#[expect(clippy::expect_used, reason = "uncancellable stage always yields Some")]
pub fn stage_with_progress(
    seed: u32,
    p: &Params,
    attempts: u32,
    progress: &mut dyn FnMut(GenerationEvent),
) -> Stage {
    stage_inner(seed, p, attempts, Some(progress), None).expect("only a cancelled stage gives up")
}

/// Like `stage_with_progress`, but `None` when `cancel` was called before a stage was done (a very large floor, or too many draws). A
/// stage that is not cancelled is the same as the one `stage` gives.
pub fn stage_cancellable(
    seed: u32,
    p: &Params,
    attempts: u32,
    cancel: &Cancel,
    progress: &mut dyn FnMut(GenerationEvent),
) -> Option<Stage> {
    stage_inner(seed, p, attempts, Some(progress), Some(cancel))
}

fn stage_inner(
    seed: u32,
    p: &Params,
    attempts: u32,
    mut progress: Option<&mut dyn FnMut(GenerationEvent)>,
    cancel: Option<&Cancel>,
) -> Option<Stage> {
    let mut last: Option<Stage> = None;
    for i in 0..attempts.max(1) {
        let draw_seed = seed.wrapping_add(i.wrapping_mul(7919));
        let d = if let Some(callback) = progress.as_mut() {
            (**callback)(GenerationEvent::AttemptStarted {
                draw: i + 1,
                seed: draw_seed,
            });
            match cancel {
                Some(cancel) => generate_cancellable(draw_seed, p, cancel, &mut **callback)?,
                None => generate_with_progress(draw_seed, p, &mut **callback),
            }
        } else {
            crate::generate::generate(draw_seed, p)
        };
        let violations = validate(&d);
        let done = violations.is_empty();
        last = Some(Stage {
            d,
            violations,
            draws: i + 1,
        });
        if done {
            break;
        }
    }
    last
}
