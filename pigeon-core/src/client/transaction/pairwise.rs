/// Our own outbound session plus the peer's crossing initiation.
const MAX_PAIRWISE_SESSIONS_PER_PEER: usize = 2;

mod inbound;
mod outbound;

pub(super) use inbound::is_addressed_group_control;
