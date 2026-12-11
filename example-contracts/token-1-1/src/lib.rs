//! The component that serves `token` 1.1.0, whose templates `token-1-1-lib` holds, as `token`
//! serves `token-lib`'s 1.0.0. It defines nothing.
#![forbid(unsafe_code)]
#![cfg_attr(not(test), no_std)]

use asset_lib::Asset;
use token_1_1_lib::{Annotate, Token, Transfer};

altcanton_contract::guest! {
    module:    "token",
    version:   "1.1.0",
    templates: [Token],
    choices:   [Transfer, Annotate],
    instances: [Token: Asset],
}
