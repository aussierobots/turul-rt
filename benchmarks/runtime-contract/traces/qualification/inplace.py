"""`inplace.py TURUL_HTTP`: has the RPC server in a scratch copy compute a handler that never yields inside
`block_in_place` when `TURUL_RPC_BLOCK_IN_PLACE` is set and it runs on Tokio."""
import pathlib
import sys

root = pathlib.Path(sys.argv[1]) / "benchmarks/rpc"


def sub(name, old, new):
    path = root / name
    text = path.read_text()
    assert text.count(old) == 1, (name, old)
    path.write_text(text.replace(old, new))


sub("Cargo.toml", "[dependencies]\n", '[dependencies]\ntokio = { version = "1", features = ["rt-multi-thread"] }\n')
sub("src/lib.rs", '                let work = compute_in_slices(number("rounds"), number("slice"));\n',
    """                let (rounds, slice) = (number("rounds"), number("slice"));
                if slice == 0
                    && self.compute.is_none()
                    && std::env::var_os("TURUL_RPC_BLOCK_IN_PLACE").is_some()
                    && tokio::runtime::Handle::try_current().is_ok()
                {
                    return Ok(json!(tokio::task::block_in_place(|| compute(rounds))));
                }
                let work = compute_in_slices(rounds, slice);
""")
