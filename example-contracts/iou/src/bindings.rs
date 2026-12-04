// The guest's WIT bindings. `wit-bindgen` generates them at compile time from the host's world,
// so no generated file is committed. `guest!` names them at `crate::bindings`.
wit_bindgen::generate!({
    path: "../../crates/altcanton-execution/wit",
    world: "contract",
    default_bindings_module: "crate::bindings",
    pub_export_macro: true,
});
