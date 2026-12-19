use crate::session::Session;
use crate::take::TakeRef;
use atomic_float::AtomicF32;
use nice_plug::prelude::*;
use std::sync::{Arc, RwLock};

const DEFAULT_UI_SCALE: f32 = 1.0;

/// No automatable parameters: the take and the edits are saved state.
#[derive(Params)]
pub struct PitchParams {
    /// The captured take's sidecar file and timeline position.
    #[persist = "take"]
    pub take: Arc<RwLock<Option<TakeRef>>>,
    /// Key, voices and every note's edits.
    #[persist = "session"]
    pub session: Arc<RwLock<Session>>,
    /// UI zoom, saved with the project because host scaling is unreliable on Linux.
    #[persist = "ui-scale"]
    pub ui_scale: Arc<AtomicF32>,
}

impl Default for PitchParams {
    fn default() -> Self {
        Self { take: Arc::default(), session: Arc::default(), ui_scale: Arc::new(AtomicF32::new(DEFAULT_UI_SCALE)) }
    }
}
