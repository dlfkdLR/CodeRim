#ifndef CODERIM_CLI_LINKS_H
#define CODERIM_CLI_LINKS_H
#include <stdint.h>
enum { CR_CLI_DIRECTORY, CR_CLI_NATIVE_TARGET, CR_CLI_EXISTS, CR_CLI_CREATE };
enum { CR_CLI_NO_LINK, CR_CLI_CURRENT, CR_CLI_MANAGED, CR_CLI_FOREIGN };
typedef int32_t (*cr_cli_link_host)(void *context, uint32_t action, const char *name);
/* The caller owns standardized, NUL-terminated local paths and the synchronous
   Foundation operations. Returns repair count, -1 for foreign primary, -2 for
   a Foundation error, or -(256 + errno) for failed atomic replacement. */
int32_t cr_install_cli_links(const char *directory, const char *helper, uint8_t install,
                             void *context, cr_cli_link_host host);
#endif
