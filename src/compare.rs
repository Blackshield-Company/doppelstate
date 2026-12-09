use serde::{Deserialize, Serialize};

use crate::diff::{StateDifference, compare_states};
use crate::replay::{ReplayError, ResponseDifference, replay};
use crate::spec::{SimulatorSpec, State};
use crate::trace::Trace;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComparisonReport {
    pub matches: bool,
    pub response_differences: Vec<ResponseDifference>,
    pub state_differences: Vec<StateDifference>,
    pub expected_final_state: State,
    pub actual_final_state: State,
}

/// Replays from a fresh initial state and compares both expected responses and
/// expected final resource state with the actual result.
pub fn compare(spec: &SimulatorSpec, trace: &Trace) -> Result<ComparisonReport, ReplayError> {
    let replay = replay(spec, trace)?;
    let state_differences = compare_states(&trace.expected_final_state, &replay.final_state);
    let matches = replay.response_differences.is_empty() && state_differences.is_empty();
    Ok(ComparisonReport {
        matches,
        response_differences: replay.response_differences,
        state_differences,
        expected_final_state: trace.expected_final_state.clone(),
        actual_final_state: replay.final_state,
    })
}
