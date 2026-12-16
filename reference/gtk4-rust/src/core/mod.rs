//! Pure, I/O-free domain logic: models, events, effects and the reducer that
//! turns events into new state plus the side effects the shell must perform.

pub mod backoff;
pub mod event;
pub mod model;
pub mod number;
pub mod reducer;
pub mod state;
pub mod time;
