//! Cancels and timeouts for statements that are already running.
//!
//! PostgreSQL expects signals. PGlite has none, so an epoch tick raises
//! `InterruptPending`, and a hook at the top of the guest's `ProcessInterrupts`
//! runs whatever is due. The statement then fails with a normal SQL error
//! (`57014`) and the engine keeps running.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use wasmtime::{AsContext, Caller, StoreHookState, TypedFunc, UpdateDeadline};

use crate::host::{HostState, unix_nanos};

/// Import borrowed as the hook. PGlite otherwise calls it only while exiting.
pub const HOOK_IMPORT: &str = "_emscripten_runtime_keepalive_clear";
/// Change this when `add_hook` changes, so cached modules are rebuilt.
pub const HOOK_REVISION: u32 = 2;
/// How long a cancelled statement may take to reach an interrupt check.
const GRACE: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct Interrupts {
    /// Guest addresses of `InterruptPending` and `QueryCancelPending`.
    pub pending: i32,
    pub cancel: i32,
    pub alarm: TypedFunc<(i32, f64), ()>,
}

fn read_flag(ctx: &impl AsContext<Data = HostState>, ptr: i32) -> bool {
    let store = ctx.as_context();
    store.data().read_u32(&store, ptr) != 0
}

/// Runs on every epoch tick while a statement executes.
pub fn on_tick(
    mut ctx: StoreHookState<'_, HostState>,
    since: &mut Option<Instant>,
) -> wasmtime::Result<UpdateDeadline> {
    let now = Instant::now();
    let state = ctx.data_mut();
    let requested = state
        .cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::SeqCst));
    let due = state.timers.iter().flatten().any(|at| *at <= now);
    let (Some(memory), Some(guest)) = (state.memory, state.interrupts.clone()) else {
        *since = None;
        return if requested {
            Err(wasmtime::Error::msg("statement cancelled"))
        } else {
            Ok(UpdateDeadline::Continue(1))
        };
    };
    if requested || due {
        let offset = guest.pending as usize;
        if offset + 4 <= memory.data_size(&ctx) {
            // SAFETY: the range is in bounds, and the guest is suspended on this
            // thread inside the epoch call, so nothing else accesses it. The guest
            // declares the flag volatile and the compiler reloads memory after calls.
            unsafe {
                memory
                    .data_ptr(&ctx)
                    .add(offset)
                    .cast::<[u8; 4]>()
                    .write([1, 0, 0, 0])
            };
        }
    }
    if requested || read_flag(&ctx, guest.cancel) {
        // Stop code that never checks for interrupts. The gateway then reopens
        // the last committed state.
        if since.get_or_insert(now).elapsed() > GRACE {
            *since = None;
            return Err(wasmtime::Error::msg("statement ignored cancellation"));
        }
    } else {
        *since = None;
    }
    Ok(UpdateDeadline::Continue(1))
}

/// Host side of the hook, called by the guest at the start of `ProcessInterrupts`.
pub fn on_process_interrupts(caller: &mut Caller<'_, HostState>) -> wasmtime::Result<()> {
    let Some(guest) = caller.data().interrupts.clone() else {
        return Ok(());
    };
    for which in 0..caller.data().timers.len() {
        let timer = &mut caller.data_mut().timers[which];
        if timer.is_some_and(|at| at <= Instant::now()) {
            *timer = None;
            let ms = unix_nanos() as f64 / 1_000_000.0;
            guest.alarm.call(&mut *caller, (which as i32, ms))?;
        }
    }
    let cancelled = caller
        .data()
        .cancel
        .as_ref()
        .is_some_and(|flag| flag.swap(false, Ordering::SeqCst));
    if cancelled {
        set_cancel(caller, &guest, 1);
    }
    Ok(())
}

pub fn set_cancel(
    store: &mut impl wasmtime::AsContextMut<Data = HostState>,
    guest: &Interrupts,
    value: u32,
) {
    if let Some(memory) = store.as_context().data().memory {
        for ptr in [guest.cancel, guest.pending] {
            let _ = memory.write(&mut *store, ptr as usize, &value.to_le_bytes());
        }
    }
}

/// Bounds-checked reader over a WebAssembly binary.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8> {
        let byte = *self.bytes.get(self.pos).context("truncated module")?;
        self.pos += 1;
        Ok(byte)
    }

    fn uint(&mut self) -> Result<usize> {
        let mut value = 0u64;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            value |= ((byte & 0x7F) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok(value as usize);
            }
        }
        anyhow::bail!("invalid integer")
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(len).context("invalid length")?;
        let out = self.bytes.get(self.pos..end).context("truncated module")?;
        self.pos = end;
        Ok(out)
    }

    fn limits(&mut self) -> Result<()> {
        if self.byte()? & 1 != 0 {
            self.uint()?;
        }
        self.uint()?;
        Ok(())
    }
}

fn push_uint(out: &mut Vec<u8>, mut value: usize) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Function indexes this patch needs.
#[derive(Default)]
struct Symbols {
    imported: usize,
    hook: Option<usize>,
    poll: Option<usize>,
    process_interrupts: Option<usize>,
    wait_latch: Option<usize>,
}

fn read_imports(section: &mut Reader<'_>, symbols: &mut Symbols) -> Result<()> {
    for _ in 0..section.uint()? {
        let len = section.uint()?;
        section.take(len)?;
        let len = section.uint()?;
        let name = section.take(len)?;
        match section.byte()? {
            0 => {
                section.uint()?;
                if name == HOOK_IMPORT.as_bytes() {
                    symbols.hook = Some(symbols.imported);
                } else if name == b"__syscall_poll" {
                    symbols.poll = Some(symbols.imported);
                }
                symbols.imported += 1;
            }
            1 => {
                section.byte()?;
                section.limits()?;
            }
            2 => section.limits()?,
            3 => {
                section.take(2)?;
            }
            4 => {
                section.byte()?;
                section.uint()?;
            }
            kind => anyhow::bail!("unknown import kind {kind}"),
        }
    }
    Ok(())
}

/// Call `hook` first, then run the original body.
fn prepend_call(body: &[u8], hook: usize) -> Result<Vec<u8>> {
    let mut reader = Reader {
        bytes: body,
        pos: 0,
    };
    for _ in 0..reader.uint()? {
        reader.uint()?;
        reader.byte()?;
    }
    let mut out = body[..reader.pos].to_vec();
    out.push(0x10);
    push_uint(&mut out, hook);
    out.extend_from_slice(&body[reader.pos..]);
    Ok(out)
}

/// `WaitLatch(latch, events, timeout, info)` as
/// `poll(0, 0, timeout); return events & (WL_LATCH_SET | WL_TIMEOUT)`.
/// The original spins on the clock and never checks for interrupts. Callers
/// already handle early wakeups, so short host sleeps keep them cancellable.
fn sleep_body(poll: usize) -> Vec<u8> {
    let mut out = vec![0x00, 0x41, 0x00, 0x41, 0x00, 0x20, 0x02, 0x10];
    push_uint(&mut out, poll);
    out.extend_from_slice(&[0x1A, 0x20, 0x01, 0x41, 0x09, 0x71, 0x0B]);
    out
}

/// Make the engine interruptible: hook `ProcessInterrupts` and replace
/// `WaitLatch`. Modules without these symbols (initdb) are returned unchanged.
pub fn add_hook(wasm: Vec<u8>) -> Result<Vec<u8>> {
    ensure!(wasm.starts_with(b"\0asm"), "not a WebAssembly module");
    let mut symbols = Symbols::default();
    let mut module = Reader {
        bytes: &wasm,
        pos: 8,
    };
    while module.pos < wasm.len() {
        let start = module.pos;
        let id = module.byte()?;
        let len = module.uint()?;
        let mut section = Reader {
            bytes: module.take(len)?,
            pos: 0,
        };
        match id {
            2 => read_imports(&mut section, &mut symbols)?,
            7 => {
                for _ in 0..section.uint()? {
                    let len = section.uint()?;
                    let name = section.take(len)?;
                    let kind = section.byte()?;
                    let index = section.uint()?;
                    match (kind, name) {
                        (0, b"ProcessInterrupts") => symbols.process_interrupts = Some(index),
                        (0, b"WaitLatch") => symbols.wait_latch = Some(index),
                        _ => {}
                    }
                }
            }
            10 => {
                let (Some(hook), Some(poll), Some(interrupts), Some(latch)) = (
                    symbols.hook,
                    symbols.poll,
                    symbols.process_interrupts,
                    symbols.wait_latch,
                ) else {
                    break;
                };
                let count = section.uint()?;
                let mut code = Vec::with_capacity(len + 32);
                push_uint(&mut code, count);
                for index in symbols.imported..symbols.imported + count {
                    let len = section.uint()?;
                    let body = section.take(len)?;
                    let changed = if index == interrupts {
                        Some(prepend_call(body, hook)?)
                    } else if index == latch {
                        Some(sleep_body(poll))
                    } else {
                        None
                    };
                    let body = changed.as_deref().unwrap_or(body);
                    push_uint(&mut code, body.len());
                    code.extend_from_slice(body);
                }
                let mut out = Vec::with_capacity(wasm.len() + 32);
                out.extend_from_slice(&wasm[..start]);
                out.push(10);
                push_uint(&mut out, code.len());
                out.extend_from_slice(&code);
                out.extend_from_slice(&wasm[module.pos..]);
                return Ok(out);
            }
            _ => {}
        }
    }
    Ok(wasm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmtime::{Engine, Instance, Module, Store};

    #[test]
    fn hooks_interrupts_and_replaces_latch_wait() {
        let wat = format!(
            r#"(module
            (import "env" "memory" (memory 1))
            (import "env" "__syscall_poll" (func $poll (param i32 i32 i32) (result i32)))
            (import "env" "{HOOK_IMPORT}" (func $hook))
            (func $other (result i32) i32.const 5)
            (func (export "ProcessInterrupts") (local i32 i64) nop)
            (func (export "WaitLatch") (param i32 i32 i32 i32) (result i32) unreachable)
            (func (export "after") (result i32) call $other))"#
        );
        let engine = Engine::default();
        let wasm = wat::parse_str(wat).unwrap();
        let module = Module::new(&engine, add_hook(wasm).unwrap()).unwrap();
        let mut store = Store::new(&engine, Vec::new());
        let memory =
            wasmtime::Memory::new(&mut store, wasmtime::MemoryType::new(1, None).unwrap()).unwrap();
        let poll = wasmtime::Func::wrap(
            &mut store,
            |mut caller: Caller<'_, Vec<i32>>, _: i32, _: i32, ms: i32| {
                caller.data_mut().push(ms);
                0
            },
        );
        let hook = wasmtime::Func::wrap(&mut store, |mut caller: Caller<'_, Vec<i32>>| {
            caller.data_mut().push(-1)
        });
        let imports = [memory.into(), poll.into(), hook.into()];
        let instance = Instance::new(&mut store, &module, &imports).unwrap();
        let interrupts = instance
            .get_typed_func::<(), ()>(&mut store, "ProcessInterrupts")
            .unwrap();
        interrupts.call(&mut store, ()).unwrap();
        let wait = instance
            .get_typed_func::<(i32, i32, i32, i32), i32>(&mut store, "WaitLatch")
            .unwrap();
        assert_eq!(wait.call(&mut store, (0, 41, 250, 0)).unwrap(), 9);
        let after = instance
            .get_typed_func::<(), i32>(&mut store, "after")
            .unwrap();
        assert_eq!(after.call(&mut store, ()).unwrap(), 5);
        assert_eq!(store.data(), &[-1, 250]);
    }
}
