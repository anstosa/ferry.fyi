/* enter the fixed synthetic image with an exact empty environment */
#if !defined(FERRY_PROFILE_FIXTURE) || defined(FERRY_PROFILE_INSTALLED)
#error "row56 exec is fixture-only"
#endif

#if !defined(__linux__) || !defined(__x86_64__)
#error "row56 exec requires linux x86-64"
#endif

/* compare a fixed startup token without a C library */
static int same(const char *candidate, const char *expected) {
  /* stop at the terminator or first difference */
  while (*candidate == *expected) {
    if (*expected == 0) {
      return 1;
    }
    candidate += 1;
    expected += 1;
  }
  return 0;
}

/* only this fixed executable can receive the constructed vectors */
__attribute__((used, noreturn)) static void execute(unsigned long *stack) {
  char executable[] = "/observer";
  char unexpected[] = "extra";
  char probe[] = "FIXTURE_MODE=unexpected";
  char *argv[] = {executable, 0, 0};
  char *envp[] = {0, 0};
  long returned;
  unsigned long argc = stack[0];

  /* bwrap sets only PWD=/ in this fixed namespace; refuse everything else */
  if ((argc != 1U && argc != 2U) || stack[1] == 0U ||
      !same((const char *)stack[1], "/fixture-exec") ||
      stack[argc + 1U] != 0U || stack[argc + 2U] == 0U ||
      !same((const char *)stack[argc + 2U], "PWD=/") ||
      stack[argc + 3U] != 0U) {
    goto refused;
  }

  /* reject anything other than a fixed positive or one negative probe */
  if (argc == 2U) {
    const char *mode = (const char *)stack[2];
    if (mode[0] == 'a' && mode[1] == 0) {
      argv[1] = unexpected;
    } else if (mode[0] == 'e' && mode[1] == 0) {
      envp[0] = probe;
    } else {
      goto refused;
    }
  }
  /* exec no shell or loader and never copy PWD injected by the namespace tool
   */
  __asm__ volatile("syscall"
                   : "=a"(returned)
                   : "a"(59L), "D"(executable), "S"(argv), "d"(envp)
                   : "rcx", "r11", "memory");
  (void)returned;

refused:
  __asm__ volatile("syscall" : : "a"(60L), "D"(126L) : "rcx", "r11", "memory");
  __builtin_unreachable();
}

/* pass the initial kernel stack without using a system runtime */
__attribute__((naked, noreturn)) void _start(void) {
  __asm__ volatile("mov %rsp,%rdi\n\tandq $-16,%rsp\n\tcall execute\n\tud2");
}
