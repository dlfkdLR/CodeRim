# Source this file in the build shell after exporting LLVM_MINGW_ROOT.
# Cross-compilation is opt-in; native MSVC jobs don't need this file.
if [ -z "${LLVM_MINGW_ROOT:-}" ] ||
   [ ! -x "$LLVM_MINGW_ROOT/bin/x86_64-w64-mingw32-clang" ] ||
   [ ! -x "$LLVM_MINGW_ROOT/bin/aarch64-w64-mingw32-clang" ]; then
    printf '%s\n' 'LLVM_MINGW_ROOT must name an extracted LLVM-MinGW toolchain.' >&2
    return 1
fi
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER="$LLVM_MINGW_ROOT/bin/x86_64-w64-mingw32-clang"
export CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_LINKER="$LLVM_MINGW_ROOT/bin/aarch64-w64-mingw32-clang"
export CC_x86_64_pc_windows_gnullvm="$CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER"
export CC_aarch64_pc_windows_gnullvm="$CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_LINKER"
export CXX_x86_64_pc_windows_gnullvm="$LLVM_MINGW_ROOT/bin/x86_64-w64-mingw32-clang++"
export CXX_aarch64_pc_windows_gnullvm="$LLVM_MINGW_ROOT/bin/aarch64-w64-mingw32-clang++"
export AR_x86_64_pc_windows_gnullvm="$LLVM_MINGW_ROOT/bin/x86_64-w64-mingw32-ar"
export AR_aarch64_pc_windows_gnullvm="$LLVM_MINGW_ROOT/bin/aarch64-w64-mingw32-ar"
export RC_x86_64_pc_windows_gnullvm="$LLVM_MINGW_ROOT/bin/x86_64-w64-mingw32-windres"
export RC_aarch64_pc_windows_gnullvm="$LLVM_MINGW_ROOT/bin/aarch64-w64-mingw32-windres"
