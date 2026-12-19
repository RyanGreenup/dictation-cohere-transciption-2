use std::path::Path;

#[test]
fn layers_point_down() {
    workspace_checks::assert_layers_point_down(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
