#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

/**
 * 寄存器，后续可扩展为按 ABI 返回不同的寄存器。
 */
typedef enum Register {
  Register_Rax,
  Register_Rcx,
  Register_Rdx,
  Register_Rbx,
  Register_Rsp,
  Register_Rbp,
  Register_Rsi,
  Register_Rdi,
  Register_R8,
  Register_R9,
  Register_Xmm0,
  Register_Xmm1,
  Register_Xmm2,
  Register_Xmm3,
  Register_Xmm4,
  Register_Xmm5,
  Register_Xmm6,
  Register_Xmm7,
} Register;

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
 * 由外部程序构造后作为请求发送。
 */
typedef struct CFunc {
  struct CType *args;
  uint32_t args_len;
  struct CType ret;
} CFunc;

typedef enum Loc_Tag {
  Loc_Reg,
  Loc_Stack,
} Loc_Tag;

typedef struct Loc {
  Loc_Tag tag;
  union {
    struct {
      enum Register reg;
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
 * `args` 由 malloc 分配，用完后通过 `free_plan` 释放。
 */
typedef struct CallPlan {
  struct Place ret;
  struct Place *args;
  uintptr_t args_len;
  uintptr_t stack_size;
} CallPlan;

const char *abi_plan_error(void);

int32_t abi_plan_gen(struct CFunc f, struct CallPlan *p);
