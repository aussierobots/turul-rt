"""`admit.py TURUL_HTTP`: has the RPC server in a scratch copy reserve a place for each `work` call when
`TURUL_RPC_ADMIT` is set, and answer 503 when the runtime has none (`TURUL_MAX_RESERVED_TASKS`)."""
import pathlib
import sys

path = pathlib.Path(sys.argv[1]) / "benchmarks/rpc/src/lib.rs"
text = path.read_text()
old = """    match path.as_str() {
        // As a framework would:"""
new = """    static ADMIT: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("TURUL_RPC_ADMIT").is_some());
    let _place = if *ADMIT && path == "/rpc" && body.contains(r#""method":"work""#) {
        let Ok(place) = RuntimeHandle::current().try_reserve() else {
            return refused(StatusCode::SERVICE_UNAVAILABLE);
        };
        Some(place)
    } else {
        None
    };
    match path.as_str() {
        // As a framework would:"""
assert text.count(old) == 1
path.write_text(text.replace(old, new))
