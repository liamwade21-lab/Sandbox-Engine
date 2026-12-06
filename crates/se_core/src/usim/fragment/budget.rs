//! frag §5.11: the body budget (`Budget.cs`, `UpdateBudgetSystem.cs`): the FPS-scaled cap on non-attracting bodies,
//! its smoothed fill level and the per-context counts that impact fragmentation's mean volume and particle decay read.

use super::Budget;
use crate::usim::body::{BudgetContext, Tags};
use crate::usim::world::UsWorld;

/// `Mathf.Clamp(float, min, max)`: NaN passes through.
fn clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// `MathS.Lerp(float from, float to, float value)` (`MathS.cs:125`): clamped, `to·t + from·(1 − t)`.
fn lerp_clamped_f32(from: f32, to: f32, value: f32) -> f32 {
    if value < 0.0 {
        return from;
    }
    if value > 1.0 {
        return to;
    }
    to * value + from * (1.0 - value)
}

impl Budget {
    /// frag §5.11: `Budget.GetPercent(ctx)` = `fraction / fractionSum` (0 when the sum is not above 0).
    pub fn percent(&self, ctx: BudgetContext) -> f32 {
        let fraction = self.fractions[ctx as usize];
        if self.fraction_sum > 0.0 {
            return fraction / self.fraction_sum;
        }
        0.0
    }

    /// frag §5.7, §5.11: `Budget.GetMax(ctx)`: between `MaxNonAttracting` (empty) and the context's share (full).
    pub fn max(&self, ctx: BudgetContext) -> f32 {
        let share = self.percent(ctx) * self.max_non_attracting as f32;
        if share < 1.0 {
            return 0.0;
        }
        let s = self.smooth_budget_non_attracting;
        lerp_clamped_f32(self.max_non_attracting as f32, share, clamp_f32(s, 0.0, 1.0))
    }

    /// frag §5.7, §5.11: `Budget.GetBudget(ctx)`: how full the context is, eased by the smoothed overall fill.
    pub fn budget(&self, ctx: BudgetContext) -> f32 {
        let max = self.max(ctx);
        if max < 1.0 {
            return 0.0;
        }
        let s = self.smooth_budget_non_attracting;
        let to = self.counts[ctx as usize] as f32 / max;
        lerp_clamped_f32(s, to, clamp_f32(s, 0.0, 1.0))
    }

    /// `Budget.BudgetNonAttracting` (`Budget.cs:83`), f32: the non-attracting bodies over `MaxNonAttracting` as the
    /// last `UpdateBudgetSystem` counted them (expl §5.7 reads it).
    pub fn budget_non_attracting(&self) -> f32 {
        self.non_attracting as f32 / self.max_non_attracting as f32
    }
}

/// frag §5.11: `UpdateBudgetSystem` (game ECS update, after `Simulation.Update`): `Budget.Update(FPSCounter.FPS)`.
///
/// The counts are taken here from the bodies as they stand: US's `Budget.Add` runs when a managed body initialises
/// (`TryInitBodies`, earlier in `Simulation.Update`) and `Subtract` when `DestroyEntitySystem` destroys it, so at this
/// point the live managed bodies are exactly what US has counted. `Simulation.NonAttracting` (`UpdateStatistics`, in
/// `Simulation.Update` too) is every entity with `NBodyMember` and `Attracted` and no `Attractor`.
pub(crate) fn update_budget_system(w: &mut UsWorld) {
    let mut counts = [0i32; 6];
    let mut non_attracting = 0;
    for (_, b) in w.bodies.iter().filter(|(_, b)| !b.is_pending()) {
        if let Some(m) = &b.managed {
            counts[m.budget_type as usize] += 1;
        }
        if b.n_body_member.is_some() && b.tags.contains(Tags::ATTRACTED) && b.attractor.is_none() {
            non_attracting += 1;
        }
    }
    // `FPSCounter.FPS` is `1 / average(finite smoothDeltaTime)`, starting at 60: never NaN, 0 or negative in US. Such a
    // value from the caller keeps the last good one, so one bad frame cannot leave the budget at 0 (and with no
    // non-attracting body its smoothed fill NaN for good, below).
    if w.frame.fps.is_finite() && w.frame.fps > 0.0 {
        w.budget.fps = w.frame.fps;
    }
    let fps = w.budget.fps;
    let s = &w.settings;
    // `Budget.Update` (`Budget.cs:87-102`): the `Reduction` setter rescales both maxima.
    let reduction = if s.budget_enable_reduction && s.enable_budget_reduction {
        if s.budget_target_fps < 1.0 {
            1.0
        } else {
            clamp_f32(fps / s.budget_target_fps, 0.0, 1.0) as f64
        }
    } else {
        1.0
    };
    let (max_attracting, max_non_attracting) = (s.max_attracting, s.max_non_attracting);
    let b = &mut w.budget;
    b.reduction = reduction;
    b.max_attracting = max_attracting as f64 * reduction;
    b.max_non_attracting = max_non_attracting as f64 * reduction;
    b.counts = counts;
    b.non_attracting = non_attracting;
    // quirk kept (port guide §6.1): with `MaxNonAttracting` 0 this is inf, or NaN with no non-attracting body, and
    // the smoothed value keeps it for good. While the maximum stays 0, `GetMax` returns 0 before reading it; a budget
    // raised again later reads the NaN, as US's would.
    let fill = b.budget_non_attracting();
    b.smooth_budget_non_attracting = if b.smooth_budget_non_attracting != 0.0 {
        lerp_clamped_f32(b.smooth_budget_non_attracting, fill, b.budget_smoothing_param)
    } else {
        fill
    };
}
