fn main() {
    // Links the TDLib that tools/build-tdlib.sh built into app/tdlib (see .cargo/config.toml).
    tdlib_rs::build::build(None);
}
