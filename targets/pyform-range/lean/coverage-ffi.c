#include <lean/lean.h>

extern void diffo_coverage_window(uint8_t enabled);

extern uint32_t __start___sancov_guards[];
extern uint32_t __stop___sancov_guards[];

size_t diffo_lean_coverage_guard_count(b_lean_obj_arg unit) {
    (void)unit;
    // LibAFL's MAX_EDGES_FOUND is an index modulo the allocated map size.
    return ((uintptr_t)__stop___sancov_guards - (uintptr_t)__start___sancov_guards) /
           sizeof(uint32_t);
}

lean_obj_res diffo_lean_coverage_window(uint8_t enabled) {
    diffo_coverage_window(enabled);
    return lean_box(0);
}
