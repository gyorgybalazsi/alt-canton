//! The `iface_probe` interface module's component (#264). See `iface-probe-lib`.
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]

use iface_probe_lib::{Badge, Forge, Grab, Leak, Narrow, Number, Probe, Shrug, Sneak, Tick, Widen};

altcanton_contract::guest! {
    module:     "iface_probe",
    version:    "1.0.0",
    interfaces: [Probe, Badge],
    choices:    [Sneak, Leak, Forge, Tick, Shrug, Grab, Number, Narrow, Widen],
}
