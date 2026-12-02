use anyhow::*;

use crate::datastruct::{
    Allocation, Backend, CType, CTypeKind, Layout, Loc, Piece, Place, Register, align_up,
};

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
use X64StructClass::*;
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
    pub fn new_sret() -> Self {
        // Sret 情况下，跳过%rdi
        Self {
            reg: 1,
            xmm_reg: 0,
            stack_offset: 0,
        }
    }
    pub fn alloc(&mut self, layout: &Layout) -> Result<Place> {
        // 数组形参退化为指针(int64)
        if layout.kind == CTypeKind::Array {
            return self.alloc(&Layout::from(CType::Int { len: 8 }));
        }

        let classes = classify(layout);
        // Memory:
        if classes.contains(&Memory) {
            return Ok(self.stack_alloc(layout));
        }

        // 这里需要一个临时寄存器副本
        // 临时寄存器允许我们在match到一半的时候回退并使用stack_alloc(对于例如{int，int}但是只有一个寄存器时)
        let mut reg = self.reg;
        let mut xmm = self.xmm_reg;
        let mut pieces = [Piece::default(); 2];
        let mut len = 0;

        for (i, class) in classes.into_iter().enumerate() {
            let loc = match class {
                NoClass => continue,
                // 整数
                Integer => {
                    let Some(&r) = X86_64_SYSV_INT_REG.get(reg) else {
                        return Ok(self.stack_alloc(layout));
                    };
                    reg += 1;
                    Loc::Reg(r.into())
                }
                // 浮点
                Sse => {
                    let Some(&r) = X86_64_SYSV_XMM_REG.get(xmm) else {
                        return Ok(self.stack_alloc(layout));
                    };
                    xmm += 1;
                    Loc::Reg(r.into())
                }
                Memory => unreachable!(),
            };
            pieces[len] = Piece {
                loc,
                offset: i * 8,
                size: (layout.size - i * 8).min(8),
            };
            len += 1;
        }
        // 应用临时寄存器修改
        self.reg = reg;
        self.xmm_reg = xmm;

        let alloc = if len == 0 {
            Allocation::Void
        } else {
            Allocation::Direct {
                pieces,
                len: len as u8,
            }
        };
        Ok(Place {
            size: layout.size,
            align: layout.align,
            alloc,
        })
    }
    fn stack_alloc(&mut self, layout: &Layout) -> Place {
        let align = layout.align.max(8);
        let offset = align_up(self.stack_offset, align);
        self.stack_offset = offset + align_up(layout.size, 8);
        Place {
            size: layout.size,
            align: layout.align,
            alloc: Allocation::Direct {
                pieces: [
                    Piece { loc: Loc::Stack(offset), offset: 0, size: layout.size },
                    Piece::default(),
                ],
                len: 1,
            },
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
        if ret.kind == CTypeKind::Array {
            bail!("Array is not allowed to return");
        }

        use X64StructClass::*;
        let classes = classify(ret);
        if classes.contains(&Memory) {
            return Ok(Place {
                size: ret.size,
                align: ret.align,
                alloc: Allocation::Indirect(Loc::Reg(X64Register::Rdi.into())),
            });
        }

        const RET_INT_REG: [X64Register; 2] = [X64Register::Rax, X64Register::Rdx];
        const RET_XMM_REG: [X64Register; 2] = [X64Register::Xmm0, X64Register::Xmm1];
        let (mut reg, mut xmm) = (0, 0);
        let mut pieces = [Piece::default(); 2];
        let mut len = 0;

        for (i, class) in classes.into_iter().enumerate() {
            let loc = match class {
                NoClass => continue,
                Integer => {
                    let r = RET_INT_REG[reg];
                    reg += 1;
                    Loc::Reg(r.into())
                }
                Sse => {
                    let r = RET_XMM_REG[xmm];
                    xmm += 1;
                    Loc::Reg(r.into())
                }
                Memory => unreachable!(),
            };
            pieces[len] = Piece { loc, offset: i * 8, size: (ret.size - i * 8).min(8) };
            len += 1;
        }

        let alloc = if len == 0 {
            Allocation::Void
        } else {
            Allocation::Direct { pieces, len: len as u8 }
        };
        Ok(Place { size: ret.size, align: ret.align, alloc })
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
