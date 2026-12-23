"""What a native candidate runs with when candidates are compared, so that the comparison is of schedulers: the shared
reactor, turns of 200 tasks and a yield kept on its worker's queue, as the reference runs. What the caller's environment
sets is kept."""


def environment(candidate, base):
    """`base` with `candidate` chosen, or unchanged where there is none."""
    env = dict(base)
    if candidate:
        env["TURUL_RT_NATIVE_CANDIDATE"] = candidate
        env.setdefault("TURUL_RT_NATIVE_DRIVER", "reactor")
        if candidate != "reference":
            env.setdefault("TURUL_RT_NATIVE_TURN", "tasks:200")
            env.setdefault("TURUL_RT_NATIVE_YIELDED", "own")
    return env
