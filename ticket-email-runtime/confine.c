/* apply child-only isolation before loading the decode interpreter */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <stddef.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <unistd.h>

#ifndef PYTHON_BIN
#define PYTHON_BIN "/app/venv/bin/python"
#endif
#ifndef RENDER_SCRIPT
#define RENDER_SCRIPT "/app/render_pdf.py"
#endif

#if defined(__x86_64__)
#define FERRY_ARCH AUDIT_ARCH_X86_64
#elif defined(__aarch64__)
#define FERRY_ARCH AUDIT_ARCH_AARCH64
#else
#error unsupported parser architecture
#endif

#define DENY(code) \
    BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, (code), 0, 1), \
    BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EPERM)

/* permit read-only interpreter/library opens even on writable device mounts */
#define DENY_WRITE_OPEN(code, flags_argument) \
    BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, (code), 0, 3), \
    BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, args[flags_argument])), \
    BPF_JUMP(BPF_JMP | BPF_JSET | BPF_K, O_ACCMODE | O_CREAT | O_TRUNC | (O_TMPFILE & ~O_DIRECTORY), 0, 1), \
    BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EPERM)

/* apply one hard and soft resource limit */
static int cap(int resource, rlim_t value) {
    struct rlimit limit = {value, value};
    return setrlimit(resource, &limit);
}

/* prevent socket creation and bypasses for reopening peer descriptors */
static int filter_child(void) {
    struct sock_filter instructions[] = {
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, arch)),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, FERRY_ARCH, 1, 0),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
#if defined(__x86_64__)
        BPF_JUMP(BPF_JMP | BPF_JGE | BPF_K, 0x40000000U, 0, 1),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
#endif
        DENY(__NR_socket),
        DENY(__NR_socketpair),
        DENY(__NR_connect),
        DENY(__NR_bind),
        DENY(__NR_listen),
        DENY(__NR_accept),
        DENY(__NR_accept4),
        DENY(__NR_io_uring_setup),
        DENY(__NR_pidfd_getfd),
        DENY(__NR_ptrace),
        DENY(__NR_process_vm_readv),
        DENY(__NR_process_vm_writev),
        DENY(__NR_kill),
        DENY(__NR_tkill),
        DENY(__NR_tgkill),
        DENY(__NR_clone),
#ifdef __NR_clone3
        DENY(__NR_clone3),
#endif
#ifdef __NR_fork
        DENY(__NR_fork),
#endif
#ifdef __NR_vfork
        DENY(__NR_vfork),
#endif
#ifdef __NR_creat
        DENY(__NR_creat),
#endif
        DENY(__NR_openat2),
        DENY(__NR_mkdirat),
        DENY(__NR_unlinkat),
        DENY(__NR_renameat2),
        DENY(__NR_linkat),
        DENY(__NR_symlinkat),
        DENY(__NR_mknodat),
        DENY(__NR_truncate),
#ifdef __NR_open
        DENY_WRITE_OPEN(__NR_open, 1),
        /* restore the syscall number for the remaining rule */
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
#endif
        DENY_WRITE_OPEN(__NR_openat, 2),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
    };
    struct sock_fprog program = {sizeof(instructions) / sizeof(instructions[0]), instructions};
    return prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)
        || prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program);
}

/* start the fixed decoder with only the caller's standard streams */
int main(int argc, char **argv) {
    /* fail closed if any confinement control is unavailable */
    if (argc != 4 || cap(RLIMIT_AS, 512 * 1024 * 1024)
        || cap(RLIMIT_CPU, 8) || cap(RLIMIT_CORE, 0)
        || cap(RLIMIT_FSIZE, 8 + 9 + 50 * (3 + 2048))
        || cap(RLIMIT_NOFILE, 32)
        || filter_child()) {
        return 1;
    }
    char *const args[] = {
        PYTHON_BIN, "-I", "-B", RENDER_SCRIPT, argv[1], argv[2], argv[3], NULL,
    };
    char *const environment[] = {"LANG=C.UTF-8", "TZ=UTC", NULL};
    execve(PYTHON_BIN, args, environment);
    return 1;
}
