/* Allocation helpers so Rust never needs the size of opl3_chip. */
#include <stdlib.h>
#include "opl3.h"

opl3_chip *sr_opl3_new(uint32_t rate) {
    opl3_chip *c = (opl3_chip *)calloc(1, sizeof(opl3_chip));
    if (c) OPL3_Reset(c, rate);
    return c;
}

void sr_opl3_free(opl3_chip *c) { free(c); }
