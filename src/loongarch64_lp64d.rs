use anyhow::Result;

use crate::{
    Ext, Piece,
    datastruct::{Allocation, Backend, CTypeKind, Layout, Loc, Place, Register, align_up},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Loong64Register {
    A0 = 0,
    A1,
    A2,
    A3,
    A4,
    A5,
    A6,
    A7,
    Fa0,
    Fa1,
    Fa2,
    Fa3,
    Fa4,
    Fa5,
    Fa6,
    Fa7,
}

use Loong64Register::*;
const GAR: [Loong64Register; 8] = [A0, A1, A2, A3, A4, A5, A6, A7];
const FAR: [Loong64Register; 8] = [Fa0, Fa1, Fa2, Fa3, Fa4, Fa5, Fa6, Fa7];
impl From<Loong64Register> for Register {
    fn from(r: Loong64Register) -> Self {
        r as u32
    }
}

// Loong64 Lp64d ABI 后端。
pub(crate) struct LoongArch64Lp64dBackend {
    //loongarch64
}

struct Loong64State {
    gar: usize,
    far: usize,
    stack_offset: usize,
}
impl Loong64State {
    fn new() -> Self {
        Loong64State {
            gar: 0,
            far: 0,
            stack_offset: 0,
        }
    }
    fn gar_remain(&self) -> usize {
        8 - self.gar
    }
    fn far_remain(&self) -> usize {
        8 - self.far
    }
    fn get_gar(&mut self) -> Option<Loong64Register> {
        if self.gar_remain() == 0 {
            return None;
        }
        self.gar += 1;
        Some(GAR[self.gar - 1])
    }
    fn get_far(&mut self) -> Option<Loong64Register> {
        if self.far_remain() == 0 {
            return None;
        }
        self.far += 1;
        Some(FAR[self.far - 1])
    }
    fn get_stack(&mut self, size: usize, align: usize) -> usize {
        // 栈上的对齐规则: 最小8字节，最大16字节(不得超过栈指针的对齐)
        let offset = align_up(self.stack_offset, align.clamp(8, 16));

        self.stack_offset = offset + align_up(size, 8);
        offset
    }
}
fn int_ext(size: usize, signed: bool) -> Ext {
    match size {
        1..4 if signed => Ext::Sext,
        1..4 => Ext::Zext,
        // loongarch64 4位长强制符号拓展.
        4 => Ext::Sext,
        _ => Ext::None,
    }
}

#[derive(Clone, Copy)]
struct Field {
    offset: usize,
    size: usize,
}
enum FpClass {
    OneFloat(Field),
    TwoFloats(Field, Field),
    FloatAndInt { fp: Field, int: Field, int_signed: bool },
}
// 将聚合类型展平为字段集合，保留每个字段相对于 layout 的偏移。
// 零大小类型返回空 Vec，Union 返回 None。
fn flatten(layout: &Layout) -> Option<Vec<(CTypeKind, Field)>> {
    if layout.size == 0 {
        return Some(Vec::new());
    }
    match layout.kind {
        CTypeKind::Int { .. } | CTypeKind::Float => (layout.size <= 8).then(|| {
            vec![(
                layout.kind,
                Field {
                    offset: 0,
                    size: layout.size,
                },
            )]
        }),
        CTypeKind::Struct => {
            let mut fields = Vec::new();
            for (sub, &offset) in layout.sub_layout.iter().zip(&layout.offset) {
                let mut flattened = flatten(sub)?;
                // sub_offset加上base_offset
                for (_, field) in &mut flattened {
                    field.offset += offset;
                }
                fields.append(&mut flattened);
            }
            Some(fields)
        }
        CTypeKind::Array => {
            let element = &layout.sub_layout[0];
            let flattened = flatten(element)?;
            let mut fields = Vec::new();
            for index in 0..(layout.size / element.size) {
                let offset = index * element.size;
                for &(kind, mut field) in &flattened {
                    field.offset += offset;
                    fields.push((kind, field));
                }
            }
            Some(fields)
        }
        CTypeKind::Union => None,
    }
}
// 1个浮点，2个浮点，1个整数一个浮点，其他
fn classify_fp(layout: &Layout) -> Option<FpClass> {
    match layout.kind {
        CTypeKind::Float if layout.size <= 8 => Some(FpClass::OneFloat(Field {
            offset: 0,
            size: layout.size,
        })),
        CTypeKind::Struct if layout.size <= 16 => match flatten(layout)?.as_slice() {
            [(CTypeKind::Float, f)] => Some(FpClass::OneFloat(*f)),
            [(CTypeKind::Float, f1), (CTypeKind::Float, f2)] => Some(FpClass::TwoFloats(*f1, *f2)),
            [(CTypeKind::Float, fp), (CTypeKind::Int { signed }, int)]
            | [(CTypeKind::Int { signed }, int), (CTypeKind::Float, fp)] => {
                Some(FpClass::FloatAndInt {
                    fp: *fp,
                    int: *int,
                    int_signed: *signed,
                })
            }
            _ => None,
        },
        _ => None,
    }
}
// 尝试分配浮点寄存器，如果失败则应走GPR
fn try_alloc_fp(fp: FpClass, layout: &Layout, state: &mut Loong64State) -> Option<Place> {
    match fp {
        FpClass::OneFloat(f) => state.get_far().map(|r| {
            layout.direct1(Piece {
                loc: Loc::Reg(r.into()),
                offset: f.offset,
                size: f.size,
                ext: Ext::None,
            })
        }),
        FpClass::TwoFloats(f1, f2) => {
            if state.far_remain() < 2 {
                return None;
            }
            // 前面已经检查过，这里不应该失败
            let r1 = state.get_far().unwrap();
            let r2 = state.get_far().unwrap();

            Some(layout.direct2(
                Piece {
                    loc: Loc::Reg(r1.into()),
                    offset: f1.offset,
                    size: f1.size,
                    ext: Ext::None,
                },
                Piece {
                    loc: Loc::Reg(r2.into()),
                    offset: f2.offset,
                    size: f2.size,
                    ext: Ext::None,
                },
            ))
        }
        FpClass::FloatAndInt { fp, int, int_signed } => {
            if state.far_remain() < 1 || state.gar_remain() < 1 {
                return None;
            }
            // 前面已经检查过，这里不应该失败
            let rf = state.get_far().unwrap();
            let ri = state.get_gar().unwrap();
            let pf = Piece {
                loc: Loc::Reg(rf.into()),
                offset: fp.offset,
                size: fp.size,
                ext: Ext::None,
            };
            let pi = Piece {
                loc: Loc::Reg(ri.into()),
                offset: int.offset,
                size: int.size,
                ext: int_ext(int.size, int_signed),
            };
            let (p0, p1) = if fp.offset < int.offset {
                (pf, pi)
            } else {
                (pi, pf)
            };
            Some(layout.direct2(p0, p1))
        }
    }
}

fn alloc_general(layout: &Layout, state: &mut Loong64State) -> Place {
    match layout.size {
        0 => Place {
            size: 0,
            align: layout.align,
            alloc: Allocation::Void,
        },
        1..=8 => {
            let loc = match state.get_gar() {
                Some(r) => Loc::Reg(r.into()),
                None => Loc::Stack(state.get_stack(layout.size, layout.align)),
            };
            let ext = match layout.kind {
                CTypeKind::Int { signed } => int_ext(layout.size, signed),
                _ => Ext::None,
            };
            layout.direct1(Piece {
                loc,
                offset: 0,
                size: layout.size,
                ext,
            })
        }
        9..=16 => match state.gar_remain() {
            2.. => {
                let r0 = state.get_gar().unwrap();
                let r1 = state.get_gar().unwrap();
                layout.direct2(
                    Piece {
                        loc: Loc::Reg(r0.into()),
                        offset: 0,
                        size: 8,
                        ext: Ext::None,
                    },
                    Piece {
                        loc: Loc::Reg(r1.into()),
                        offset: 8,
                        size: layout.size - 8,
                        ext: Ext::None,
                    },
                )
            }
            // 一个在reg，一个在栈上
            1 => {
                let r0 = state.get_gar().unwrap();
                let off = state.get_stack(layout.size - 8, 8);
                layout.direct2(
                    Piece {
                        loc: Loc::Reg(r0.into()),
                        offset: 0,
                        size: 8,
                        ext: Ext::None,
                    },
                    Piece {
                        loc: Loc::Stack(off),
                        offset: 8,
                        size: layout.size - 8,
                        ext: Ext::None,
                    },
                )
            }
            0 => {
                let off = state.get_stack(layout.size, layout.align);
                layout.direct1(Piece {
                    loc: Loc::Stack(off),
                    offset: 0,
                    size: layout.size,
                    ext: Ext::None,
                })
            }
        },
        _ => {
            let loc = match state.get_gar() {
                Some(r) => Loc::Reg(r.into()),
                None => Loc::Stack(state.get_stack(8, 8)),
            };
            Place {
                size: layout.size,
                align: layout.align,
                alloc: Allocation::Indirect(loc),
            }
        }
    }
}

fn alloc_ret(ret: &Layout) -> Place {
    if ret.size > 16 {
        return Place {
            size: ret.size,
            align: ret.align,
            alloc: Allocation::Indirect(Loc::Reg(A0.into())),
        };
    }
    let mut ret_state = Loong64State::new();
    classify_fp(ret)
        .and_then(|fp| try_alloc_fp(fp, ret, &mut ret_state))
        // 失败了则走普通的整数分配方式
        .unwrap_or_else(|| alloc_general(ret, &mut ret_state))
}

impl Backend for LoongArch64Lp64dBackend {
    fn gen_plan(args: &[Layout], ret: Option<&Layout>) -> Result<(Place, Vec<Place>, usize)> {
        let mut state = Loong64State::new();
        // 返回值
        let ret_place = match ret {
            None => Place {
                size: 0,
                align: 1,
                alloc: Allocation::Void,
            },
            Some(r) => alloc_ret(r),
        };
        if matches!(ret_place.alloc, Allocation::Indirect(_)) {
            state.get_gar().unwrap();
        }

        let mut places = Vec::with_capacity(args.len());
        // 参数
        for arg in args {
            // LoongArch64的分配逻辑:
            // 1. 我们有了一个整数分配方式
            // 2. 我们在这个基础上增加浮点ABI，因此增加几类常见特判:
            //    1. 1个浮点
            //    2. 2个浮点
            //    3. 浮点和整数
            // 其他情况(包括union)，我们就按照普通的整数分配方式来处理
            // 因此我们的处理方式就是先依据浮点尝试分类并分配，如果失败，则按照普通的整数分配方式来处理
            let place = classify_fp(arg)
                .and_then(|fp| try_alloc_fp(fp, arg, &mut state))
                // 失败了则走普通的整数分配方式
                .unwrap_or_else(|| alloc_general(arg, &mut state));
            places.push(place);
        }
        Ok((ret_place, places, align_up(state.stack_offset, 16)))
    }
}
