use anyhow::Result;

use crate::datastruct::{Backend, Layout, Place, Register};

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

impl From<Loong64Register> for Register {
    fn from(r: Loong64Register) -> Self {
        r as u32
    }
}



// Loong64 Lp64d ABI 后端。
pub(crate) struct LoongArch64Lp64dBackend {
    //loongarch64
}


impl Backend for LoongArch64Lp64dBackend {
    fn gen_plan(_args: &[Layout], _ret: Option<&Layout>) -> Result<(Place, Vec<Place>, usize)> {
        
    }
}