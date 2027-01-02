//! Draw the pretend drives: `cargo run --release -p lumen-core --example sample -- <folder>`
fn main() {
    let dir = std::env::args().nth(1).expect("a folder to draw into");
    let t = std::time::Instant::now();
    for (path, name) in lumen_core::sample::build(std::path::Path::new(&dir)).expect("sample drives") {
        println!("{name}: {}", path.display());
    }
    println!("{:?}", t.elapsed());
}
