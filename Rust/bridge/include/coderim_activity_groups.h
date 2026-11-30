#ifndef CODERIM_ACTIVITY_GROUPS_H
#define CODERIM_ACTIVITY_GROUPS_H
#include <stdint.h>

// Supply unique nodes in the host's identifier order. A parent index of -1
// denotes a root. Higher signed timestamps sort first within a priority.
typedef struct { int64_t timestamp; int32_t parent, rank; } CRActivityGroupNode;
typedef struct { int32_t index, depth; } CRActivityGroupRow;
int32_t cr_order_activity_groups(const CRActivityGroupNode *nodes, int32_t count, CRActivityGroupRow *output);
#endif
