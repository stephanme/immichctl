// Runs the unit tests of the OpenAPI downgrade module shared with build.rs.
// `cargo test` does not execute unit tests inside build scripts, so the
// module is compiled into this integration test target instead.
#[path = "../build/openapi_downgrade.rs"]
mod openapi_downgrade;
