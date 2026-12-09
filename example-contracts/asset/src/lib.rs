//! The `asset` interface module's component (#264). It declares the `Asset` interface and its
//! choices, and no template, which an interface module never has (the interfaces design, I1).
#![forbid(unsafe_code)]

#![cfg_attr(not(test), no_std)]

use asset_lib::{Asset, Describe, Give};

altcanton_contract::guest! {
    module:     "asset",
    version:    "1.0.0",
    interfaces: [Asset],
    choices:    [Give, Describe],
}
