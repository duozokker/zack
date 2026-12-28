pub mod dto;
pub mod fixtures;
pub mod fsm;
pub mod history;
pub mod loopback;
pub mod place;
pub mod registry;
pub mod types;
pub use dto::*;
pub use fixtures::*;
pub use registry::{Input, OPERATIONS, Operation, list_ops, op_spec, operation};
pub use types::*;

/// What happens to the values of released keys, the same words on every card. The sentence starts
/// with who it is.
pub const fn receives(keys: usize) -> &'static str {
    if keys == 1 {
        "receives this value"
    } else {
        "receives these values"
    }
}
