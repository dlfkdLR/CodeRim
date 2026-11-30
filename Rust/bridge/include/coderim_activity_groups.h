#ifndef CODERIM_ACTIVITY_GROUPS_H
#define CODERIM_ACTIVITY_GROUPS_H
#include <stdint.h>
#include <stddef.h>

// Supply unique nodes in the host's identifier order. A parent index of -1
// denotes a root. Higher signed timestamps sort first within a priority.
typedef struct { int64_t timestamp; int32_t parent, rank; } CRActivityGroupNode;
typedef struct { int32_t index, depth; } CRActivityGroupRow;
int32_t cr_order_activity_groups(const CRActivityGroupNode *nodes, int32_t count, CRActivityGroupRow *output);
// For each node, emit its terminal index or -1 for a cycle or a path into one.
int32_t cr_catalog_roots(const int32_t *parents, int32_t count, int32_t *roots);
// The first row always starts a group. Write exclusive group ends up to the
// visible capacity and return the complete group count, including hidden ones.
size_t cr_notch_session_group_ends(const uint8_t *is_parent, size_t count,
                                   size_t *ends, size_t capacity);
#endif
