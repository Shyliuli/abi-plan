use anyhow::*;
use core::slice;
use crate::free;
#[inline]
pub(crate) fn align_up(val: usize, align: usize) -> usize {
    assert!(align.is_power_of_two());
    (val + align - 1) & !(align - 1)
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
/// CFunc C 函数声明。
///
/// - `args` 参数列表，`args_len` 为其长度，`ret` 为返回值类型。
///
/// 由外部程序构造后作为请求发送。
pub struct CFunc {
    pub args: *mut CType,
    pub args_len: u32,
    pub ret: CType,
}

#[derive(Debug, Clone, Copy)]
#[repr(C, u32)]
/// C 类型。
///
/// 指针类型用 `Int { len: 8, .. }` 表示；`Void` 用于返回值声明，
/// 空参数函数可以是 `len == 1 && *args == Void` 或 `len == 0`。
pub enum CType {
    Int { len: usize, signed: bool },
    Float { len: usize },
    Void,
    // 为 C 兼容布局使用 ptr + len。
    Struct { ptr: *mut CType, len: usize },
    Array { item: *mut CType, len: usize },
    Union { ptr: *mut CType, len: usize },
}

#[derive(Debug)]
#[repr(C)]
/// 调用计划，作为 abi_plan 库的计算结果，指导外部程序进行 ABI lowering。
///
/// `args` 由 malloc 分配，Rust 侧离开作用域自动释放，C 侧通过 `abi_plan_free` 释放。
pub struct CallPlan {
    pub ret: Place,
    pub args: *mut Place,
    pub args_len: usize,
    pub stack_size: usize,
}
impl CallPlan {
    pub fn get_args(&self) -> &[Place] {
        if self.args_len == 0 {
            &[]
        } else {
            unsafe { core::slice::from_raw_parts(self.args, self.args_len) }
        }
    }
    pub fn free(&mut self) {
        if !self.args.is_null() {
            unsafe { free(self.args.cast()) };
            self.args = core::ptr::null_mut();
            self.args_len = 0;
        }
    }
}

impl Drop for CallPlan {
    fn drop(&mut self) {
        self.free();
    }
}

pub type Register = u32;

#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub enum Loc {
    Reg(Register),
    Stack(usize),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Ext {
    #[default]
    None = 0,
    Sext,
    Zext,
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct Piece {
    pub loc: Loc,
    pub offset: usize,
    pub size: usize,
    pub ext: Ext,
}

impl Default for Piece {
    fn default() -> Self {
        Self {
            loc: Loc::Reg(Register::default()),
            offset: 0,
            size: 0,
            ext: Ext::None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
/// 分配方式：无、按值直传（1~2 块）或按引用间接传。
pub enum Allocation {
    Void,
    Direct { pieces: [Piece; 2], len: u8 },
    Indirect(Loc),
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct Place {
    pub size: usize,
    pub align: usize,
    pub alloc: Allocation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CTypeKind {
    Int { signed: bool },
    Float,
    Struct,
    Array,
    Union,
}

#[derive(Debug, Clone)]
pub(crate) struct Layout {
    pub(crate) size: usize,
    pub(crate) align: usize,
    // 主要用于 union 和 struct 的字段偏移量。
    pub(crate) offset: Vec<usize>,
    // 子类型。
    pub(crate) sub_layout: Vec<Layout>,
    pub(crate) kind: CTypeKind,
}
impl Layout {
    pub(crate) fn direct1(&self, p0: Piece) -> Place {
        Place {
            size: self.size,
            align: self.align,
            alloc: Allocation::Direct {
                pieces: [p0, Piece::default()],
                len: 1,
            },
        }
    }

    pub(crate) fn direct2(&self, p0: Piece, p1: Piece) -> Place {
        Place {
            size: self.size,
            align: self.align,
            alloc: Allocation::Direct {
                pieces: [p0, p1],
                len: 2,
            },
        }
    }
}
impl From<CType> for Layout {
    fn from(t: CType) -> Self {
        match t {
            CType::Int { len, signed } => {
                // 标量align往往是自然对齐...
                Layout {
                    size: len,
                    align: len,
                    // offset: 用于聚合类型
                    offset: vec![],
                    // sub_layout: 用于聚合类型
                    sub_layout: vec![],
                    kind: CTypeKind::Int { signed },
                }
            }
            CType::Float { len } => Layout {
                size: len,
                align: len,
                offset: vec![],
                sub_layout: vec![],
                kind: CTypeKind::Float,
            },
            CType::Void => {
                panic!("void cannot be a field/element");
            }
            CType::Struct { ptr, len } => {
                let mut current_offset = 0;
                let mut max_align = 1;
                let mut offset: Vec<usize> = Vec::with_capacity(len);
                let mut sub_layout: Vec<Layout> = Vec::with_capacity(len);

                let s = if len == 0 {
                    &[]
                } else {
                    unsafe { slice::from_raw_parts(ptr, len) }
                };
                for i in s {
                    let layout = Layout::from(*i);
                    // 字段起点
                    current_offset = align_up(current_offset, layout.align);
                    offset.push(current_offset);
                    current_offset += layout.size;
                    max_align = max_align.max(layout.align);
                    sub_layout.push(layout);
                }
                Layout {
                    size: align_up(current_offset, max_align),
                    align: max_align,
                    offset,
                    sub_layout,
                    kind: CTypeKind::Struct,
                }
            }
            CType::Array { item, len } => {
                let layout = Layout::from(unsafe { *item });
                Layout {
                    size: layout.size * len,
                    align: layout.align,
                    offset: vec![],
                    sub_layout: vec![layout],
                    kind: CTypeKind::Array,
                }
            }
            CType::Union { ptr, len } => {
                let mut max_size = 0;
                let mut max_align = 1;
                let mut sub_layout: Vec<Layout> = Vec::with_capacity(len);
                let s = unsafe { slice::from_raw_parts(ptr, len) };
                for i in s {
                    let layout = Layout::from(*i);
                    max_size = max_size.max(layout.size);
                    max_align = max_align.max(layout.align);
                    sub_layout.push(layout);
                }
                Layout {
                    size: align_up(max_size, max_align),
                    align: max_align,
                    offset: vec![],
                    sub_layout,
                    kind: CTypeKind::Union,
                }
            }
        }
    }
}

pub(crate) trait Backend {
    fn gen_plan(args: &[Layout], ret: Option<&Layout>) -> Result<(Place, Vec<Place>, usize)>;
}
