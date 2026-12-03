// Rebuild when a migration is added or changed, since migrations are embedded.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
