// TODO: 感觉可以优化一下啊，现在变成一个笛卡儿积了
// 是不是比如Int也可以塞到class里面？
use anyhow::*;

use crate::datastruct::{
    Allocation, Backend, CType, CTypeKind, Layout, Loc, Piece, Place, Register, align_up,
};

fn direct1(loc: Loc, size: usize) -> Allocation {
    Allocation::Direct {
        pieces: [Piece { loc, offset: 0, size }, Piece::default()],
        len: 1,
    }
}

fn direct2(r0: X64Register, r1: X64Register, total_size: usize) -> Allocation {
    Allocation::Direct {
        pieces: [
            Piece { loc: Loc::Reg(r0.into()), offset: 0, size: 8 },
            Piece { loc: Loc::Reg(r1.into()), offset: 8, size: total_size - 8 },
        ],
        len: 2,
    }
}

/// x86-64 SysV ABI 后端。
pub(crate) struct X86_64SysvBackend {
    //x64
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum X64Register {
    Rax = 0,
    Rcx,
    Rdx,
    Rbx,
    Rsp,
    Rbp,
    Rsi,
    Rdi,
    R8,
    R9,
    Xmm0,
    Xmm1,
    Xmm2,
    Xmm3,
    Xmm4,
    Xmm5,
    Xmm6,
    Xmm7,
}
impl From<X64Register> for Register {
    fn from(r: X64Register) -> Self {
        r as u32
    }
}

pub(crate) struct X64SysvState {
    reg: usize,
    xmm_reg: usize,
    stack_offset: usize,
}
const X86_64_SYSV_INT_REG_LEN: usize = 6;
const X86_64_SYSV_XMM_REG_LEN: usize = 8;
const X86_64_SYSV_INT_REG: [X64Register; X86_64_SYSV_INT_REG_LEN] = [
    X64Register::Rdi,
    X64Register::Rsi,
    X64Register::Rdx,
    X64Register::Rcx,
    X64Register::R8,
    X64Register::R9,
];
const X86_64_SYSV_XMM_REG: [X64Register; X86_64_SYSV_XMM_REG_LEN] = [
    X64Register::Xmm0,
    X64Register::Xmm1,
    X64Register::Xmm2,
    X64Register::Xmm3,
    X64Register::Xmm4,
    X64Register::Xmm5,
    X64Register::Xmm6,
    X64Register::Xmm7,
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
                            alloc: direct1(Loc::Reg(reg.into()), layout.size),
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
                            alloc: direct2(r0, r1, layout.size),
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
                            alloc: direct1(Loc::Reg(reg.into()), layout.size),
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
                            direct1(Loc::Reg(r0.into()), layout.size)
                        }
                        None => return Ok(self.stack_alloc(layout)),
                    },
                    [Sse, NoClass] => match X86_64_SYSV_XMM_REG.get(self.xmm_reg) {
                        Some(&r0) => {
                            self.xmm_reg += 1;
                            direct1(Loc::Reg(r0.into()), layout.size)
                        }
                        None => return Ok(self.stack_alloc(layout)),
                    },
                    // 2个整数/浮点(不能一个在寄存器一个在栈！)
                    [Integer, Integer] => match X86_64_SYSV_INT_REG.get(self.reg..self.reg + 2) {
                        Some(&[r0, r1]) => {
                            self.reg += 2;
                            direct2(r0, r1, layout.size)
                        }
                        _ => return Ok(self.stack_alloc(layout)),
                    },
                    [Sse, Sse] => match X86_64_SYSV_XMM_REG.get(self.xmm_reg..self.xmm_reg + 2) {
                        Some(&[r0, r1]) => {
                            self.xmm_reg += 2;
                            direct2(r0, r1, layout.size)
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
                            direct2(r0, r1, layout.size)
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
                            direct2(r0, r1, layout.size)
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
            alloc: direct1(Loc::Stack(offset), layout.size),
        }
    }
}
pub(crate) struct X64SysPlanner<'a> {
    args: &'a [Layout],
    ret: Option<&'a Layout>,
}

impl<'a> X64SysPlanner<'a> {
    pub fn new(args: &'a [Layout], ret: Option<&'a Layout>) -> Self {
        X64SysPlanner { args, ret }
    }
    fn ret(&self) -> Result<Place> {
        let Some(ret) = self.ret else {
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
                    alloc: direct1(Loc::Reg(X64Register::Rax.into()), ret.size),
                }),
                16 => Ok(Place {
                    size: ret.size,
                    align: ret.align,
                    alloc: direct2(X64Register::Rax, X64Register::Rdx, ret.size),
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
                    alloc: direct1(Loc::Reg(X64Register::Xmm0.into()), ret.size),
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
                    [Memory, _] | [_, Memory] => {
                        Allocation::Indirect(Loc::Reg(X64Register::Rdi.into()))
                    }
                    [Integer, NoClass] => direct1(Loc::Reg(X64Register::Rax.into()), ret.size),
                    [Sse, NoClass] => direct1(Loc::Reg(X64Register::Xmm0.into()), ret.size),
                    [Integer, Integer] => direct2(X64Register::Rax, X64Register::Rdx, ret.size),
                    [Integer, Sse] => direct2(X64Register::Rax, X64Register::Xmm0, ret.size),
                    [Sse, Integer] => direct2(X64Register::Xmm0, X64Register::Rax, ret.size),
                    [Sse, Sse] => direct2(X64Register::Xmm0, X64Register::Xmm1, ret.size),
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

    pub fn plan(&self) -> Result<(Place, Vec<Place>, usize)> {
        let ret = self.ret()?;
        // plan需要根据sret情况分配rdi
        let mut state = match ret.alloc {
            Allocation::Indirect(_) => X64SysvState::new_sret(),
            _ => X64SysvState::new(),
        };
        let mut places = Vec::with_capacity(self.args.len());
        for arg in self.args {
            places.push(state.alloc(arg)?);
        }
        //SysV 要求 call 前 %rsp 16 字节对齐
        Ok((ret, places, align_up(state.stack_offset, 16)))
    }
}
impl Backend for X86_64SysvBackend {
    fn gen_plan(args: &[Layout], ret: Option<&Layout>) -> Result<(Place, Vec<Place>, usize)> {
        X64SysPlanner::new(args, ret).plan()
    }
}
