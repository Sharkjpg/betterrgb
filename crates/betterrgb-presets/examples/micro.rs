use mlua::{Lua, Function};
use std::time::Instant;
fn main() {
    let lua = Lua::new();
    let f: Function = lua.load(r#"
      local function render(x, y, t) return 0, 0, 0 end
      local wu8 = buffer.writeu8
      local out = buffer.create(1500)
      return function(n)
        for i = 1, n do
          local r, g, b = render(i, i, 0)
          wu8(out, i % 1500, r)
        end
      end
    "#).eval().unwrap();
    let t = Instant::now();
    f.call::<()>(1_000_000).unwrap();
    println!("plain Lua::new: {:.1} ns/iter", t.elapsed().as_nanos() as f64 / 1e6);
    let _h = lua.set_interrupt_oneshot(|_| Ok(mlua::VmState::Continue));
    let t = Instant::now();
    f.call::<()>(1_000_000).unwrap();
    println!("with oneshot interrupt: {:.1} ns/iter", t.elapsed().as_nanos() as f64 / 1e6);
    lua.set_memory_limit(24<<20).unwrap();
    let t = Instant::now();
    f.call::<()>(1_000_000).unwrap();
    println!("with memlimit: {:.1} ns/iter", t.elapsed().as_nanos() as f64 / 1e6);
}
