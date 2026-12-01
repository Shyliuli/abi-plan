use anyhow::*;
use core::{ffi::c_void, slice};

use crate::datastruct::{
    Allocation, Backend, CFunc, CType, CTypeKind, CallPlan, Layout, Place, Register, align_up,
};

// 指针:使用malloc
/// cbindgen:ignore
unsafe extern "C" {
    unsafe fn malloc(size: usize) -> *mut c_void;
    unsafe fn free(ptr: *mut c_void);
}

/// x86-64 SysV ABI 后端。
pub(crate) struct X86_64SysvBackend {
    //x64
}

pub(crate) struct X64SysvState {
    reg: usize,
    xmm_reg: usize,
    stack_offset: usize,
}
const X86_64_SYSV_INT_REG_LEN: usize = 6;
const X86_64_SYSV_XMM_REG_LEN: usize = 8;
const X86_64_SYSV_INT_REG: [Register; X86_64_SYSV_INT_REG_LEN] = [
    Register::Rdi,
    Register::Rsi,
    Register::Rdx,
    Register::Rcx,
    Register::R8,
    Register::R9,
];
const X86_64_SYSV_XMM_REG: [Register; X86_64_SYSV_XMM_REG_LEN] = [
    Register::Xmm0,
    Register::Xmm1,
    Register::Xmm2,
    Register::Xmm3,
    Register::Xmm4,
    Register::Xmm5,
    Register::Xmm6,
    Register::Xmm7,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum X64StructClass {
    NoClass,
    Integer,
    Sse,
    Memory,
}
// x64Struct的合并规则
fn merge_class(a: X64StructClass, b: X64StructClass) -> X64StructClass {
    match (a, b) {
        // NoClass合并时按照对方
        (X64StructClass::NoClass, x) | (x, X64StructClass::NoClass) => x,
        // Memory会传染
        (X64StructClass::Memory, _) | (_, X64StructClass::Memory) => X64StructClass::Memory,
        // Integer会在无Memory的情况下传染
        (X64StructClass::Integer, _) | (_, X64StructClass::Integer) => X64StructClass::Integer,
        // 均为SSE为SSE
        (X64StructClass::Sse, X64StructClass::Sse) => X64StructClass::Sse,
    }
}
// 遍历结构体，获取sub_layout的Class
// 
fn walk(layout: &Layout, offset: usize, classes: &mut [X64StructClass; 2]) {
    //空结构体类型, 什么都不要做，已经是0初始化了，在递归中如果写入两个NoClass会覆盖
    if layout.size == 0 {
        return;
    }
    match layout.kind {
        CTypeKind::Int => {
            // 一个字段的字节[offset, offset + size - 1]
            // 按照eightbyte/8得到class
            // class则按照类型将同一个eightbyte 之前的classes(比如一个float 一个inr)
            //(之前就是SSE，这里变成merge_class(SSE,Int))
            for i in (offset / 8)..=((offset + layout.size - 1) / 8) {
                classes[i] = merge_class(classes[i], X64StructClass::Integer);
            }
        }
        CTypeKind::Float => {
            if layout.size > 8 {
                todo!("x87 / long double");
            }
            for i in (offset / 8)..=((offset + layout.size - 1) / 8) {
                classes[i] = merge_class(classes[i], X64StructClass::Sse);
            }
        }
        CTypeKind::Struct => {
            // 递归处理结构体
            // 调用walk的结构体小于16字节，这里就不需要检查了
            for (sub, &off) in layout.sub_layout.iter().zip(&layout.offset) {
                walk(sub, offset + off, classes);
            }
        }
        CTypeKind::Array => {
            let elem = &layout.sub_layout[0];
            // 类似递归调用结构体地递归array
            for i in 0..(layout.size / elem.size) {
                walk(elem, offset + i * elem.size, classes);
            }
        }
        CTypeKind::Union => {
            // Union的offset均为base_offset
            for sub in &layout.sub_layout {
                walk(sub, offset, classes);
            }
        }
    }
}
fn classify(layout: &Layout) -> [X64StructClass; 2] {
    if layout.size == 0 {
        todo!("NoClass / empty layout");
    }
    if layout.size > 16 {
        return [X64StructClass::Memory, X64StructClass::Memory];
    }
    /*16字节以内，最多2个classes*/
    let mut classes = [X64StructClass::NoClass; 2];
    // 递归分类
    walk(layout, 0, &mut classes);
    classes
}
impl X64SysvState {
    pub fn new() -> Self {
        // 0 初始化
        Self {
            reg: 0,
            xmm_reg: 0,
            stack_offset: 0,
        }
    }
    pub fn new_sret()->Self{
        // Sret 情况下，跳过%rdi
        Self {
            reg: 1,
            xmm_reg: 0,
            stack_offset: 0,
        }
    }
    pub fn alloc(&mut self, layout: &Layout) -> Result<Place> {
        match layout.kind {
            CTypeKind::Int => match layout.size {
                0..=8 => {
                    if let Some(&reg) = X86_64_SYSV_INT_REG.get(self.reg) {
                        self.reg += 1;
                        return Ok(Place {
                            size: layout.size,
                            align: layout.align,
                            alloc: Allocation::Reg {
                                regs: [reg, Register::default()],
                                len: 1,
                            },
                        });
                    } else {
                        Ok(self.stack_alloc(layout))
                    }
                }
                16 => {
                    if let Some(&[r0, r1]) = X86_64_SYSV_INT_REG.get(self.reg..self.reg + 2) {
                        self.reg += 2;
                        return Ok(Place {
                            size: layout.size,
                            align: layout.align,
                            alloc: Allocation::Reg {
                                regs: [r0, r1],
                                len: 2,
                            },
                        });
                    } else {
                        Ok(self.stack_alloc(layout))
                    }
                }
                _ => bail!("Invalid int size {}", layout.size),
            },
            CTypeKind::Float => match layout.size {
                0..=8 => {
                    if let Some(&reg) = X86_64_SYSV_XMM_REG.get(self.xmm_reg) {
                        self.xmm_reg += 1;
                        Ok(Place {
                            size: layout.size,
                            align: layout.align,
                            alloc: Allocation::Reg {
                                regs: [reg, Register::default()],
                                len: 1,
                            },
                        })
                    } else {
                        Ok(self.stack_alloc(layout))
                    }
                }
                _ => bail!("Unsupported float size {}", layout.size),
            },
            CTypeKind::Array => {
                // 数组退化为指针->int64
                self.alloc(&Layout::from(CType::Int { len: 8 }))
            }
            CTypeKind::Struct | CTypeKind::Union => {
                use X64StructClass::*;
                let alloc = match classify(layout) {
                    // Memory: stack
                    [Memory, _] | [_, Memory] => return Ok(self.stack_alloc(layout)),
                    // 一个整数/浮点
                    [Integer, NoClass] => match X86_64_SYSV_INT_REG.get(self.reg) {
                        Some(&r0) => {
                            self.reg += 1;
                            Allocation::Reg { regs: [r0, Register::default()], len: 1 }
                        }
                        None => return Ok(self.stack_alloc(layout)),
                    },
                    [Sse, NoClass] => match X86_64_SYSV_XMM_REG.get(self.xmm_reg) {
                        Some(&r0) => {
                            self.xmm_reg += 1;
                            Allocation::Reg { regs: [r0, Register::default()], len: 1 }
                        }
                        None => return Ok(self.stack_alloc(layout)),
                    },
                    // 2个整数/浮点(不能一个在寄存器一个在栈！)
                    [Integer, Integer] => match X86_64_SYSV_INT_REG.get(self.reg..self.reg + 2) {
                        Some(&[r0, r1]) => {
                            self.reg += 2;
                            Allocation::Reg { regs: [r0, r1], len: 2 }
                        }
                        _ => return Ok(self.stack_alloc(layout)),
                    },
                    [Sse, Sse] => match X86_64_SYSV_XMM_REG.get(self.xmm_reg..self.xmm_reg + 2) {
                        Some(&[r0, r1]) => {
                            self.xmm_reg += 2;
                            Allocation::Reg { regs: [r0, r1], len: 2 }
                        }
                        _ => return Ok(self.stack_alloc(layout)),
                    },
                    // 整数浮点混合
                    [Integer, Sse] => match (
                        X86_64_SYSV_INT_REG.get(self.reg),
                        X86_64_SYSV_XMM_REG.get(self.xmm_reg),
                    ) {
                        (Some(&r0), Some(&r1)) => {
                            self.reg += 1;
                            self.xmm_reg += 1;
                            Allocation::Reg { regs: [r0, r1], len: 2 }
                        }
                        _ => return Ok(self.stack_alloc(layout)),
                    },
                    [Sse, Integer] => match (
                        X86_64_SYSV_XMM_REG.get(self.xmm_reg),
                        X86_64_SYSV_INT_REG.get(self.reg),
                    ) {
                        (Some(&r0), Some(&r1)) => {
                            self.xmm_reg += 1;
                            self.reg += 1;
                            Allocation::Reg { regs: [r0, r1], len: 2 }
                        }
                        _ => return Ok(self.stack_alloc(layout)),
                    },
                    [NoClass, NoClass] => Allocation::Void,
                    _ => bail!("Unsupported struct in alloc: {:?}", layout),
                };
                Ok(Place {
                    size: layout.size,
                    align: layout.align,
                    alloc,
                })
            }
        }
    }
    fn stack_alloc(&mut self, layout: &Layout) -> Place {
        let align = layout.align.max(8);
        let offset = align_up(self.stack_offset, align);
        self.stack_offset = offset + align_up(layout.size, 8);
        Place {
            size: layout.size,
            align: layout.align,
            alloc: Allocation::Stack { offset },
        }
    }
}
pub(crate) struct X64SysPlanner<'a> {
    args: &'a [Layout],
    ret: Option<Layout>,
}

impl<'a> X64SysPlanner<'a> {
    pub fn new(args: &'a [Layout], ret: Option<Layout>) -> Self {
        X64SysPlanner { args, ret }
    }
    fn ret(&self) -> Result<Place> {
        let Some(ret) = &self.ret else {
            return Ok(Place {
                size: 0,
                align: 0,
                alloc: Allocation::Void,
            });
        };
        match ret.kind {
            CTypeKind::Int => match ret.size {
                0..=8 => Ok(Place {
                    size: ret.size,
                    align: ret.align,
                    alloc: Allocation::Reg {
                        regs: [Register::Rax, Register::default()],
                        len: 1,
                    },
                }),
                16 => Ok(Place {
                    size: ret.size,
                    align: ret.align,
                    alloc: Allocation::Reg {
                        regs: [Register::Rax, Register::Rdx],
                        len: 2,
                    },
                }),
                _ => {
                    bail!("Invalid int size:{}", ret.size)
                }
            },
            CTypeKind::Float => {
                if ret.size > 16 {
                    bail!("Invalid float size:{}", ret.size)
                }
                Ok(Place {
                    size: ret.size,
                    align: ret.align,
                    alloc: Allocation::Reg {
                        regs: [Register::Xmm0, Register::default()],
                        len: 1,
                    },
                })
            }
            // C语言不允许返回数组
            CTypeKind::Array => {
                bail!("Array is not allowed to return")
            }
            // Union: Union在classify中和struct相同
            // 因为它等效于offset均为0的结构体
            CTypeKind::Struct | CTypeKind::Union=> {
                use X64StructClass::*;
                let alloc = match classify(ret) {
                    [Memory, _] | [_, Memory] => Allocation::Sret,
                    [Integer, NoClass] => Allocation::Reg {
                        regs: [Register::Rax, Register::default()],
                        len: 1,
                    },
                    [Sse, NoClass] => Allocation::Reg {
                        regs: [Register::Xmm0, Register::default()],
                        len: 1,
                    },
                    [Integer, Integer] => Allocation::Reg {
                        regs: [Register::Rax, Register::Rdx],
                        len: 2,
                    },
                    [Integer, Sse] => Allocation::Reg {
                        regs: [Register::Rax, Register::Xmm0],
                        len: 2,
                    },
                    [Sse, Integer] => Allocation::Reg {
                        regs: [Register::Xmm0, Register::Rax],
                        len: 2,
                    },
                    [Sse, Sse] => Allocation::Reg {
                        regs: [Register::Xmm0, Register::Xmm1],
                        len: 2,
                    },
                    [NoClass, NoClass] => Allocation::Void,
                    _ => bail!("Unsupported struct return: {:?}", ret),
                };
                Ok(Place {
                    size: ret.size,
                    align: ret.align,
                    alloc,
                })
            }
            
        }
    }
    // 返回ret类型和栈

    pub fn plan(&self, mut on_arg: impl FnMut(Place)) -> Result<(Place,usize)> {
        let ret= self.ret()?;
        // plan需要根据sret情况分配rdi
        let mut state = match ret.alloc{
            Allocation::Sret => {
                X64SysvState::new_sret()
            }
            _ => {
                X64SysvState::new()
            }
        };
        for arg in self.args {
            let p = state.alloc(arg)?;
            on_arg(p);
        }
        //SysV 要求 call 前 %rsp 16 字节对齐
        Ok((ret,align_up(state.stack_offset, 16)))
    }
}
impl Backend for X86_64SysvBackend {
    fn gen_plan(f: CFunc) -> Result<CallPlan> {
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
        let p = X64SysPlanner::new(&args, ret_layout);
        let args = unsafe { malloc(size_of::<Place>() * args.len()) } as *mut Place;
        let mut cur = 0usize;
        let (ret,ss) = p.plan(|piece| {
            unsafe { *args.add(cur) = piece };
            cur += 1;
        })?;
        Ok(CallPlan {
            ret: ret,
            args: args,
            args_len: cur,
            stack_size: ss,
        })
    }
}
