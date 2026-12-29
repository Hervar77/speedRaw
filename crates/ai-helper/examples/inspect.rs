//! Prints inputs and outputs of models (for development).

fn main() {
    let environment = ort::init().build().unwrap();
    for file in std::env::args().skip(1) {
        let session = ort::session::Session::builder(&environment).unwrap().commit_from_file(&file).unwrap();
        println!("{file}");
        session.inputs().iter().for_each(|i| println!("  in  {} {:?}", i.name(), i.dtype()));
        session.outputs().iter().for_each(|o| println!("  out {} {:?}", o.name(), o.dtype()));
    }
}
