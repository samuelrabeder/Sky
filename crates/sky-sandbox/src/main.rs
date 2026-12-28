//! Stand-in for the app binary in the tests, see [`sky_sandbox::run_helper`].

fn main() {
    let mut args = std::env::args_os().skip(1);
    let error = if args.next().is_some_and(|a| a == sky_sandbox::HELPER_ARG) {
        sky_sandbox::run_helper(args).to_string()
    } else {
        "this program is started by Sky only".to_owned()
    };
    eprintln!("sandbox: {error}");
    std::process::exit(sky_sandbox::HELPER_FAILED);
}
