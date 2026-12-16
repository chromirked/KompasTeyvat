"""SMT checks for the mathematical contracts documented in docs/VERIFICATION.md."""
from pathlib import Path
import re
import sys

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root / "rust/target/proof-tools"))
from z3 import And, Bools, If, Implies, Ints, Not, Or, RealVal, Reals, Solver, sat, unsat


def prove(label, assumptions, invariant):
    solver = Solver()
    solver.add(*assumptions, Not(invariant))
    status = solver.check()
    if status != unsat:
        raise AssertionError((label, status, solver.model() if status == sat else "unknown"))
    print("proved", label)


def witness(label, *conditions):
    solver = Solver()
    solver.add(*conditions)
    if solver.check() != sat:
        raise AssertionError(label)
    print("counterexample", label, solver.model())


tracking = (root / "rust/crates/kt-app/src/tracking.rs").read_text(encoding="utf-8")
hud = (root / "rust/crates/kt-hud/src/mmap_overlay.rs").read_text(encoding="utf-8")


def value(src, pattern):
    return re.search(pattern, src).group(1)


cap = RealVal(value(tracking, r"let max_lead_px = ([0-9.]+);"))
gain = RealVal(value(tracking, r"let lead_scale = ([0-9.]+)_f64"))
x, scale, offset, delta = Reals("x scale offset delta")
raw = delta * gain
lead = If(raw > cap, cap, If(raw < -cap, -cap, raw))
prove("pan per axis", [], And(lead <= 26, lead >= -26, delta * lead >= 0))
prove("projection round trip", [scale >= RealVal("1e-12")],
      ((x - offset) / scale) * scale + offset == x)
alpha, target, factor = Reals("alpha target factor")
weights = re.findall(r"sess\.drag_opacity \+= .*? \* ([0-9.]+);", tracking)
if len(weights) != 2:
    raise AssertionError("check the smoothing model against tracking.rs")
next_alpha = alpha + (target - alpha) * factor
prove("drag fade stays in range", [alpha >= 0, alpha <= 1, target >= 0, target <= 1,
      Or(*[factor == RealVal(v) for v in weights])],
      And(next_alpha >= 0, next_alpha <= 1))

age, later = Ints("age later")
grace = int(value(tracking, r"MINIMAP_HIDE_GRACE: Duration = Duration::from_millis\((\d+)\)"))
lease = int(value(hud, r"LEASE_MS: u64 = (\d+)"))
unload = 1000 * int(value(tracking, r"GAME_EXIT_UNLOAD_GRACE: Duration = Duration::from_secs\((\d+)\)"))
prove("map lease cannot expire inside fresh minimap grace", [age >= 0, age < grace], age <= lease)
prove("uninterrupted absence cannot revive an unloaded session", [later >= age, age >= unload],
      And(later >= unload, later > lease, later >= grace))

ui = (root / "rust/crates/kt-app/src/ui.rs").read_text(encoding="utf-8")
tile_width = int(value(ui, r"let cols = \(\(width / (\d+)\.0\)"))
width, gap, cols = Ints("width gap cols")
prove("category grid fits", [width >= 160, gap >= 0, gap <= 12,
      cols == If(width < tile_width, 1, width / tile_width)],
      And(cols >= 1, width - (cols - 1) * gap - 18 >= cols * 142))

n, idx, step, tip = Ints("n idx step tip")
prove("route index after +/- one step", [n > 0, idx >= 0, idx < n, Or(step == 1, step == -1)],
      And((idx + step) % n >= 0, (idx + step) % n < n))
prove("guide tip lookup when nonempty", [n > 0, tip >= 0], And(tip % n >= 0, tip % n < n))
witness("old max(len,1) did not make the tip addressable", n == 0, tip == 0,
        tip % If(n > 0, n, 1) >= n)

current, event, start, switch, finish = Ints("current event start switch finish")
at_timeout = If(finish >= switch, 2, 1)
unscoped_close = If(finish >= start + 12000, 0, at_timeout)
witness("old unscoped silent close can hit a newer session",
        start == 0, start < switch, switch < finish, finish == start + 12000,
        event == 1, current == at_timeout, current != event, unscoped_close == 0)
accept = And(current != 0, current == event)
prove("stale child output rejected", [current != event], Not(accept))
a, b, local, login, route, done = Ints("a b local login route done")
visible = If(route == 1, done == 0, And(local == 0, Or(login == 0, a == 0)))
prove("local filter independent of account membership", [login == 0],
      visible == If(route == 1, done == 0, local == 0))
prove("completed route stop excluded", [route == 1, done == 1], Not(visible))
old_a, old_b, new_a, new_b = Bools("old_a old_b new_a new_b")
witness("equal mark counts do not identify a set",
        If(old_a, 1, 0) + If(old_b, 1, 0) == If(new_a, 1, 0) + If(new_b, 1, 0),
        Or(old_a != new_a, old_b != new_b))

reset, entry, query = Ints("reset entry query")
prev, present = Bools("prev present")
after_reset = And(query != reset, present)
old_undo = If(query == entry, prev, after_reset)
new_undo = If(And(entry != reset, query == entry), prev, after_reset)
witness("undo after reset can revive a mark", query == reset, old_undo)
prove("a retained undo entry cannot undo reset", [query == reset], Not(new_undo))
prove("undo for unrelated maps is unchanged", [query != reset], new_undo == old_undo)

size, changed = Ints("size changed")
next_size = If(changed == 1, If(size == 200, size, size + 1), size)
prove("bounded undo history after one edit", [size >= 0, size <= 200],
      And(next_size >= 0, next_size <= 200, Implies(changed == 1, next_size >= 1)))
