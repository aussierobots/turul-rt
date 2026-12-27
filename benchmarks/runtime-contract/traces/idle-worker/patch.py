"""`patch.py TURUL_RT`: puts the probe into a copy of the executor."""
import pathlib
import shutil
import sys

root = pathlib.Path(sys.argv[1]) / "crates/turul-rt-executor"
shutil.copy(pathlib.Path(__file__).parent / "probe.rs", root / "src/probe.rs")


def sub(name, old, new, count=1):
    path = root / name
    text = path.read_text()
    assert text.count(old) == count, (name, old, text.count(old))
    path.write_text(text.replace(old, new))


sub("Cargo.toml", "[dependencies]\n", '[dependencies]\nrustix = { version = "1.1", features = ["thread"] }\n')
lib = "src/lib.rs"
sub(lib, "use async_task::{Builder, Runnable, Schedule, ScheduleInfo, Task, WithInfo};",
    "use async_task::{Builder, Schedule, ScheduleInfo, WithInfo};\n\n"
    "pub mod probe;\ntype Task<T> = async_task::Task<T, probe::Stamp>;\ntype Runnable = async_task::Runnable<probe::Stamp>;")
sub(lib, "schedule: impl Schedule + Send + Sync + 'static,", "schedule: impl Schedule<probe::Stamp> + Send + Sync + 'static,")
sub(lib, "Builder::new().propagate_panic(true).spawn(\n        |()| Registered {",
    "Builder::new().propagate_panic(true).metadata(probe::Stamp::default()).spawn(\n        |_| Registered {")
sub(lib, "        match self.locals[owner].push(runnable) {\n",
    "        probe::queued(runnable.metadata(), probe::LOCAL, Some(owner), self.waiting_for(owner));\n"
    "        match self.locals[owner].push(runnable) {\n")
sub(lib, "            None => match self.queue.push(runnable) {\n",
    "            None => match {\n"
    "                probe::queued(runnable.metadata(), probe::SHARED, None, self.queue.len());\n"
    "                self.queue.push(runnable)\n"
    "            } {\n")
sub(lib, "        if yielded && let Some(later) = self.yielded.get(index) {\n",
    "        let ahead = self.waiting_for(index);\n"
    "        if yielded && let Some(later) = self.yielded.get(index) {\n"
    "            probe::queued(runnable.metadata(), probe::YIELDED, Some(index), ahead);\n")
sub(lib, "            Some(slot) => match slot.push(runnable) {\n",
    "            Some(slot) => match {\n"
    "                probe::queued(runnable.metadata(), probe::SLOT, Some(index), ahead);\n"
    "                slot.push(runnable)\n"
    "            } {\n")
sub(lib, "            None => runnable,\n        };\n        self.locals[index]\n",
    "            None => runnable,\n        };\n"
    "        probe::queued(runnable.metadata(), probe::LOCAL, Some(index), ahead);\n"
    "        self.locals[index]\n")
sub(lib, "        let _home = HomeGuard::enter(this.core.id, this.index, &this.home);\n",
    "        let _home = HomeGuard::enter(this.core.id, this.index, &this.home);\n        probe::awake(this.index);\n")
sub(lib, "                        runnable.run();\n                        if counted {",
    "                        probe::runs(this.index, runnable.metadata());\n"
    "                        runnable.run();\n                        if counted {")
idle = "src/idle.rs"
sub(idle, "            let mut sleepers = self.lock();\n            let waker = sleepers.take_worker(worker);\n",
    "            let mut sleepers = self.lock();\n            let waker = sleepers.take_worker(worker);\n"
    "            if waker.is_some() {\n                crate::probe::woken(worker);\n            }\n")
sub(idle, "                    self.set_asleep(*worker, false);\n",
    "                    self.set_asleep(*worker, false);\n                    crate::probe::woken(*worker);\n")
sub(idle, "        self.set_asleep(worker, true);\n", "        self.set_asleep(worker, true);\n        crate::probe::sleeps(worker);\n")
sub(idle, "            sleepers.remove(*slot);\n            self.set_asleep(worker, false);\n",
    "            sleepers.remove(*slot);\n            self.set_asleep(worker, false);\n            crate::probe::awake(worker);\n")
cleanup = root / "src/cleanup.rs"
text = cleanup.read_text()
assert text.count("use async_task::Runnable;") == 1
cleanup.write_text(text.replace("use async_task::Runnable;", "use crate::Runnable;"))
core = pathlib.Path(sys.argv[1]) / "crates/turul-rt-core/src/task.rs"
text = core.read_text()
assert text.count("Own(async_task::FallibleTask<Outcome<T>>),") == 1
core.write_text(text.replace("Own(async_task::FallibleTask<Outcome<T>>),",
                             "Own(async_task::FallibleTask<Outcome<T>, turul_rt_executor::probe::Stamp>),"))
