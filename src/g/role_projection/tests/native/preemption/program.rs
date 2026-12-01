//! The owned protocol shared by the Unix datagram and TCP preemption probes.
use crate::{Endpoint, g};

pub(super) type Loan = g::Msg<1, Endpoint<'static, 10>>;
pub(super) type Read = g::Msg<3, u32>;
pub(super) type Value = g::Msg<4, u32>;

pub(super) type Global = g::Seq<
    g::Send<0, 1, Loan>,
    g::Seq<
        g::Send<10, 1, Read>,
        g::Seq<
            g::Send<1, 10, Value>,
            g::Seq<g::Send<1, 0, Loan>, g::Seq<g::Send<10, 0, Read>, g::Send<0, 10, Value>>>,
        >,
    >,
>;
