// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
unsafe extern "system" {
  fn AttachConsole(process: u32) -> i32;
}

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  // `open-schema mcp`, `open-schema lint`…: the same binary is the command line.
  if open_schema_cli::is_cli(&args) {
    // A release build has no console of its own: write to the terminal that started it.
    #[cfg(windows)]
    unsafe {
      AttachConsole(u32::MAX);
    }
    std::process::exit(open_schema_cli::main_with(args));
  }
  open_schema_lib::run();
}
