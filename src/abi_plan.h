#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

enum ABI
#if __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // __STDC_VERSION__ >= 202311L
 {
  ABI_X86_64Sysv = 0,
  ABI_LoongArch64Lp64d = 1,
};
#if __STDC_VERSION__ >= 202311L
typedef enum ABI ABI;
#else
typedef uint32_t ABI;
#endif // __STDC_VERSION__ >= 202311L

enum Ext
#if __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // __STDC_VERSION__ >= 202311L
 {
  Ext_None = 0,
  Ext_Sext,
  Ext_Zext,
};
#if __STDC_VERSION__ >= 202311L
typedef enum Ext Ext;
#else
typedef uint32_t Ext;
#endif // __STDC_VERSION__ >= 202311L

enum X64Register
#if __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // __STDC_VERSION__ >= 202311L
 {
  X64Register_Rax = 0,
  X64Register_Rcx,
  X64Register_Rdx,
  X64Register_Rbx,
  X64Register_Rsp,
  X64Register_Rbp,
  X64Register_Rsi,
  X64Register_Rdi,
  X64Register_R8,
  X64Register_R9,
  X64Register_Xmm0,
  X64Register_Xmm1,
  X64Register_Xmm2,
  X64Register_Xmm3,
  X64Register_Xmm4,
  X64Register_Xmm5,
  X64Register_Xmm6,
  X64Register_Xmm7,
};
#if __STDC_VERSION__ >= 202311L
typedef enum X64Register X64Register;
#else
typedef uint32_t X64Register;
#endif // __STDC_VERSION__ >= 202311L

enum Loong64Register
#if __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // __STDC_VERSION__ >= 202311L
 {
  Loong64Register_A0 = 0,
  Loong64Register_A1,
  Loong64Register_A2,
  Loong64Register_A3,
  Loong64Register_A4,
  Loong64Register_A5,
  Loong64Register_A6,
  Loong64Register_A7,
  Loong64Register_Fa0,
  Loong64Register_Fa1,
  Loong64Register_Fa2,
  Loong64Register_Fa3,
  Loong64Register_Fa4,
  Loong64Register_Fa5,
  Loong64Register_Fa6,
  Loong64Register_Fa7,
};
#if __STDC_VERSION__ >= 202311L
typedef enum Loong64Register Loong64Register;
#else
typedef uint32_t Loong64Register;
#endif // __STDC_VERSION__ >= 202311L

/**
 * C 类型。
 *
 * 指针类型用 `Int { len: 8, .. }` 表示；`Void` 用于返回值声明，
 * 空参数函数可以是 `len == 1 && *args == Void` 或 `len == 0`。
 */
enum CType_Tag
#if __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // __STDC_VERSION__ >= 202311L
 {
  CType_Int,
  CType_Float,
  CType_Void,
  CType_Struct,
  CType_Array,
  CType_Union,
};
#if __STDC_VERSION__ >= 202311L
typedef enum CType_Tag CType_Tag;
#else
typedef uint32_t CType_Tag;
#endif // __STDC_VERSION__ >= 202311L

typedef struct CType_Int_Body {
  uintptr_t len;
  bool signed_;
} CType_Int_Body;

typedef struct CType_Float_Body {
  uintptr_t len;
} CType_Float_Body;

typedef struct CType_Struct_Body {
  struct CType *ptr;
  uintptr_t len;
} CType_Struct_Body;

typedef struct CType_Array_Body {
  struct CType *item;
  uintptr_t len;
} CType_Array_Body;

typedef struct CType_Union_Body {
  struct CType *ptr;
  uintptr_t len;
} CType_Union_Body;

typedef struct CType {
  CType_Tag tag;
  union {
    CType_Int_Body int_;
    CType_Float_Body float_;
    CType_Struct_Body struct_;
    CType_Array_Body array;
    CType_Union_Body union_;
  };
} CType;

/**
 * CFunc C 函数声明。
 *
 * - `args` 参数列表，`args_len` 为其长度，`ret` 为返回值类型。
 *
 * 由外部程序构造后作为请求发送。
 */
typedef struct CFunc {
  struct CType *args;
  uint32_t args_len;
  struct CType ret;
} CFunc;

typedef uint32_t Register;

typedef enum Loc_Tag {
  Loc_Reg,
  Loc_Stack,
} Loc_Tag;

typedef struct Loc {
  Loc_Tag tag;
  union {
    struct {
      Register reg;
    };
    struct {
      uintptr_t stack;
    };
  };
} Loc;

typedef struct Piece {
  struct Loc loc;
  uintptr_t offset;
  uintptr_t size;
  Ext ext;
} Piece;

/**
 * 分配方式：无、按值直传（1~2 块）或按引用间接传。
 */
typedef enum Allocation_Tag {
  Allocation_Void,
  Allocation_Direct,
  Allocation_Indirect,
} Allocation_Tag;

typedef struct Allocation_Direct_Body {
  struct Piece pieces[2];
  uint8_t len;
} Allocation_Direct_Body;

typedef struct Allocation {
  Allocation_Tag tag;
  union {
    Allocation_Direct_Body direct;
    struct {
      struct Loc indirect;
    };
  };
} Allocation;

typedef struct Place {
  uintptr_t size;
  uintptr_t align;
  struct Allocation alloc;
} Place;

/**
 * 调用计划，作为 abi_plan 库的计算结果，指导外部程序进行 ABI lowering。
 *
 * `args` 由 malloc 分配，Rust 侧离开作用域自动释放，C 侧通过 `abi_plan_free` 释放。
 */
typedef struct CallPlan {
  struct Place ret;
  struct Place *args;
  uintptr_t args_len;
  uintptr_t stack_size;
} CallPlan;

extern void free(void *ptr);

const char *abi_plan_error(void);

int32_t abi_plan_gen(ABI abi, struct CFunc f, struct CallPlan *p);

void abi_plan_free(struct CallPlan *p);
