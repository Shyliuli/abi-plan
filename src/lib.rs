use core::cell::RefCell;
use core::ffi::{c_char, c_void};
use core::{ptr, slice};
use std::io::Write;

mod datastruct;
mod loongarch64_sysv;
mod x86_64_sysv;
pub use datastruct::{Allocation, CFunc, CallPlan, CType, Loc, Piece, Place, Register};
pub use loongarch64_sysv::Loong64Register;
pub use x86_64_sysv::X64Register;
use datastruct::{Backend, Layout};
use x86_64_sysv::X86_64SysvBackend;

unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
}

thread_local! {
    static ERR_BUF: RefCell<[u8; 256]> = const { RefCell::new([0; 256]) };
}

fn set_error(args: core::fmt::Arguments<'_>) {
    ERR_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.fill(0);
        let mut cur = &mut b[..255];
        let _ = cur.write_fmt(args);
    });
}

fn run_backend<B: Backend>(f: CFunc, p: *mut CallPlan) -> i32 {
    if p.is_null() {
        set_error(format_args!("abi_plan_gen got a nullptr"));
        return -1;
    }
    if f.args_len > 0 && f.args.is_null() {
        set_error(format_args!("abi_plan_gen got null args with args_len > 0"));
        return -1;
    }
    let args: Vec<Layout> = if f.args_len == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(f.args, f.args_len as usize) }
    }
    .iter()
    .map(|i| Layout::from(*i))
    .collect();
    let ret_layout = match f.ret {
        CType::Void => None,
        t => Some(Layout::from(t)),
    };
    match B::gen_plan(&args, ret_layout.as_ref()) {
        Ok((ret, places, stack_size)) => {
            let args_ptr = if places.is_empty() {
                ptr::null_mut()
            } else {
                let raw = unsafe { malloc(size_of::<Place>() * places.len()) } as *mut Place;
                assert!(!raw.is_null(), "malloc failed");
                unsafe { ptr::copy_nonoverlapping(places.as_ptr(), raw, places.len()) };
                raw
            };
            unsafe {
                *p = CallPlan {
                    ret,
                    args: args_ptr,
                    args_len: places.len(),
                    stack_size,
                };
            }
            0
        }
        Err(e) => {
            set_error(format_args!("{e}"));
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn abi_plan_error() -> *const c_char {
    ERR_BUF.with(|buf| buf.borrow().as_ptr() as *const c_char)
}

#[unsafe(no_mangle)]
pub extern "C" fn abi_plan_gen(f: CFunc, p: *mut CallPlan) -> i32 {
    run_backend::<X86_64SysvBackend>(f, p)
}