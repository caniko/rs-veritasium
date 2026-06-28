//! Compile-time canaries for the vendored Bevy `MediatedAccess` gate.
//!
//! If Bevy's diagnostics or the `#[derive(Replicated)]` expansion changes,
//! regenerate the stderr baselines with:
//!
//! `TRYBUILD=overwrite cargo test -p veritasium_replicated mediated_access_gate`

#[test]
fn mediated_access_gate_rejects_bad_patterns() {
    let t = trybuild::TestCases::new();
    t.compile_fail("compile_fail/*.rs");
    t.pass("compile_pass/*.rs");
}
